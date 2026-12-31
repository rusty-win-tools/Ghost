#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod desktop;
mod editor;
mod guide;
mod overlay;
mod session;
mod target;
mod video;

use anyhow::{Result, anyhow};
use guide::{Guide, MAX_STEPS, Step};
use pulse_ui::{
    self as ui, Shell, eframe,
    egui::{self, *},
};
use session::{Finish, Mode, Session, Status, Update};
use std::{path::PathBuf, sync::mpsc, thread, time::Duration};

fn main() {
    ui::run("Ghost", |_, shell| Ghost::new(shell));
}

#[derive(Default)]
struct Document {
    guide: Guide,
    video: video::Track,
    path: Option<PathBuf>,
    dirty: bool,
    selected: usize,
    reveal: bool,
    revision: u64,
}

impl Document {
    fn needs_confirmation(&self) -> bool {
        self.dirty || self.video.has_edits()
    }

    fn select(&mut self, index: usize) {
        self.selected = index;
        self.reveal = true;
    }

    fn changed(&mut self, index: usize) {
        self.dirty = true;
        self.revision += 1;
        self.select(index);
    }

    fn recorded(&mut self, mut step: Step, replace: Option<usize>) {
        if let Some(index) = replace {
            step.note = std::mem::take(&mut self.guide.steps[index].note);
            self.guide.steps[index] = step;
            self.video.clips[index] = video::Clip::default();
            self.changed(index);
        } else {
            self.guide.steps.push(step);
            self.video.clips.push(video::Clip::default());
            self.changed(self.guide.steps.len() - 1);
        }
    }

    fn reorder(&mut self, by: isize) {
        if let Some(to) = self.selected.checked_add_signed(by)
            && to < self.guide.steps.len()
        {
            self.guide.steps.swap(self.selected, to);
            self.video.clips.swap(self.selected, to);
            self.changed(to);
        }
    }
}

enum Action {
    New,
    Open(Option<PathBuf>),
    Save,
    Record { replace: bool },
    Play,
    Move(isize),
    Duplicate,
    Delete,
    RemoveControl,
    Exit,
}

struct Active {
    session: Session,
    recording: bool,
    replace: Option<usize>,
    captured: usize,
    status: Option<Status>,
    stopping: bool,
}

enum FileResult {
    Opened(PathBuf, Guide),
    Saved(PathBuf),
    Cancelled,
}

struct Ghost {
    shell: Shell,
    page: usize,
    doc: Document,
    studio: video::Studio,
    confirm: Option<Action>,
    labels: bool,
    across_apps: bool,
    active: Option<Active>,
    file_job: Option<mpsc::Receiver<Result<FileResult>>>,
    feedback: Option<(String, bool)>,
    exit_after_stop: bool,
    closing: bool,
}

impl Ghost {
    fn new(shell: Shell) -> Self {
        Self {
            shell,
            page: 0,
            doc: Document::default(),
            studio: video::Studio::default(),
            confirm: None,
            labels: false,
            across_apps: false,
            active: None,
            file_job: None,
            feedback: None,
            exit_after_stop: false,
            closing: false,
        }
    }

    fn error(&mut self, error: anyhow::Error) {
        self.feedback = Some((format!("{error:#}"), true));
        self.page = 0;
    }

    fn file_task(
        &mut self,
        ctx: &egui::Context,
        job: impl FnOnce() -> Result<FileResult> + Send + 'static,
    ) -> Result<()> {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        thread::Builder::new()
            .name("Ghost files".into())
            .spawn(move || {
                let _ = tx.send(job());
                ctx.request_repaint();
            })?;
        self.file_job = Some(rx);
        Ok(())
    }

