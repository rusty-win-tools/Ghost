use super::super::{
    Picture,
    export::{self, Format, Progress},
};
use crate::Document;
use anyhow::{Context as _, Result, anyhow, ensure};
use pulse_ui::{eframe, egui::Context};
use std::{
    path::PathBuf,
    sync::{Arc, atomic::Ordering::Relaxed, mpsc},
    thread,
};

pub(super) enum Done {
    Pictures(usize, Vec<Arc<Picture>>),
    Saved(PathBuf),
    Cancelled,
}

pub(super) struct Job {
    result: mpsc::Receiver<Result<Done>>,
    progress: Arc<Progress>,
    pub total: Option<u32>,
}

impl Job {
    fn start(
        ctx: &Context,
        total: Option<u32>,
        work: impl FnOnce(&Progress) -> Result<Done> + Send + 'static,
    ) -> Result<Self> {
        let progress = Arc::<Progress>::default();
        let signal = progress.clone();
        let ctx = ctx.clone();
        let (send, result) = mpsc::channel();
        thread::Builder::new()
            .name("Ghost video".into())
            .spawn(move || {
                let _ = send.send(work(&signal));
                ctx.request_repaint();
            })?;
        Ok(Self {
            result,
            progress,
            total,
        })
    }

    pub(super) fn import(
        ctx: &Context,
        frame: &eframe::Frame,
        doc: &Document,
        dropped: Vec<PathBuf>,
    ) -> Result<Self> {
        let index = doc.selected;
        let available = doc.video.budget_replacing(index);
        let empty = doc.video.clips[index..]
            .iter()
            .take_while(|c| c.picture.is_none())
            .count();
        let picker = rfd::FileDialog::new()
            .set_parent(frame)
            .add_filter("Screenshot", &["png", "jpg", "jpeg"])
            .set_title("Choose screenshots in step order (sorted by file name)");
        Self::start(ctx, None, move |progress| {
            let mut paths = if dropped.is_empty() {
                let Some(files) = picker.pick_files() else {
                    return Ok(Done::Cancelled);
                };
                files
            } else {
                dropped
            };
            ensure!(
                paths.len() == 1 || paths.len() <= empty,
                "Multiple images need consecutive empty steps. Choose one image to replace this step."
            );
            paths.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
            let mut budget = available;
            let mut pictures = Vec::new();
            for path in paths {
                progress.check()?;
                let picture = Picture::open(&path, budget).with_context(|| {
                    format!("Cannot load image for step {}", index + pictures.len() + 1)
                })?;
                budget -= picture.pixels.data().len();
                pictures.push(Arc::new(picture));
                progress.done.fetch_add(1, Relaxed);
            }
            progress.check()?;
            Ok(Done::Pictures(index, pictures))
        })
    }

    pub(super) fn export(
        ctx: &Context,
        frame: &eframe::Frame,
        doc: &Document,
        format: Format,
    ) -> Result<Self> {
        let shots = doc.video.movie(&doc.guide)?;
        let ext = format.extension();
        let picker = rfd::FileDialog::new()
            .set_parent(frame)
            .set_title("Export to a new video file")
            .add_filter("Demo video", &[ext])
            .set_file_name(format!("Walkthrough.{ext}"));
        Self::start(ctx, Some(doc.video.total()), move |progress| {
            let Some(path) = picker.save_file() else {
                return Ok(Done::Cancelled);
            };
            export::save(&path, format, &shots, progress)?;
            Ok(Done::Saved(path))
        })
    }

    pub(super) fn poll(&self) -> Option<Result<Done>> {
        match self.result.try_recv() {
            Ok(Err(_)) if self.cancelled() => Some(Ok(Done::Cancelled)),
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(anyhow!(
                "Video operation interrupted. Check the destination and retry."
            ))),
        }
    }

    pub(super) fn done(&self) -> u32 {
        self.progress.done.load(Relaxed)
    }

    pub(super) fn cancelled(&self) -> bool {
        self.progress.cancel.load(Relaxed)
    }

    pub(super) fn cancel(&self) {
        self.progress.cancel.store(true, Relaxed);
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
    }
}
