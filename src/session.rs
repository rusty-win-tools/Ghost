use crate::{
    desktop::{self, Desktop, Missing, TargetSource},
    guide::Step,
    overlay::{Notice, Overlay},
    target::{Mouse, Playback, Point, Target},
};
use anyhow::{Context, Result, bail, ensure};
use pulse_ui::egui;
use std::{
    cell::{Cell, RefCell},
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{self, Receiver, Sender, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub enum Mode {
    Record {
        labels: bool,
        across_apps: bool,
        limit: usize,
    },
    Play(Vec<Step>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub notice: Notice,
    pub index: Option<usize>,
    pub missing: bool,
    pub point_only: bool,
}

pub enum Update {
    Status(Status),
    Recorded(Step),
    End(Result<Finish>),
}

pub enum Finish {
    Stopped,
    Limit,
    Played { matched: usize, skipped: usize },
}

#[derive(Default)]
struct Flags {
    stop: AtomicBool,
    skip: AtomicBool,
    point: AtomicBool,
    overflow: AtomicBool,
}

pub struct Session {
    flags: Arc<Flags>,
    pub events: Receiver<Update>,
}

impl Session {
    pub fn start(ctx: &egui::Context, mode: Mode) -> Result<Self> {
        let flags = Arc::<Flags>::default();
        let signal = flags.clone();
        let ctx = ctx.clone();
        let (send, events) = mpsc::channel();
        thread::Builder::new()
            .name("Ghost indicator".into())
            .spawn(move || {
                let post = |value| {
                    let _ = send.send(value);
                    ctx.request_repaint();
                };
                let result = run(mode, &signal, &post);
                signal.stop.store(true, Relaxed);
                post(Update::End(result));
            })?;
        Ok(Self { flags, events })
    }

    pub fn stop(&self) {
        self.flags.stop.store(true, Relaxed);
    }

    pub fn skip(&self) {
        self.flags.skip.store(true, Relaxed);
    }

    pub fn use_point(&self) {
        self.flags.point.store(true, Relaxed);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Route {
    clicks: SyncSender<Mouse>,
    flags: Arc<Flags>,
    playing: bool,
}

thread_local! {
    static ROUTE: RefCell<Option<Route>> = const { RefCell::new(None) };
    static VISIBLE: Cell<u64> = const { Cell::new(0) };
}

// Windows dispatches WH_MOUSE_LL on the installing thread. No UIA, disk I/O,
// waits, input changes or keyboard observation occur in this callback.
unsafe extern "system" fn observe(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && matches!(w as u32, WM_LBUTTONDOWN | WM_LBUTTONUP) {
            let data = &*(l as *const MSLLHOOKSTRUCT);
            if data.flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED) == 0 {
                ROUTE.with_borrow(|route| {
                    let Some(route) = route else { return };
                    let visible = VISIBLE.get();
                    if route.flags.stop.load(Relaxed) || (route.playing && visible == 0) {
                        return;
                    }
                    let point = Point {
                        x: data.pt.x,
                        y: data.pt.y,
                    };
                    let input = Mouse {
                        point,
                        root: desktop::root_at(point),
                        down: w as u32 == WM_LBUTTONDOWN,
                        time: data.time,
                        visible,
                    };
                    if let Err(mpsc::TrySendError::Full(_)) = route.clicks.try_send(input) {
                        route.flags.overflow.store(true, Relaxed);
                    }
                });
            }
        }
        CallNextHookEx(null_mut(), code, w, l)
    }
}

struct Observer {
    hook: HHOOK,
    timer: usize,
    shortcuts: i32,
}

impl Observer {
    fn install(route: Route) -> Result<Self> {
        unsafe {
            let mut guard = Self {
                hook: null_mut(),
                timer: 0,
                shortcuts: 0,
            };
            for id in 1..=if route.playing { 2 } else { 1 } {
                let key = if id == 1 { VK_F10 } else { VK_F11 };
                ensure!(
                    RegisterHotKey(
                        null_mut(),
                        id,
                        MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                        key as u32
                    ) != 0,
                    "Ctrl+Shift+F{} is unavailable. Release that shortcut and try again.",
                    id + 9
                );
                guard.shortcuts = id;
            }
            guard.timer = SetTimer(null_mut(), 0, 25, None);
            ensure!(guard.timer != 0, "Cannot start the indicator timer.");
            ROUTE.set(Some(route));
            guard.hook = SetWindowsHookExW(
                WH_MOUSE_LL,
                Some(observe),
                GetModuleHandleW(std::ptr::null()),
                0,
            );
            ensure!(
                !guard.hook.is_null(),
                "Cannot observe clicks. Recording and playback are off."
            );
            Ok(guard)
        }
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        unsafe {
            if !self.hook.is_null() {
                UnhookWindowsHookEx(self.hook);
            }
            ROUTE.set(None);
            if self.timer != 0 {
                KillTimer(null_mut(), self.timer);
            }
            for id in 1..=self.shortcuts {
                UnregisterHotKey(null_mut(), id);
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Scene {
    status: Status,
    target: Option<Target>,
    token: u64,
}

enum Output {
    Scene(Scene),
    Recorded(Step),
    Finish(Finish),
}

fn run(mode: Mode, flags: &Arc<Flags>, post: &impl Fn(Update)) -> Result<Finish> {
    desktop::physical_pixels();
    let playing = matches!(mode, Mode::Play(_));
    let mut overlay = Overlay::new()?;
    overlay.present(
        &Notice {
            headline: if playing {
                "Starting walkthrough…"
            } else {
                "Starting recorder…"
            }
            .into(),
            detail: "Ctrl+Shift+F10  Stop".into(),
            recording: !playing,
        },
        None,
    )?;
    let (clicks, input) = mpsc::sync_channel(64);
    let observer = Observer::install(Route {
        clicks,
        flags: flags.clone(),
        playing,
    })?;
    let (out, updates) = mpsc::channel();
    let cancel = flags.clone();
    thread::Builder::new()
        .name("Ghost UI Automation".into())
        .spawn(move || {
            let desktop = Desktop::new();
            let finish = match mode {
                Mode::Record {
                    labels,
                    across_apps,
                    limit,
                } => record(&desktop, &cancel, &input, &out, labels, across_apps, limit),
                Mode::Play(steps) => play(&desktop, &cancel, &input, &out, &steps),
            };
            let _ = out.send(Output::Finish(finish));
        })
        .context("Cannot start UI Automation")?;

    let mut msg = MSG::default();
    let mut scene: Option<Scene> = None;
    let mut foreground = unsafe { GetForegroundWindow() };
    loop {
        unsafe {
            ensure!(
                GetMessageW(&mut msg, null_mut(), 0, 0) > 0,
                "Click observer stopped unexpectedly."
            );
            match msg.message {
                WM_HOTKEY if msg.wParam == 1 => flags.stop.store(true, Relaxed),
                WM_HOTKEY if msg.wParam == 2 => flags.skip.store(true, Relaxed),
                WM_TIMER => {}
                _ => {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                    continue;
                }
            }
        }
        ensure!(
            !flags.overflow.load(Relaxed),
            "Too many clicks to track reliably. Stopped."
        );
        loop {
            match updates.try_recv() {
                Ok(Output::Recorded(step)) => post(Update::Recorded(step)),
                Ok(Output::Scene(next)) => {
                    overlay.present(&next.status.notice, next.target.map(|t| t.point))?;
                    VISIBLE.set(next.token);
                    if scene.as_ref().is_none_or(|s| s.status != next.status) {
                        post(Update::Status(next.status.clone()));
                    }
                    scene = Some(next);
                }
                Ok(Output::Finish(end)) => {
                    drop(observer);
                    if let Finish::Played { matched, skipped } = end {
                        overlay.present(&Notice {
                            headline: if skipped == 0 { "Walkthrough complete" } else { "Finished with skips" }.into(),
                            detail: format!("{matched} clicked   ·   {skipped} skipped   ·   Observation off"),
                            recording: false,
                        }, None)?;
                        thread::sleep(Duration::from_millis(1250));
                    }
                    return Ok(end);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    bail!("The target tracker stopped unexpectedly.")
                }
            }
        }
        if flags.stop.load(Relaxed) {
            return Ok(Finish::Stopped);
        }
        // Disarm a stale marker even while a slow provider is resolving a control.
        if let Some(current) = &scene {
            let active = unsafe { GetForegroundWindow() };
            if let Some(target) = current.target {
                let visible = desktop::still_visible(target);
                if !visible && VISIBLE.get() != 0 {
                    VISIBLE.set(0);
                    overlay.hide_marker();
                } else if visible && VISIBLE.get() == 0 {
                    overlay.present(&current.status.notice, Some(target.point))?;
                    VISIBLE.set(current.token);
                }
            } else if foreground != active {
                overlay.present(&current.status.notice, None)?;
            }
            foreground = active;
        }
    }
}

fn record(
    desktop: &impl TargetSource,
    flags: &Flags,
    input: &Receiver<Mouse>,
    out: &Sender<Output>,
    labels: bool,
    across_apps: bool,
    limit: usize,
) -> Finish {
    let mut pinned = None;
    let mut count = 0;
    let mut pending = None;
    let display = |count, scope: &str| {
        let suffix = if desktop.has_automation() {
            ""
        } else {
            "  ·  Points only"
        };
        let _ = out.send(Output::Scene(Scene {
            status: Status {
                notice: Notice {
                    headline: format!("Recording  ·  {count} clicks  ·  {scope}"),
                    detail: format!("Ctrl+Shift+F10  Stop{suffix}"),
                    recording: true,
                },
                index: None,
                missing: false,
                point_only: false,
            },
            target: None,
            token: 0,
        }));
    };
    display(
        0,
        if across_apps {
            "Across apps"
        } else {
            "Click in the first app"
        },
    );
    while !flags.stop.load(Relaxed) {
        let event = match input.recv_timeout(Duration::from_millis(100)) {
            Ok(e) => e,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if event.down {
            pending = desktop
                .capture(event, pinned, labels)
                .map(|capture| (event, capture));
        } else if let Some((press, capture)) = pending.take()
            && press.released_by(event, capture.dpi)
        {
            if !across_apps {
                pinned = Some(capture.pid);
            }
            count += 1;
            let app = capture.step.app.clone();
            if out.send(Output::Recorded(capture.step)).is_err() {
                break;
            }
            if count == limit {
                return Finish::Limit;
            }
            display(count, if across_apps { "Across apps" } else { &app });
        }
    }
    Finish::Stopped
}

fn play(
    desktop: &impl TargetSource,
    flags: &Flags,
    input: &Receiver<Mouse>,
    out: &Sender<Output>,
    steps: &[Step],
) -> Finish {
    let mut player = Playback::default();
    let mut refresh = Instant::now();
    let mut last: Option<Scene> = None;
    while let Some(step) = steps.get(player.index) {
        if flags.stop.load(Relaxed) {
            return Finish::Stopped;
        }
        if flags.skip.swap(false, Relaxed) {
            player.skip();
            flags.point.store(false, Relaxed);
            continue;
        }
        if flags.point.swap(false, Relaxed) {
            player.use_point();
            refresh = Instant::now();
        }
        let prefix = format!("{} / {}  ·  ", player.index + 1, steps.len());
        let scene = |state: &Playback, action: String, missing: bool| Scene {
            status: Status {
                notice: Notice {
                    headline: format!("{prefix}{action}"),
                    detail: "Ctrl+Shift+F10  Stop     Ctrl+Shift+F11  Skip".into(),
                    recording: false,
                },
                index: Some(state.index),
                missing,
                point_only: state.point_only || step.control.is_none(),
            },
            target: state.target,
            token: state.visible_id(),
        };
        if last
            .as_ref()
            .is_none_or(|s| s.status.index != Some(player.index) || s.token != player.visible_id())
        {
            let looking = scene(&player, format!("Finding {}", step.app), false);
            let _ = out.send(Output::Scene(looking.clone()));
            last = Some(looking);
            refresh = Instant::now();
        }
        if Instant::now() >= refresh {
            let resolved = desktop.resolve(step, player.point_only, player.target);
            if flags.stop.load(Relaxed) || flags.skip.load(Relaxed) || flags.point.load(Relaxed) {
                continue;
            }
            player.track(resolved.ok());
            let action = match resolved {
                Ok(target) if target.area.is_none() => format!("Point  ·  {}", step.caption()),
                Ok(_) => step.caption(),
                Err(Missing::Window) => format!("Waiting for {} window", step.app),
                Err(Missing::Control) => format!("Control not found in {}", step.app),
                Err(Missing::Covered) => "Target covered or off screen".into(),
                Err(Missing::Unavailable) => "UI Automation unavailable".into(),
            };
            let next = scene(&player, action, resolved.is_err());
            if last.as_ref() != Some(&next) {
                let _ = out.send(Output::Scene(next.clone()));
                last = Some(next);
            }
            let delay = if matches!(resolved, Err(Missing::Control)) {
                450
            } else {
                140
            };
            refresh = Instant::now() + Duration::from_millis(delay);
        }
        match input.recv_timeout(Duration::from_millis(32)) {
            Ok(event) => {
                player.mouse(event);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Finish::Stopped,
        }
    }
    Finish::Played {
        matched: steps.len() - player.skipped,
        skipped: player.skipped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        desktop::Capture,
        guide::{Control, Kind, Relative},
        target::Rect,
    };

    struct Fixture;

    impl TargetSource for Fixture {
        fn has_automation(&self) -> bool {
            true
        }

        fn capture(&self, event: Mouse, pinned_pid: Option<u32>, labels: bool) -> Option<Capture> {
            let pid = event.root as u32;
            if pinned_pid.is_some_and(|p| p != pid) {
                return None;
            }
            Some(Capture {
                pid,
                dpi: 96,
                step: Step {
                    app: format!("Example{pid}.exe"),
                    class: "Frame".into(),
                    at: Relative {
                        x: 250_000,
                        y: 500_000,
                    },
                    control: Some(Control {
                        kind: Kind::Button,
                        id: Some("accept".into()),
                        name: labels.then(|| "Accept".into()),
                        min: Relative {
                            x: 200_000,
                            y: 400_000,
                        },
                        max: Relative {
                            x: 300_000,
                            y: 600_000,
                        },
                    }),
                    note: String::new(),
                },
            })
        }

        fn resolve(
            &self,
            step: &Step,
            point_only: bool,
            _: Option<Target>,
        ) -> Result<Target, Missing> {
            if !point_only {
                return Err(Missing::Control);
            }
            let client = Rect::new(-800, 150, 400, 850).unwrap();
            Ok(Target {
                root: 4,
                client,
                point: client.project(step.at),
                area: None,
                dpi: 144,
            })
        }
    }

    fn click(root: isize, point: Point, visible: u64) -> [Mouse; 2] {
        [true, false].map(|down| Mouse {
            down,
            root,
            point,
            visible,
            time: if down { 50 } else { 120 },
        })
    }

    #[test]
    fn recorder_ignores_drag_then_scopes_completed_clicks_to_the_first_process() {
        for across in [false, true] {
            let (clicks, input) = mpsc::channel();
            let (out, updates) = mpsc::channel();
            for root in [2, 4, 5, 4] {
                let [press, mut release] = click(root, Point { x: 50, y: 75 }, 0);
                if root == 2 {
                    release.point.y += 20;
                }
                clicks.send(press).unwrap();
                clicks.send(release).unwrap();
            }
            drop(clicks);
            let end = record(&Fixture, &Flags::default(), &input, &out, false, across, 2);
            assert!(matches!(end, Finish::Limit));
            let apps: Vec<String> = updates
                .try_iter()
                .filter_map(|update| match update {
                    Output::Recorded(step) => Some(step.app),
                    _ => None,
                })
                .collect();
            assert_eq!(
                apps,
                [
                    "Example4.exe",
                    if across {
                        "Example5.exe"
                    } else {
                        "Example4.exe"
                    }
                ]
            );
        }
    }

    #[test]
    fn missing_control_waits_for_explicit_point_override_and_reports_skips_separately() {
        let first = click(4, Point { x: 0, y: 0 }, 0)[0];
        let steps = vec![Fixture.capture(first, None, false).unwrap().step; 2];
        let flags = Flags::default();
        thread::scope(|scope| {
            let (clicks, input) = mpsc::channel();
            let (out, updates) = mpsc::channel();
            let signals = &flags;
            let worker = scope.spawn(move || play(&Fixture, signals, &input, &out, &steps));
            let next = || loop {
                if let Output::Scene(scene) = updates.recv_timeout(Duration::from_secs(2)).unwrap()
                    && (scene.status.missing || scene.target.is_some())
                {
                    break scene;
                }
            };
            let waiting = next();
            assert!(waiting.status.missing && waiting.target.is_none());
            flags.point.store(true, Relaxed);
            let shown = next();
            let target = shown.target.unwrap();
            assert_eq!(target.point, Point { x: -500, y: 500 });
            for input in click(target.root, target.point, shown.token) {
                clicks.send(input).unwrap();
            }
            let waiting = next();
            assert_eq!(waiting.status.index, Some(1));
            assert!(waiting.status.missing && !waiting.status.point_only);
            flags.skip.store(true, Relaxed);
            assert!(matches!(
                worker.join().unwrap(),
                Finish::Played {
                    matched: 1,
                    skipped: 1
                }
            ));
        });
    }
}
