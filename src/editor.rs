use super::*;
use crate::guide::{MAX_NOTE, MAX_TITLE, SCALE};
use ui::Palette;

impl Ghost {
    pub(super) fn editor(&mut self, ui: &mut Ui) -> Option<Action> {
        let t = self.shell.t;
        let mut action = None;
        let count = self.doc.guide.steps.len();
        ui::header(ui, "Walkthrough", |ui| {
            if ui
                .add_enabled(count > 0, Button::new("Save as…"))
                .on_hover_text("Ctrl+S")
                .clicked()
            {
                action = Some(Action::Save);
            }
            if ui.button("Open…").on_hover_text("Ctrl+O").clicked() {
                action = Some(Action::Open(None));
            }
            if ui.button("New").on_hover_text("Ctrl+N").clicked() {
                action = Some(Action::New);
            }
        });
        ui::panel(ui, t, |ui| {
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 264.).max(120.);
                self.doc.dirty |= ui
                    .add_sized(
                        [width, ui::CONTROL],
                        TextEdit::singleline(&mut self.doc.guide.title)
                            .id_salt(("title", self.doc.revision))
                            .char_limit(MAX_TITLE)
                            .hint_text("Walkthrough title"),
                    )
                    .changed();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if count > 0 {
                        if ui::primary(ui, t, "Play…").on_hover_text("F5").clicked() {
                            action = Some(Action::Play);
                        }
                        if ui
                            .add_enabled(count < MAX_STEPS, Button::new("Append…"))
                            .on_hover_text("Ctrl+R")
                            .clicked()
                        {
                            action = Some(Action::Record { replace: false });
                        }
                    } else if ui::primary(ui, t, "Record…")
                        .on_hover_text("Ctrl+R")
                        .clicked()
                    {
                        action = Some(Action::Record { replace: false });
                    }
                    ui::badge(ui, t, &format!("{count} steps"));
                });
            });
            let location = self
                .doc
                .path
                .as_deref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| {
                    "Local draft  ·  Open or drop a .ghost file to review it".into()
                });
            ui.horizontal(|ui| {
                if self.doc.dirty {
                    ui.colored_label(t.warning, "Unsaved");
                }
                ui.add(Label::new(ui::small(t, &location)).truncate())
                    .on_hover_text(location);
            });
        });
        if let Some((message, error)) = &self.feedback {
            let mut dismiss = false;
            ui.horizontal(|ui| {
                dismiss = ui::glyph_button(ui, "\u{e711}", "Dismiss").clicked();
                ui.add(
                    Label::new(RichText::new(message).color(if *error {
                        t.danger
                    } else {
                        t.accent
                    }))
                    .truncate(),
                )
                .on_hover_text(message);
            });
            if dismiss {
                self.feedback = None;
            }
        }
        if count == 0 {
            ScrollArea::vertical().show(ui, |ui| {
                ui::empty(ui, t, "\u{e962}", "Show the next click",
                    "Record left clicks and share a portable .ghost guide. For a movie, supply screenshots in Demo video.");
                ui.columns(2, |cols| {
                    ui::panel(&mut cols[0], t, |ui| {
                        ui.label(ui::section("1   Record a path"));
                        ui.label("Choose Record, switch to the app and click through it. Stop with Ctrl+Shift+F10.");
                        ui.label(ui::small(t, "No typing, screenshots or window titles."));
                    });
                    ui::panel(&mut cols[1], t, |ui| {
                        ui.label(ui::section("2   Follow the ghost"));
                        ui.label("Play the guide and switch to the target app. Click through the translucent marker yourself.");
                        ui.label(ui::small(t, "Nothing launches or clicks for you."));
                    });
                });
            });
        } else {
            ui.columns(2, |cols| {
                let mut chosen = self.doc.step_list(&mut cols[0], t, true);
                let inspected = self.doc.inspector(&mut cols[1], t);
                if chosen.is_none() {
                    chosen = inspected;
                }
                if chosen.is_some() {
                    action = chosen;
                }
            });
        }
        action
    }

    pub(super) fn dialog(&mut self, ctx: &egui::Context) -> Option<Action> {
        let request = self.confirm.as_ref()?;
        let t = self.shell.t;
        let (title, accept) = match request {
            Action::Record { replace: true } => {
                ("Replace the selected target?", "Replace with next click")
            }
            Action::Record { replace: false } => ("Record my clicks?", "Start recording"),
            Action::Play => ("Start guided playback?", "Start playback"),
            Action::Delete => ("Delete the selected step?", "Delete step"),
            Action::RemoveControl => ("Use only the saved point?", "Remove control"),
            Action::Exit => ("Discard unsaved changes?", "Discard and exit"),
            _ => ("Discard unsaved changes?", "Continue"),
        };
        let mut confirmed = false;
        let closed = ui::dialog(ctx, t, title, |ui| {
            match request {
                Action::Record { replace } => {
                    if *replace {
                        ui.label("Your next eligible click replaces this step's target, keeping its prompt. Stop before clicking to cancel.");
                        if self.doc.video.has_edits() {
                            ui.label(
                                "Replacing this target also clears its video image and timing.",
                            );
                        }
                    } else {
                        ui.label("Switch to your app with Alt+Tab. The first eligible left click selects its process and becomes a step. Later clicks append to this draft.");
                        ui.checkbox(
                            &mut self.across_apps,
                            "Record across foreground apps instead",
                        );
                    }
                    ui.label("While recording, Ghost observes left clicks and keeps app and window class names, relative positions and available control IDs and bounds.");
                    ui.checkbox(
                        &mut self.labels,
                        "Also include short button and menu labels",
                    );
                    ui.label(ui::small(t, "No keys, field values, titles or screenshots. Labels and IDs can still identify content. Avoid private screens and review before saving."));
                    ui.colored_label(t.warning, "Ctrl+Shift+F10 stops recording anywhere.");
                }
                Action::Play => {
                    ui.label("Open the target app yourself, then switch to it with Alt+Tab. Ghost checks active windows and observes left clicks only during playback.");
                    ui.label("Click each marked target yourself. The guide cannot launch apps, type or click. A point may refer to a different control if the layout changed.");
                    ui.colored_label(
                        t.warning,
                        "Review each action. Only follow guides you trust.",
                    );
                    ui.label(ui::small(
                        t,
                        "Ctrl+Shift+F10  Stop     Ctrl+Shift+F11  Skip",
                    ));
                }
                Action::Delete => {
                    ui.label(format!(
                        "Step {}  ·  {}",
                        self.doc.selected + 1,
                        self.doc.guide.steps[self.doc.selected].caption()
                    ));
                    ui.label("Deletes the step from this draft. The saved file stays unchanged.");
                    if self.doc.video.has_edits() {
                        ui.label("Its attached image and timing will leave the video draft too.");
                    }
                }
                Action::RemoveControl => {
                    ui.label("Removes the control ID, label and bounds from this draft. The saved position will follow the window but not a rearranged control.");
                }
                _ => {
                    if self.doc.dirty {
                        ui.label("The walkthrough has unsaved changes. Cancel to save a .ghost copy first.");
                    }
                    if self.doc.video.has_edits() {
                        ui.label("Attached screenshots and video settings live only in this draft. Continuing forgets them, even after saving the guide. Source images and exported videos are unaffected.");
                    }
                }
            }
            ui.add_space(4.);
            ui.horizontal(|ui| {
                confirmed = ui::primary(ui, t, accept).clicked();
                confirmed || ui.button("Cancel").clicked()
            })
            .inner
        });
        if closed {
            let action = self.confirm.take();
            if confirmed {
                return action;
            }
        }
        None
    }
}

