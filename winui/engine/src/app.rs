use anyhow::{Context, Result, ensure};
use rusty_ghost_engine::{
    guide::{Guide, MAX_STEPS, Relative, Step},
    target::{Mouse, Playback, Point, Rect, Target},
    video::{self, Clip, Job, Timing},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[path = "desktop_guide.rs"]
mod desktop_guide;
use desktop_guide::{Active, Control, Review};

#[derive(Default)]
pub struct Engine {
    guide: Guide,
    saved: Guide,
    clips: Vec<Clip>,
    selected: usize,
    job: Option<Job>,
    desktop: Option<Active>,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    State,
    New {
        discard: bool,
    },
    Open {
        paths: [PathBuf; 1],
        discard: bool,
    },
    Save {
        path: PathBuf,
        replace: bool,
    },
    Apply {
        index: Option<usize>,
        title: String,
        app: String,
        class: String,
        note: String,
        at: Relative,
    },
    Select {
        index: usize,
    },
    Delete {
        index: usize,
        confirmed: bool,
    },
    Duplicate {
        index: usize,
    },
    Move {
        index: usize,
        to: usize,
    },
    PointOnly {
        index: usize,
        confirmed: bool,
    },
    Attach {
        index: usize,
        paths: Vec<PathBuf>,
    },
    Fill {
        index: usize,
    },
    Reuse {
        index: usize,
    },
    Detach {
        index: usize,
    },
    Still {
        index: usize,
    },
    Timing {
        index: usize,
        timing: Timing,
    },
    Preview {
        index: usize,
        frame: u32,
        captions: bool,
    },
    Rehearse {
        index: usize,
        width: i32,
        height: i32,
        down: [i32; 2],
        up: [i32; 2],
        ms: u32,
    },
    StartDesktop {
        review: Review,
    },
    Desktop {
        action: Control,
        step: Option<usize>,
    },
    Export {
        folder: PathBuf,
        name: String,
        format: String,
        captions: bool,
        confirmed: bool,
    },
    Progress,
    Cancel,
}

fn local(path: &Path) -> Result<()> {
    ensure!(
        crate::store::local(path)
            && !path
                .components()
                .any(|c| c == std::path::Component::ParentDir),
        "Choose an absolute local path."
    );
    let drive = path.as_os_str().as_encoded_bytes()[0];
    let root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
    let kind = unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) };
    ensure!(matches!(kind, 2 | 3 | 5 | 6), "Choose a local drive.");
    Ok(())
}

fn input_file(path: &Path) -> Result<()> {
    local(path)?;
    ensure!(
        path.symlink_metadata()?.is_file(),
        "Choose a regular file, not a link or folder."
    );
    Ok(())
}

// The target is projected inside the preview's client-area mockup only.
fn rehearsal(step: &Step, w: i32, h: i32, down: [i32; 2], up: [i32; 2], ms: u32) -> Result<bool> {
    let client = Rect::new(0, 0, w, h).context("Invalid rehearsal surface.")?;
    let area = step.control.as_ref().and_then(|c| {
        let a = client.project(c.min);
        let b = client.project(c.max);
        Rect::new(a.x, a.y, b.x + 1, b.y + 1)
    });
    let mut playback = Playback::default();
    playback.track(Some(Target {
        root: 1,
        client,
        point: client.project(step.at),
        area,
        dpi: 96,
    }));
    let press = Mouse {
        root: 1,
        down: true,
        time: 0,
        point: Point {
            x: down[0],
            y: down[1],
        },
        visible: playback.visible_id(),
    };
    playback.mouse(press);
    Ok(playback.mouse(Mouse {
        down: false,
        time: ms,
        point: Point { x: up[0], y: up[1] },
        ..press
    }))
}

impl Engine {
    fn can_replace(&self, confirmed: bool) -> Result<()> {
        ensure!(
            confirmed || (self.guide == self.saved && !self.clips.iter().any(Clip::changed)),
            "Confirm discarding the unsaved draft and session-only media."
        );
        Ok(())
    }

    fn index(&self, index: usize) -> Result<usize> {
        ensure!(index < self.guide.steps.len(), "Choose a step.");
        Ok(index)
    }