    fn poll_file(&mut self) {
        let Some(job) = &self.file_job else { return };
        let result = match job.try_recv() {
            Ok(value) => value,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(anyhow!("File operation was interrupted."))
            }
        };
        self.file_job = None;
        match result {
            Ok(FileResult::Opened(path, guide)) => {
                self.doc = Document {
                    path: Some(path),
                    video: video::Track::new(guide.steps.len()),
                    guide,
                    revision: self.doc.revision + 1,
                    ..Default::default()
                };
                self.feedback = Some((
                    "Opened for review. Nothing plays automatically.".into(),
                    false,
                ));
            }
            Ok(FileResult::Saved(path)) => {
                self.doc.path = Some(path);
                self.doc.dirty = false;
                self.shell.notice("Walkthrough saved.");
            }
            Ok(FileResult::Cancelled) => {}
            Err(e) => self.error(e),
        }
    }

    fn poll_session(&mut self) {
        let Some(active) = &mut self.active else {
            return;
        };
        let result = loop {
            match active.session.events.try_recv() {
                Ok(Update::Status(status)) => {
                    if let Some(index) = status.index
                        && self.doc.selected != index
                    {
                        self.doc.select(index);
                    }
                    active.status = Some(status);
                }
                Ok(Update::Recorded(step)) => {
                    self.doc.recorded(step, active.replace);
                    active.captured += 1;
                }
                Ok(Update::End(result)) => break result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    break Err(anyhow!("Session interrupted."));
                }
            }
        };
        let captured = active.captured;
        let recording = active.recording;
        self.active = None;
        self.page = 0;
        let text = match result {
            Err(error) => return self.error(error),
            Ok(Finish::Played {
                matched,
                skipped: 0,
            }) => format!("Walkthrough complete  ·  All {matched} steps clicked."),
            Ok(Finish::Played { matched, skipped }) => {
                format!("Finished with skips  ·  {matched} clicked  ·  {skipped} skipped.")
            }
            Ok(Finish::Stopped) if !recording => {
                "Playback stopped. Click observation is off.".into()
            }
            Ok(_) if captured == 0 => "Recording stopped. No eligible clicks captured.".into(),
            Ok(_) if self.doc.guide.steps.len() == MAX_STEPS => {
                format!("{MAX_STEPS}-step limit reached. Review and save your walkthrough.")
            }
            Ok(_) => {
                format!("Recorded {captured} steps. Review targets and prompts before sharing.")
            }
        };
        self.feedback = Some((text, false));
    }

    fn dispatch(
        &mut self,
        action: Action,
        ctx: &egui::Context,
        frame: &eframe::Frame,
        confirmed: bool,
    ) -> Result<()> {
        self.page = 0;
        let i = self.doc.selected;
        let count = self.doc.guide.steps.len();
        if matches!(action, Action::Play | Action::Save) {
            self.doc.guide.validate()?;
        }
        if !confirmed {
            if matches!(action, Action::Record { .. }) {
                self.labels = false;
                self.across_apps = false;
            }
            if matches!(
                action,
                Action::Play | Action::Record { .. } | Action::Delete | Action::RemoveControl
            ) || (self.doc.needs_confirmation()
                && matches!(action, Action::Exit | Action::New | Action::Open(_)))
            {
                self.confirm = Some(action);
                return Ok(());
            }
        }
        self.feedback = None;
        let picker = || {
            rfd::FileDialog::new()
                .set_parent(frame)
                .add_filter("Ghost walkthrough", &["ghost"])
        };
        match action {
            Action::New => {
                self.doc = Document {
                    revision: self.doc.revision + 1,
                    ..Default::default()
                }
            }
            Action::Open(path) => {
                let picker = picker().set_title("Open a walkthrough");
                self.file_task(ctx, move || {
                    let Some(path) = path.or_else(|| picker.pick_file()) else {
                        return Ok(FileResult::Cancelled);
                    };
                    let guide = Guide::load(&path)?;
                    Ok(FileResult::Opened(path, guide))
                })?;
            }
            Action::Save => {
                let mut picker = picker()
                    .set_title("Save walkthrough")
                    .set_file_name("Walkthrough.ghost");
                if let Some(path) = &self.doc.path {
                    if let Some(name) = path.file_name() {
                        picker = picker.set_file_name(name.to_string_lossy());
                    }
                    if let Some(parent) = path.parent() {
                        picker = picker.set_directory(parent);
                    }
                }
                let guide = self.doc.guide.clone();
                self.file_task(ctx, move || {
                    let Some(path) = picker.save_file() else {
                        return Ok(FileResult::Cancelled);
                    };
                    guide.save(&path)?;
                    Ok(FileResult::Saved(path))
                })?;
            }
            Action::Record { .. } | Action::Play => {
                let replace = matches!(action, Action::Record { replace: true }).then_some(i);
                let recording = matches!(action, Action::Record { .. });
                let mode = if recording {
                    let limit = if replace.is_some() {
                        1
                    } else {
                        MAX_STEPS - count
                    };
                    anyhow::ensure!(limit > 0, "The walkthrough already has {MAX_STEPS} steps.");
                    Mode::Record {
                        labels: self.labels,
                        across_apps: self.across_apps,
                        limit,
                    }
                } else {
                    self.doc.select(0);
                    Mode::Play(self.doc.guide.steps.clone())
                };
                self.active = Some(Active {
                    session: Session::start(ctx, mode)?,
                    recording,
                    replace,
                    captured: 0,
                    status: None,
                    stopping: false,
                });
            }
            Action::Move(by) => self.doc.reorder(by),
            Action::Duplicate if count < MAX_STEPS => {
                let step = self.doc.guide.steps[i].clone();
                self.doc.guide.steps.insert(i + 1, step);
                self.doc
                    .video
                    .clips
                    .insert(i + 1, self.doc.video.clips[i].clone());
                self.doc.changed(i + 1);
            }
            Action::Duplicate => anyhow::bail!("The walkthrough already has {MAX_STEPS} steps."),
            Action::Delete => {
                self.doc.guide.steps.remove(i);
                self.doc.video.clips.remove(i);
                self.doc
                    .changed(i.min(self.doc.guide.steps.len().saturating_sub(1)));
            }
            Action::RemoveControl => {
                self.doc.guide.steps[i].control = None;
                self.doc.changed(i);
            }
            Action::Exit => {
                self.closing = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
        Ok(())
    }

    fn shortcut(&mut self, ctx: &egui::Context, dropped: &[PathBuf]) -> Option<Action> {
        if let Some(path) = dropped.first()
            && (self.page != 1
                || (dropped.len() == 1
                    && path
                        .extension()
                        .is_some_and(|s| s.eq_ignore_ascii_case("ghost"))))
        {
            return Some(Action::Open(Some(path.clone())));
        }
        ctx.input_mut(|input| {
            for (key, action) in [
                (Key::N, Action::New),
                (Key::O, Action::Open(None)),
                (Key::S, Action::Save),
            ] {
                if input.consume_key(Modifiers::CTRL, key) {
                    return Some(action);
                }
            }
            if self.page == 1 {
                return None;
            }
            if input.consume_key(Modifiers::CTRL, Key::R) {
                return Some(Action::Record { replace: false });
            }
            if input.consume_key(Modifiers::NONE, Key::F5) {
                return Some(Action::Play);
            }
            if self.page == 0 && !self.doc.guide.steps.is_empty() {
                for (key, action) in [
                    (Key::ArrowUp, Action::Move(-1)),
                    (Key::ArrowDown, Action::Move(1)),
                    (Key::D, Action::Duplicate),
                    (Key::Delete, Action::Delete),
                ] {
                    if input.consume_key(Modifiers::CTRL, key) {
                        return Some(action);
                    }
                }
            }
            None
        })
    }
}

impl eframe::App for Ghost {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.poll_file();
        self.poll_session();
        let mut requested = None;
        let mut dropped = Vec::new();
        let busy = self.file_job.is_some() || self.active.is_some() || self.studio.busy();
        if busy {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        if ctx.input(|i| i.viewport().close_requested())
            && !self.closing
            && (busy || self.doc.needs_confirmation())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if self.studio.busy() {
                self.shell
                    .notice("Finish or cancel the video operation before closing.");
            } else if self.file_job.is_some() {
                self.shell
                    .notice("Finish the file operation before closing.");
            } else {
                self.exit_after_stop = true;
            }
        }
        if let Some(live) = &mut self.active {
            if self.exit_after_stop
                || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
            {
                live.session.stop();
                live.stopping = true;
            }
        } else if self.exit_after_stop && !busy {
            self.exit_after_stop = false;
            requested = Some(Action::Exit);
        } else if !busy && self.confirm.is_none() {
            dropped = ui::dropped(ctx);
            requested = self.shortcut(ctx, &dropped);
        }

        self.shell.nav(
            ctx,
            &mut self.page,
            &[
                ("\u{e8fd}", "Walkthrough"),
                ("\u{e714}", "Demo video"),
                ("\u{e897}", "How to use"),
            ],
            "Ctrl+O   Open\nCtrl+S   Save guide\nCtrl+E   Export in video",
        );
        if self.studio.busy() {
            self.page = 1;
        }
        let video_page = self.page == 1
            && self.active.is_none()
            && self.file_job.is_none()
            && self.confirm.is_none()
            && requested.is_none();
        if !video_page {
            self.studio.leave();
        }
        let t = self.shell.t;
        ui::body(t).show(ctx, |ui| {
            if let Some(live) = &mut self.active {
                live.controls(ui, t, &self.doc.guide);
            }
            if self.page == 2 {
                editor::help(ui, t);
            } else if self.active.is_some() {
                self.doc.live_steps(ui, t);
            } else if video_page {
                self.studio.show(ui, t, &mut self.doc, frame, dropped);
            } else {
                if self.file_job.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Waiting for file operation…");
                    });
                }
                ui.add_enabled_ui(!busy && self.confirm.is_none(), |ui| {
                    let action = self.editor(ui);
                    if requested.is_none() {
                        requested = action;
                    }
                });
            }
        });
        if let Some(action) = requested
            && !busy
            && let Err(e) = self.dispatch(action, ctx, frame, false)
        {
            self.error(e);
        }
        if let Some(action) = self.dialog(ctx)
            && let Err(e) = self.dispatch(action, ctx, frame, true)
        {
            self.error(e);
        }
        self.shell.finish(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guide::Relative;

    fn step(x: u32, note: &str) -> Step {
        Step {
            app: "Viewer.exe".into(),
            class: "Frame".into(),
            at: Relative { x, y: 10000 },
            note: note.into(),
            control: None,
        }
    }

    #[test]
    fn replacing_and_reordering_keep_prompts_and_selection_with_the_target() {
        let mut draft = Document::default();
        draft.recorded(step(1, "First"), None);
        draft.recorded(step(2, "Second"), None);
        draft.recorded(step(3, ""), Some(1));
        draft.reorder(-1);
        draft.reorder(-1);
        assert_eq!(draft.selected, 0);
        assert_eq!(draft.guide.steps, [step(3, "Second"), step(1, "First")]);
        assert!(draft.dirty);
    }
}