impl Document {
    fn step_list(&mut self, ui: &mut Ui, t: Palette, editable: bool) -> Option<Action> {
        let mut action = None;
        let count = self.guide.steps.len();
        ui::panel(ui, t, |ui| {
            ui.label(ui::section(if editable { "Steps" } else { "Sequence" }));
            ScrollArea::vertical()
                .id_salt("steps")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.;
                    for (i, step) in self.guide.steps.iter().enumerate() {
                        let caption = format!("{:02}   {}", i + 1, step.caption());
                        let kind = step
                            .control
                            .as_ref()
                            .map_or("relative point", |c| c.kind.label());
                        let item = ui::item(
                            ui,
                            t,
                            &caption,
                            &format!("{}   ·   {kind}", step.app),
                            i == self.selected,
                        );
                        if self.reveal && i == self.selected {
                            item.scroll_to_me(Some(Align::Center));
                        }
                        if editable {
                            if item.clicked() || item.secondary_clicked() {
                                self.selected = i;
                            }
                            item.context_menu(|ui| {
                                for (enabled, label, command) in [
                                    (i > 0, "Move up", Action::Move(-1)),
                                    (i + 1 < count, "Move down", Action::Move(1)),
                                    (count < MAX_STEPS, "Duplicate", Action::Duplicate),
                                    (true, "Re-record…", Action::Record { replace: true }),
                                    (true, "Delete…", Action::Delete),
                                ] {
                                    if ui.add_enabled(enabled, Button::new(label)).clicked() {
                                        self.selected = i;
                                        action = Some(command);
                                        ui.close();
                                    }
                                }
                            });
                        }
                    }
                });
        });
        self.reveal = false;
        action
    }

    pub(super) fn live_steps(&mut self, ui: &mut Ui, t: Palette) {
        if !self.guide.steps.is_empty() {
            self.step_list(ui, t, false);
        }
    }

    fn inspector(&mut self, ui: &mut Ui, t: Palette) -> Option<Action> {
        let mut action = None;
        let i = self.selected;
        let count = self.guide.steps.len();
        let step = &mut self.guide.steps[i];
        ui::panel(ui, t, |ui| {
            ScrollArea::vertical()
                .id_salt(("details", i))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(ui::section(format!("Step {}", i + 1)));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            for (enabled, glyph, label, command) in [
                                (true, "\u{e74d}", "Delete  ·  Ctrl+Delete", Action::Delete),
                                (
                                    count < MAX_STEPS,
                                    "\u{e8c8}",
                                    "Duplicate  ·  Ctrl+D",
                                    Action::Duplicate,
                                ),
                                (
                                    i + 1 < count,
                                    "\u{e74b}",
                                    "Move down  ·  Ctrl+Down",
                                    Action::Move(1),
                                ),
                                (i > 0, "\u{e74a}", "Move up  ·  Ctrl+Up", Action::Move(-1)),
                            ] {
                                if ui
                                    .add_enabled_ui(enabled, |ui| {
                                        ui::glyph_button(ui, glyph, label)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    action = Some(command);
                                }
                            }
                        });
                    });
                    ui.label(ui::small(t, "Prompt shown above the target app"));
                    let hint = step.caption();
                    self.dirty |= ui
                        .add_sized(
                            [ui.available_width(), ui::CONTROL],
                            TextEdit::singleline(&mut step.note)
                                .id_salt(("note", self.revision, i))
                                .hint_text(hint)
                                .char_limit(MAX_NOTE),
                        )
                        .changed();
                    ui::property(ui, t, "App", &step.app);
                    ui::property(ui, t, "Window", &step.class);
                    if let Some(control) = &step.control {
                        ui::property(ui, t, "Control", control.kind.label());
                        if let Some(id) = &control.id {
                            ui::property(ui, t, "ID", id);
                        }
                        if let Some(name) = &control.name {
                            ui::property(ui, t, "Label", name);
                        }
                        ui::property(
                            ui,
                            t,
                            "Fallback",
                            &format!(
                                "X {:.2}%   Y {:.2}%",
                                percent(step.at.x),
                                percent(step.at.y)
                            ),
                        );
                        if ui.button("Use point only…").clicked() {
                            action = Some(Action::RemoveControl);
                        }
                    } else {
                        ui.label(ui::small(
                            t,
                            "Point inside the client area  ·  Drag or type",
                        ));
                        ui.horizontal_wrapped(|ui| {
                            for (axis, value) in [("X  ", &mut step.at.x), ("Y  ", &mut step.at.y)]
                            {
                                let mut n = percent(*value);
                                if ui
                                    .add(
                                        DragValue::new(&mut n)
                                            .range(0.0..=100.0)
                                            .speed(0.1)
                                            .fixed_decimals(2)
                                            .prefix(axis)
                                            .suffix("%"),
                                    )
                                    .changed()
                                {
                                    *value = (n * f64::from(SCALE) / 100.).round() as u32;
                                    self.dirty = true;
                                }
                            }
                        });
                        ui.label(ui::small(
                            t,
                            "Position follows window size, not changes in layout.",
                        ));
                    }
                    if ui.button("Re-record target…").clicked() {
                        action = Some(Action::Record { replace: true });
                    }
                });
        });
        action
    }
}

