use super::{Clip, Engine, MAX_STEPS, Step};
use anyhow::{Context, Result, ensure};
use rusty_ghost_engine::{
    native::{SessionSignal, check_controller},
    session::{Finish, Mode, Session, Status, Update},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::mpsc::TryRecvError;

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Purpose {
    Append,
    Replace,
    Play,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Review {
    purpose: Purpose,
    confirmed: bool,
    window: isize,
    owner: u32,
    labels: bool,
    across: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Control {
    Poll,
    Stop,
    Skip,
    UsePoint,
}

pub(super) struct Active {
    session: Session,
    signal: SessionSignal,
    status: Option<Status>,
    playing: bool,
    replace: Option<usize>,
    captured: usize,
    stopping: bool,
}

impl Active {
    fn report(&self) -> Value {
        let status = self.status.as_ref();
        json!({
            "running": true, "playing": self.playing, "stopping": self.stopping,
            "step": status.and_then(|s|s.index), "captured":self.captured,
            "message":status.map_or("Starting desktop session…",|s|s.notice.headline.as_str()),
            "allowPoint": status.is_some_and(|s|s.missing && !s.point_only),
        })
    }
}

impl Engine {
    pub(super) fn start_desktop(&mut self, review: Review) -> Result<Value> {
        ensure!(
            review.confirmed,
            "Review the scope and confirm the session."
        );
        let playing = review.purpose == Purpose::Play;
        let replace = (review.purpose == Purpose::Replace).then_some(self.selected);
        let mode = if playing {
            ensure!(
                !review.labels && !review.across,
                "Recording options do not apply to playback."
            );
            self.guide.validate()?;
            Mode::Play(self.guide.steps.clone())
        } else {
            let limit = if let Some(i) = replace {
                self.index(i)?;
                ensure!(!review.across, "A replacement takes just one click.");
                1
            } else {
                MAX_STEPS.saturating_sub(self.guide.steps.len())
            };
            ensure!(limit > 0, "The guide has reached the 500-step limit.");
            Mode::Record {
                labels: review.labels,
                across_apps: review.across,
                limit,
            }
        };
        check_controller(review.window, review.owner)?;
        let signal = SessionSignal::default();
        let session = Session::start(&signal, mode)?;
        let active = self.desktop.insert(Active {
            session,
            signal,
            status: None,
            playing,
            replace,
            captured: 0,
            stopping: false,
        });
        Ok(active.report())
    }

    fn accept_step(&mut self, mut step: Step, replace: Option<usize>) -> Result<()> {
        let mut next = self.guide.clone();
        let index = if let Some(i) = replace {
            self.index(i)?;
            step.note.clone_from(&next.steps[i].note);
            next.steps[i] = step;
            i
        } else {
            next.steps.push(step);
            next.steps.len() - 1
        };
        next.validate()?;
        if replace.is_some() {
            self.clips[index] = Clip::default();
        } else {
            self.clips.push(Clip::default());
        }
        self.guide = next;
        self.selected = index;
        Ok(())
    }

    pub(super) fn control_desktop(
        &mut self,
        action: Control,
        step: Option<usize>,
    ) -> Result<Value> {
        let mut active = self.desktop.take().context("Desktop guidance is off.")?;
        let current = active
            .status
            .as_ref()
            .filter(|s| s.index.is_some() && s.index == step);
        match action {
            Control::Stop => {
                active.stopping = true;
                active.session.stop();
            }
            Control::Skip if active.playing && current.is_some() => active.session.skip(),
            Control::UsePoint
                if active.playing && current.is_some_and(|s| s.missing && !s.point_only) =>
            {
                active.session.use_point()
            }
            _ => {}
        }
        if active.signal.pending() {
            loop {
                match active.session.events.try_recv() {
                    Ok(Update::Status(status)) => {
                        if let Some(i) = status.index {
                            self.selected = self.index(i)?;
                        }
                        active.status = Some(status);
                    }
                    Ok(Update::Recorded(step)) => {
                        self.accept_step(step, active.replace)?;
                        active.captured += 1;
                    }
                    Ok(Update::End(outcome)) => {
                        let message = match outcome? {
                            Finish::Played { matched, skipped } => {
                                format!("Finished • {matched} clicked • {skipped} skipped.")
                            }
                            Finish::Stopped if active.playing => "Guided playback stopped.".into(),
                            Finish::Limit if active.replace.is_none() => {
                                "500-step limit reached. Review before saving.".into()
                            }
                            _ => format!(
                                "Recording stopped • {} steps captured. Review targets before saving.",
                                active.captured
                            ),
                        };
                        return Ok(json!({"running": false, "message": message}));
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        anyhow::bail!("Desktop session interrupted.")
                    }
                }
            }
        }
        Ok(self.desktop.insert(active).report())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_ghost_engine::{guide::Relative, video::Timing};

    #[test]
    fn declined_or_missing_review_cannot_begin_a_session() {
        let mut engine = Engine::default();
        let denied = json!({"op":"start_desktop","review":{"purpose":"append", "confirmed":false,
            "window":0,"owner":0,"labels":false,"across":false}});
        assert!(engine.handle(&denied).is_err());
        assert!(engine.handle(&json!({"op":"start_desktop"})).is_err());
        assert!(engine.desktop.is_none());
    }

    #[test]
    fn replacement_preserves_prompt_and_only_resets_the_replaced_clip() -> Result<()> {
        let mut engine = Engine::default();
        let mut step = Step {
            app: "Example.exe".into(),
            class: "Demo".into(),
            at: Relative { x: 0, y: 0 },
            control: None,
            note: "Review before clicking".into(),
        };
        engine.accept_step(step.clone(), None)?;
        engine.accept_step(step.clone(), None)?;
        for clip in &mut engine.clips {
            clip.set_timing(Timing {
                move_ds: 8,
                pause_ds: 14,
                zoom: 160,
            })?;
        }
        step.at.x = 700000;
        step.note.clear();
        engine.accept_step(step, Some(0))?;
        assert_eq!(engine.guide.steps[0].note, "Review before clicking");
        assert_eq!(engine.guide.steps[0].at.x, 700000);
        assert!(!engine.clips[0].changed());
        assert!(engine.clips[1].changed());
        Ok(())
    }
}