    pub fn handle(&mut self, request: &Value) -> Result<Value> {
        use Request::*;
        let cmd = serde_json::from_value::<Request>(request.clone())?;
        if let Desktop { action, step } = cmd {
            return self.control_desktop(action, step);
        }
        ensure!(self.desktop.is_none(), "Stop desktop guidance first.");
        if let Some(job) = self.job.as_mut() {
            match cmd {
                Progress => {}
                Cancel => job.cancel(),
                _ => anyhow::bail!("Finish or cancel the current video first."),
            }
            if job.finished() {
                let mut job = self.job.take().unwrap();
                if let Err(error) = job.join(&mut self.clips) {
                    if !job.cancelled() {
                        return Err(error);
                    }
                    let mut state = job.status();
                    state["cancelled"] = json!(true);
                    return Ok(state);
                }
                return Ok(job.status());
            }
            return Ok(
                json!({"running":true,"done":job.status()["done"],"total":job.status()["total"]}),
            );
        }
        match cmd {
            State => {}
            StartDesktop { review } => return self.start_desktop(review),
            Desktop { .. } => unreachable!(),
            New { discard } => {
                self.can_replace(discard)?;
                *self = Self::default();
            }
            Open {
                paths: [path],
                discard,
            } => {
                self.can_replace(discard)?;
                input_file(&path)?;
                let guide = Guide::load(&path)?;
                *self = Self {
                    saved: guide.clone(),
                    clips: vec![Clip::default(); guide.steps.len()],
                    guide,
                    ..Default::default()
                };
            }
            Save { path, replace } => {
                local(&path)?;
                ensure!(
                    replace || !path.try_exists()?,
                    "Confirm replacing the existing file."
                );
                self.guide.save(&path)?;
                self.saved = self.guide.clone();
            }
            Apply {
                index,
                title,
                app,
                class,
                note,
                at,
            } => {
                let mut draft = self.guide.clone();
                draft.title = title;
                let mut step = Step {
                    app,
                    class,
                    note,
                    at,
                    control: None,
                };
                let i = if let Some(index) = index {
                    let i = self.index(index)?;
                    let old = &draft.steps[i];
                    ensure!(
                        old.control.is_none()
                            || (old.app == step.app
                                && old.class == step.class
                                && old.at == step.at),
                        "Choose Use point only before moving a control target."
                    );
                    step.control = old.control.clone();
                    draft.steps[i] = step;
                    i
                } else {
                    draft.steps.push(step);
                    draft.steps.len() - 1
                };
                draft.validate()?;
                if index.is_none() {
                    self.clips.push(Clip::default());
                }
                self.guide = draft;
                self.selected = i;
            }
            Select { index } => self.selected = self.index(index)?,
            Delete { index, confirmed } => {
                self.index(index)?;
                ensure!(confirmed, "Confirm deleting the step and its image.");
                self.guide.steps.remove(index);
                self.clips.remove(index);
                self.selected = index.min(self.clips.len().saturating_sub(1));
            }
            Duplicate { index } => {
                self.index(index)?;
                ensure!(
                    self.clips.len() < MAX_STEPS,
                    "A guide supports at most {MAX_STEPS} steps."
                );
                self.guide
                    .steps
                    .insert(index + 1, self.guide.steps[index].clone());
                self.clips.insert(index + 1, self.clips[index].clone());
                self.selected = index + 1;
            }
            Move { index, to } => {
                self.index(index)?;
                self.index(to)?;
                let step = self.guide.steps.remove(index);
                let clip = self.clips.remove(index);
                self.guide.steps.insert(to, step);
                self.clips.insert(to, clip);
                self.selected = to;
            }
            PointOnly { index, confirmed } => {
                self.index(index)?;
                ensure!(confirmed, "Confirm removing control metadata.");
                self.guide.steps[index].control = None;
            }
            Attach { index, paths } => {
                self.index(index)?;
                ensure!(
                    (1..=MAX_STEPS).contains(&paths.len()),
                    "Select up to {MAX_STEPS} stills."
                );
                for path in &paths {
                    ensure!(
                        path.extension().is_some_and(|ext| ["png", "jpg", "jpeg"]
                            .iter()
                            .any(|s| ext.eq_ignore_ascii_case(s))),
                        "Choose only PNG or JPEG screenshots."
                    );
                    input_file(path)?;
                }
                self.job = Some(Job::import(&self.clips, index, paths)?);
                return Ok(json!(true));
            }
            Fill { index } => {
                self.index(index)?;
                video::fill(&mut self.clips, index)?;
            }
            Reuse { index } => {
                self.index(index)?;
                video::reuse(&mut self.clips, index)?;
            }
            Detach { index } => {
                self.index(index)?;
                self.clips[index].detach();
            }
            Still { index } => return self.clips[self.index(index)?].still(),
            Timing { index, timing } => {
                self.index(index)?;
                self.clips[index].set_timing(timing)?;
            }
            Preview {
                index,
                frame,
                captions,
            } => {
                return video::preview(
                    &self.guide,
                    &self.clips,
                    self.index(index)?,
                    frame,
                    captions,
                );
            }
            Rehearse {
                index,
                width,
                height,
                down,
                up,
                ms,
            } => {
                let step = &self.guide.steps[self.index(index)?];
                return Ok(json!({"hit":rehearsal(step,width,height,down,up,ms)?}));
            }
            Export {
                folder,
                name,
                format,
                captions,
                confirmed,
            } => {
                ensure!(confirmed, "Review the video and confirm export.");
                local(&folder)?;
                ensure!(folder.is_dir(), "Choose a folder.");
                ensure!(
                    matches!(format.as_str(), "avi" | "mp4"),
                    "Choose MP4 or AVI."
                );
                ensure!(
                    !name.trim().is_empty()
                        && name.len() <= 160
                        && !name.ends_with([' ', '.'])
                        && name
                            .chars()
                            .all(|c| c.is_alphanumeric() || " -_.".contains(c)),
                    "Use a movie name with letters, numbers, spaces, hyphens, dots or underscores."
                );
                let path = folder.join(format!("{name}.{format}"));
                local(&path)?;
                self.job = Some(Job::start(&self.guide, &self.clips, path, captions)?);
                return Ok(json!(true));
            }
            Progress | Cancel => return Ok(json!({"running":false,"done":0,"total":0})),
        }
        let rows = self
            .guide
            .steps
            .iter()
            .zip(&self.clips)
            .map(|(s, c)| {
                json!({"app":s.app,"class":s.class,"note":s.note,"caption":s.caption(),"at":s.at,
                "control":s.control,"clip":c.info()})
            })
            .collect::<Vec<_>>();
        Ok(
            json!({"title":self.guide.title,"steps":rows,"selected":self.selected,
            "dirty":self.guide!=self.saved,"media":self.clips.iter().any(Clip::changed)}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add() -> Value {
        json!({"op":"apply","title":"Example","app":"Example.exe","class":"Frame","at":{"x":500000,"y":250000},"note":"Pick a point"})
    }

    #[test]
    fn local_rehearsal_only_accepts_a_completed_click_on_the_marker() -> Result<()> {
        let mut e = Engine::default();
        e.handle(&add())?;
        let step = &e.guide.steps[0];
        assert!(rehearsal(step, 600, 400, [299, 100], [301, 100], 130)?);
        assert!(!rehearsal(step, 600, 400, [291, 100], [309, 100], 120)?);
        assert!(!rehearsal(step, 600, 400, [300, 300], [300, 300], 150)?);
        Ok(())
    }

    #[test]
    fn rejected_edit_and_switch_preserve_inline_draft() -> Result<()> {
        let mut e = Engine::default();
        e.handle(&add())?;
        let old = e.guide.clone();
        let mut invalid = add();
        invalid["index"] = json!(0);
        invalid["app"] = json!("D:\\Test.exe");
        assert!(e.handle(&invalid).is_err());
        assert!(e.handle(&json!({"op":"new","discard":false})).is_err());
        for paths in [
            json!([]),
            json!(["one.ghost", "two.ghost"]),
            json!(["demo.ghost"]),
        ] {
            assert!(
                e.handle(&json!({"op":"open","paths":paths,"discard":true}))
                    .is_err()
            );
        }
        assert_eq!(e.guide, old);
        Ok(())
    }

    #[test]
    fn timeline_moves_with_steps_but_never_enters_the_guide() -> Result<()> {
        let mut e = Engine::default();
        e.handle(&add())?;
        e.handle(&json!({"op":"duplicate","index":0}))?;
        let saved = serde_json::to_vec(&e.guide)?;
        e.handle(
            &json!({"op":"timing","index":1,"timing":{"move_ds":5,"pause_ds":15,"zoom":120}}),
        )?;
        let state = e.handle(&json!({"op":"move","index":1,"to":0}))?;
        assert_eq!(state["steps"][0]["clip"]["frames"], 60);
        assert_eq!(serde_json::to_vec(&e.guide)?, saved);
        Ok(())
    }
}