fn percent(value: u32) -> f64 {
    f64::from(value) * 100. / f64::from(SCALE)
}

impl Active {
    pub(super) fn controls(&mut self, ui: &mut Ui, t: Palette, guide: &Guide) {
        ui::panel(ui, t, |ui| {
            ui.horizontal(|ui| {
                let text = if self.stopping { "Stopping…" } else if self.recording { "Recording" } else { "Guiding" };
                ui::badge(ui, t, text);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui::primary(ui, t, "Stop").on_hover_text("Esc or Ctrl+Shift+F10").clicked() {
                        self.session.stop();
                        self.stopping = true;
                    }
                    if !self.recording && !self.stopping {
                        if ui.button("Skip").on_hover_text("Ctrl+Shift+F11").clicked() {
                            self.session.skip();
                        }
                        if self.status.as_ref().is_some_and(|s| !s.point_only)
                            && ui.button("Use saved point")
                                .on_hover_text("Ignore the control for this step only. Check the layout before clicking.")
                                .clicked()
                        {
                            self.session.use_point();
                        }
                    }
                });
            });
            if let Some(state) = &self.status {
                let color = if state.missing { t.warning } else { t.ink };
                ui.add(Label::new(ui::section(&state.notice.headline).color(color)).truncate())
                    .on_hover_text(&state.notice.headline);
                if let Some(index) = state.index {
                    let step = &guide.steps[index];
                    let how = if state.point_only {
                        "relative point"
                    } else {
                        "UI Automation"
                    };
                    ui.add(
                        Label::new(format!("{}  ·  {how}  ·  {}", step.app, step.caption()))
                            .truncate(),
                    );
                    ui::meter(ui, t, index as f32 / guide.steps.len() as f32, t.accent);
                } else {
                    ui.label("Alt+Tab to the target app. Clicks append only while the indicator is visible.");
                }
                ui.label(ui::small(t, &state.notice.detail));
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Starting the local click observer…");
                });
            }
        });
    }
}

