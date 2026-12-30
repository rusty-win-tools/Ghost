mod jobs;
mod preview;

use super::{FPS, Timing, export::Format};
use crate::{Document, guide::SCALE};
use jobs::{Done, Job};
use preview::Preview;
use pulse_ui::{self as ui, Palette, eframe, egui::*};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Studio {
    visible: bool,
    frame: u32,
    preview_from: Option<u32>,
    playing: Option<(Instant, u32)>,
    preview: Preview,
    format: Format,
    confirm: bool,
    job: Option<Job>,
    message: Option<(String, bool)>,
}

impl Studio {
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.confirm
    }

    pub fn leave(&mut self) {
        if self.visible {
            *self = Self {
                format: self.format,
                ..Self::default()
            };
        }
    }

    fn seek(&mut self, doc: &mut Document, frame: u32) {
        self.playing = None;
        self.preview_from = None;
        self.frame = frame.min(doc.video.total() - 1);
        if let Some((index, _)) = doc.video.locate(self.frame)
            && index != doc.selected
        {
            doc.select(index);
        }
    }

    fn focus(&mut self, doc: &mut Document, i: usize) {
        // Open on the alignment frame, but preview the motion into the click.
        let start = doc.video.start(i);
        self.seek(doc, start + doc.video.clips[i].timing.arrival());
        self.preview_from = Some(start);
    }

    fn play(&mut self, doc: &mut Document, start: u32) {
        self.seek(
            doc,
            if start + 1 >= doc.video.total() {
                0
            } else {
                start
            },
        );
        if doc.video.clips[doc.selected].picture.is_some() {
            self.playing = Some((Instant::now(), self.frame));
        } else {
            self.message = Some((
                format!(
                    "Add a screenshot to step {} to preview it.",
                    doc.selected + 1
                ),
                true,
            ));
        }
    }

    fn toggle(&mut self, doc: &mut Document) {
        if self.playing.take().is_none() {
            self.play(doc, self.preview_from.unwrap_or(self.frame));
        }
    }

    fn tick(&mut self, ctx: &Context, doc: &mut Document) {
        if let Some((time, from)) = self.playing {
            let elapsed = (time.elapsed().as_secs_f64() * FPS as f64) as u32;
            let end = doc.video.total() - 1;
            self.frame = from.saturating_add(elapsed).min(end);
            if let Some((i, _)) = doc.video.locate(self.frame)
                && i != doc.selected
            {
                doc.select(i);
            }
            if self.frame == end || doc.video.clips[doc.selected].picture.is_none() {
                self.playing = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(16));
            }
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.playing = None;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5)) {
            self.play(doc, 0);
        }
        if !ctx.wants_keyboard_input()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space))
        {
            self.toggle(doc);
        }
    }

    fn start(&mut self, result: anyhow::Result<Job>) {
        self.playing = None;
        self.message = None;
        match result {
            Ok(job) => self.job = Some(job),
            Err(e) => self.message = Some((format!("{e:#}"), true)),
        }
    }

    fn poll(&mut self, doc: &mut Document) {
        let Some(result) = self.job.as_ref().and_then(Job::poll) else {
            return;
        };
        self.job = None;
        self.message = match result {
            Ok(Done::Pictures(i, pictures)) => {
                let count = pictures.len();
                for (clip, picture) in doc.video.clips[i..].iter_mut().zip(pictures) {
                    clip.picture = Some(picture);
                }
                self.preview.invalidate();
                self.focus(doc, i);
                Some((
                    format!(
                        "Attached {count} image(s). Check the targets and redact sensitive details before exporting."
                    ),
                    false,
                ))
            }
            Ok(Done::Saved(path)) => Some((format!("Video saved to {}", path.display()), false)),
            Ok(Done::Cancelled) => Some(("Cancelled. Your draft is unchanged.".into(), false)),
            Err(e) => Some((format!("{e:#}"), true)),
        };
    }

    pub fn show(&mut self, ui: &mut Ui, t: Palette, doc: &mut Document, frame: &eframe::Frame) {
        let ctx = ui.ctx().clone();
        if doc.guide.steps.is_empty() {
            ui.heading("Demo video");
            ui::empty(
                ui,
                t,
                "\u{e714}",
                "Start with a walkthrough",
                "Open a .ghost file with Ctrl+O, drop it here, or record steps in Walkthrough. Then add PNG or JPEG screenshots to create a local video.",
            );
            return;
        }
        if !self.visible {
            self.visible = true;
            self.focus(doc, doc.selected);
            doc.reveal = true;
        }
        self.poll(doc);
        if let Some(job) = &self.job {
            ui.heading("Demo video");
            ui::panel(ui, t, |ui| {
                let done = job.done();
                ui.horizontal(|ui| {
                    ui.spinner();
                    if job.cancelled() {
                        ui.label("Cancelling…");
                    } else if let Some(total) = job.total {
                        ui.label(format!("Exporting locally  ·  {done} / {total} frames"));
                    } else {
                        ui.label(format!("Importing screenshots  ·  {done} loaded"));
                    }
                    if ui.button("Cancel").clicked()
                        || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
                    {
                        job.cancel();
                    }
                });
                if let Some(total) = job.total {
                    ui::meter(ui, t, done as f32 / total as f32, t.accent);
                }
                ui.label(ui::small(
                    t,
                    "Leave Ghost open until this finishes. Close any file picker to return here.",
                ));
            });
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        if !self.confirm {
            self.tick(&ctx, doc);
        }
        let mut import = false;
        let mut export = false;
        let images = doc
            .video
            .clips
            .iter()
            .filter(|c| c.picture.is_some())
            .count();
        let count = doc.video.clips.len();
        let list_height = (ui.available_height() - 320.).clamp(145., 540.);
        ui.add_enabled_ui(!self.confirm, |ui| {
            ui::header(ui, "Demo video", |ui| {
                export = ui.add_enabled_ui(images == count, |ui| ui::primary(ui, t, "Export…")).inner
                    .on_hover_text("Ctrl+E  ·  Requires a screenshot on every step").clicked();
                ui.radio_value(&mut self.format, Format::Avi, "AVI").on_hover_text("Offline Motion JPEG · larger files");
                ui.radio_value(&mut self.format, Format::Mp4, "MP4").on_hover_text("Windows Media Foundation · H.264");
            });
            ui.label(ui::small(t, "720p · 30 fps · Local preview only. Images and timing stay in memory, not in your .ghost file."));
            if let Some((message, error)) = &self.message {
                let dismiss = ui.horizontal(|ui| {
                    let close = ui::glyph_button(ui, "\u{e711}", "Dismiss").clicked();
                    ui.add(Label::new(RichText::new(message).color(if *error { t.danger } else { t.accent })).wrap());
                    close
                }).inner;
                if dismiss { self.message = None; }
            }
            ScrollArea::vertical().id_salt("studio").show(ui, |ui| {
                let left = (ui.available_width() * 0.32).clamp(228., 330.);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(left);
                        ui::panel(ui, t, |ui| {
                            ui.label(ui::section(format!("Images  ·  {images}/{count}")));
                            let label = if doc.video.clips[doc.selected].picture.is_some() { "Replace image…" } else { "Add images…" };
                            import = ui.button(label).clicked();
                            ui.label(ui::small(t, "Choose or drop PNG/JPEG client areas. Multiple images fill empty steps in file-name order."));
                            self.steps(ui, t, doc, list_height);
                            self.reuse(ui, doc);
                        });
                    });
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        ui::panel(ui, t, |ui| self.viewer(ui, t, doc));
                    });
                });
            });
        });
        if !self.confirm {
            let dropped = ui::dropped(&ctx);
            if import || !dropped.is_empty() {
                self.start(Job::import(&ctx, frame, doc, dropped));
            } else if export || ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::E)) {
                self.playing = None;
                match doc.video.movie(&doc.guide) {
                    Ok(_) => self.confirm = true,
                    Err(e) => self.message = Some((format!("{e:#}"), true)),
                }
            }
        }
        if self.confirm {
            let mut save = false;
            let closed = ui::dialog(&ctx, t, "Export this video?", |ui| {
                ui.label(format!(
                    "{count} steps  ·  {}  ·  1280 × 720  ·  30 fps  ·  No sound",
                    clock(doc.video.total())
                ));
                ui.label(match self.format {
                    Format::Mp4 => "MP4 uses the Windows H.264 encoder. If it is unavailable, retry with AVI.",
                    Format::Avi => "Offline Motion JPEG AVI creates large files, up to 2 GiB. For longer videos choose MP4.",
                });
                ui.label(if doc.video.captions {
                    "Includes the supplied screenshots and your typed walkthrough prompts."
                } else {
                    "Includes the supplied screenshots. Walkthrough prompts are off."
                });
                ui.colored_label(t.warning, "Review every frame for private content. There is no automatic redaction. Choose a new local file name.");
                ui.horizontal(|ui| {
                    save = ui::primary(ui, t, "Choose destination…").clicked();
                    save || ui.button("Cancel").clicked()
                })
                .inner
            });
            if closed {
                self.confirm = false;
                if save {
                    self.start(Job::export(&ctx, frame, doc, self.format));
                }
            }
        }
    }

    fn steps(&mut self, ui: &mut Ui, t: Palette, doc: &mut Document, height: f32) {
        let mut selected = None;
        ScrollArea::vertical()
            .id_salt("shots")
            .max_height(height)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.;
                for (i, clip) in doc.video.clips.iter().enumerate() {
                    let name = clip
                        .picture
                        .as_ref()
                        .map_or("Needs image", |p| p.name.as_str());
                    let row = ui::item(
                        ui,
                        t,
                        &format!("{:02}   {}", i + 1, doc.guide.steps[i].caption()),
                        &format!("{}   ·   {name}", clock(clip.timing.frames())),
                        i == doc.selected,
                    )
                    .on_hover_text(name);
                    if doc.reveal && i == doc.selected {
                        row.scroll_to_me(Some(Align::Center));
                    }
                    if row.clicked() {
                        selected = Some(i);
                    }
                }
            });
        doc.reveal = false;
        if let Some(i) = selected {
            self.focus(doc, i);
        }
    }

    fn reuse(&mut self, ui: &mut Ui, doc: &mut Document) {
        let i = doc.selected;
        let clips = &mut doc.video.clips;
        let mut changed = false;
        if let Some(picture) = clips[i].picture.clone() {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button("Remove")
                    .on_hover_text("Detach this image only; never delete the file")
                    .clicked()
                {
                    clips[i].picture = None;
                    changed = true;
                }
                if clips[i + 1..].iter().any(|c| c.picture.is_none())
                    && ui
                        .button("Fill gaps")
                        .on_hover_text("Use this screenshot for all later empty steps")
                        .clicked()
                {
                    for c in clips[i + 1..].iter_mut().filter(|c| c.picture.is_none()) {
                        c.picture = Some(picture.clone());
                    }
                    changed = true;
                }
            });
        } else if i > 0
            && clips[i - 1].picture.is_some()
            && ui.button("Use previous image").clicked()
        {
            clips[i].picture = clips[i - 1].picture.clone();
            changed = true;
        }
        if changed {
            self.preview.invalidate();
            self.focus(doc, i);
        }
    }

    fn viewer(&mut self, ui: &mut Ui, t: Palette, doc: &mut Document) {
        let i = doc.selected;
        let total = doc.video.total();
        let at = doc.guide.steps[i].at;
        let pct = |n| n as f32 * 100. / SCALE as f32;
        ui.horizontal(|ui| {
            ui.label(ui::section(format!("Step {}", i + 1)));
            ui.label(ui::small(
                t,
                format!("X {:.1}%   Y {:.1}%", pct(at.x), pct(at.y)),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(ui::small(
                    t,
                    format!("{} / {}", clock(self.frame), clock(total)),
                ));
            });
        });
        let width = ui.available_width().min(940.);
        let (rect, _) = ui.allocate_exact_size(vec2(width, width * 9. / 16.), Sense::hover());
        ui.painter()
            .rect_filled(rect, 6., Color32::from_rgb(12, 20, 35));
        if let Some(shot) = doc.video.shot(&doc.guide, i) {
            match self
                .preview
                .texture(ui.ctx(), shot, self.frame - doc.video.start(i))
            {
                Ok(Some(texture)) => {
                    let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
                    ui.painter().image(texture.id(), rect, uv, Color32::WHITE);
                }
                Ok(None) => {
                    ui.put(
                        Rect::from_center_size(rect.center(), Vec2::splat(26.)),
                        Spinner::new(),
                    );
                }
                Err(e) => {
                    self.playing = None;
                    ui.colored_label(t.danger, e.to_string());
                }
            }
        } else {
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Add a screenshot for this step",
                ui::bold(17.),
                Color32::WHITE,
            );
        }
        ui.spacing_mut().slider_width = ui.available_width();
        let mut frame = self.frame;
        if ui
            .add(Slider::new(&mut frame, 0..=total - 1).show_value(false))
            .on_hover_text("Scrub the full video")
            .changed()
        {
            self.seek(doc, frame);
        }
        ui.horizontal_wrapped(|ui| {
            let label = if self.playing.is_some() {
                "Pause"
            } else {
                "Preview"
            };
            if ui::primary(ui, t, label)
                .on_hover_text("Space · Play from the selected step or scrub position")
                .clicked()
            {
                self.toggle(doc);
            }
            if ui.button("From start").on_hover_text("F5").clicked() {
                self.play(doc, 0);
            }
            if ui.button("Step start").clicked() {
                self.seek(doc, doc.video.start(doc.selected));
            }
            if ui.button("Show click").clicked() {
                self.focus(doc, doc.selected);
            }
        });
        let index = doc.selected;
        let mut timing = doc.video.clips[index].timing;
        ui.push_id(("timing", index), |ui| {
            ui.horizontal_wrapped(|ui| {
                seconds(ui, "Move", &mut timing.move_ds, 0.3..=4.);
                seconds(ui, "Pause", &mut timing.pause_ds, 0.5..=12.);
                ui.label("Zoom");
                ui.add(
                    DragValue::new(&mut timing.zoom)
                        .range(100..=300)
                        .suffix("%"),
                );
                if ui
                    .button("Reset")
                    .on_hover_text("Reset this step's timing and zoom")
                    .clicked()
                {
                    timing = Timing::default();
                }
            });
        });
        let changed = ui
            .checkbox(&mut doc.video.captions, "Show typed prompts in video")
            .changed();
        if timing != doc.video.clips[index].timing || changed {
            doc.video.clips[index].timing = timing;
            self.preview.invalidate();
            self.focus(doc, index);
        }
        ui.label(ui::small(t, "Use a redacted image of the client area before the click, without title bar or borders. Preview never touches the desktop."));
    }
}

fn seconds(ui: &mut Ui, label: &str, value: &mut u32, range: std::ops::RangeInclusive<f32>) {
    ui.label(label);
    let mut seconds = *value as f32 / 10.;
    if ui
        .add(
            DragValue::new(&mut seconds)
                .range(range)
                .fixed_decimals(1)
                .speed(0.1)
                .suffix(" s"),
        )
        .changed()
        && seconds.is_finite()
    {
        *value = (seconds * 10.).round() as u32;
    }
}

fn clock(frame: u32) -> String {
    let ds = (frame * 10 + FPS / 2) / FPS;
    format!("{:02}:{:02}.{}", ds / 600, ds / 10 % 60, ds % 10)
}