pub(super) fn help(ui: &mut Ui, t: Palette) {
    ScrollArea::vertical().show(ui, |ui| {
        ui.heading("How to use Ghost");
        for (heading, detail) in [
            ("Record only what you want to share", "Choose Record or Append, then Alt+Tab to a visible app. The first eligible left click selects the process. To switch apps, append another recording or opt into recording across apps. Avoid private content and check the red indicator. Ctrl+Shift+F10 stops anywhere."),
            ("Review targets and prompts", "Right-click a step or use Ctrl+Up / Down to reorder, Ctrl+D to duplicate and Ctrl+Delete to remove it. Re-record a target to preserve its prompt. Use point only removes control metadata. Save as a small .ghost file with Ctrl+S."),
            ("Guide someone through the real app", "Open a file with Ctrl+O or drop it here. Review before pressing F5. Switch to the matching window yourself. Click the marked control or the center of the ring. A missing target waits; bring it into view, skip with Ctrl+Shift+F11, or use the saved point for that step."),
            ("Make a local demo video", "Open a guide, choose Demo video, then supply a PNG or JPEG of the client area before each click. Crop or redact first. Adjust movement, pause and zoom. Space or F5 previews here only. Review the entire movie, then export with Ctrl+E. MP4 uses Windows H.264; AVI works without it. Images and timings are never saved in .ghost files."),
            ("Know the limits", "Ghost never launches programs or generates input. No typing, values, screenshots, window titles or videos are recorded. App names, classes, IDs, optional labels and your prompts are plain text. Use the intended window and layout; Ghost cannot distinguish documents in identical windows or verify the outcome of a click."),
        ] {
            ui::panel(ui, t, |ui| {
                ui.label(ui::section(heading));
                ui.label(detail);
            });
        }
    });
}
