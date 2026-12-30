mod export;
mod render;
mod studio;
#[cfg(test)]
mod tests;

pub use studio::Studio;

use crate::guide::{Guide, Relative};
use anyhow::{Context, Result, ensure};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use std::{
    collections::HashSet,
    fs::File,
    io::{Cursor, Read},
    path::Path,
    sync::Arc,
};
use tiny_skia::{IntSize, Pixmap};

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const FPS: u32 = 30;
const PULSE: u32 = FPS / 3;
const MAX_FILE: u64 = 32 << 20;
const MAX_IMAGES: usize = 384 << 20;

// A screenshot is a snapshot, not a path to follow again at export time.
struct Picture {
    name: String,
    pixels: Pixmap,
}

impl Picture {
    fn open(path: &Path, available: usize) -> Result<Self> {
        ensure!(path.is_file(), "Choose a regular PNG or JPEG file.");
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_FILE + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_FILE,
            "Images may not exceed 32 MiB."
        );
        let format = image::guess_format(&bytes).context("Choose a PNG or JPEG screenshot.")?;
        ensure!(
            matches!(format, ImageFormat::Png | ImageFormat::Jpeg),
            "Only PNG and JPEG screenshots are supported."
        );
        let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(128 << 20);
        reader.limits(limits);
        let mut decoder = reader.into_decoder()?;
        let (w, h) = decoder.dimensions();
        let pixels = u64::from(w) * u64::from(h);
        ensure!(
            (1..=16_777_216).contains(&pixels),
            "Limit each screenshot to 16 megapixels."
        );
        ensure!(
            pixels * 4 <= available as u64,
            "The 384 MiB image budget is full. Reuse a shot or import smaller images."
        );
        let orientation = decoder.orientation()?;
        let mut image = DynamicImage::from_decoder(decoder)?;
        image.apply_orientation(orientation);
        let mut rgba = image.into_rgba8();
        let size = IntSize::from_wh(rgba.width(), rgba.height()).context("Empty screenshot.")?;
        for p in rgba.pixels_mut().filter(|p| p[3] != 255) {
            // Flatten transparency before scaling: hidden RGB must never appear.
            let a = u16::from(p[3]);
            for c in &mut p.0[..3] {
                *c = ((u16::from(*c) * a + 24 * (255 - a)) / 255) as u8;
            }
            p[3] = 255;
        }
        Ok(Self {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            pixels: Pixmap::from_vec(rgba.into_raw(), size).context("Invalid screenshot.")?,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Timing {
    // Integer tenths of a second and percent. All cuts land on frame boundaries.
    move_ds: u32,
    pause_ds: u32,
    zoom: u32,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            move_ds: 12,
            pause_ds: 18,
            zoom: 180,
        }
    }
}

impl Timing {
    fn arrival(self) -> u32 {
        self.move_ds * FPS / 10
    }

    fn frames(self) -> u32 {
        (self.move_ds + self.pause_ds) * FPS / 10
    }
}

#[derive(Clone, Default)]
pub struct Clip {
    picture: Option<Arc<Picture>>,
    timing: Timing,
}

// Parallel to the guide's steps, but deliberately never serialized into it.
#[derive(Default)]
pub struct Track {
    pub clips: Vec<Clip>,
    captions: bool,
}

impl Track {
    pub fn new(count: usize) -> Self {
        Self {
            clips: vec![Clip::default(); count],
            ..Self::default()
        }
    }

    pub fn has_edits(&self) -> bool {
        self.captions
            || self
                .clips
                .iter()
                .any(|c| c.picture.is_some() || c.timing != Timing::default())
    }

    fn start(&self, index: usize) -> u32 {
        self.clips[..index].iter().map(|c| c.timing.frames()).sum()
    }

    fn total(&self) -> u32 {
        self.start(self.clips.len())
    }

    fn locate(&self, mut frame: u32) -> Option<(usize, u32)> {
        for (i, clip) in self.clips.iter().enumerate() {
            let len = clip.timing.frames();
            if frame < len {
                return Some((i, frame));
            }
            frame -= len;
        }
        None
    }

    fn budget_replacing(&self, index: usize) -> usize {
        let mut seen = HashSet::new();
        let used: usize = self
            .clips
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != index)
            .filter_map(|(_, c)| c.picture.as_ref())
            .filter(|p| seen.insert(Arc::as_ptr(p)))
            .map(|p| p.pixels.data().len())
            .sum();
        MAX_IMAGES.saturating_sub(used)
    }

    fn shot(&self, guide: &Guide, index: usize) -> Option<Shot> {
        let view = |i: usize| {
            let clip = &self.clips[i];
            Some(View {
                picture: clip.picture.clone()?,
                at: guide.steps[i].at,
                zoom: clip.timing.zoom as f32 / 100.,
            })
        };
        Some(Shot {
            view: view(index)?,
            previous: index.checked_sub(1).and_then(view),
            index,
            count: self.clips.len(),
            timing: self.clips[index].timing,
            note: if self.captions {
                guide.steps[index].note.clone()
            } else {
                String::new()
            },
        })
    }

    fn movie(&self, guide: &Guide) -> Result<Vec<Shot>> {
        guide.validate()?;
        ensure!(
            self.clips.len() == guide.steps.len(),
            "Reopen the walkthrough to rebuild the video track."
        );
        (0..self.clips.len())
            .map(|i| {
                self.shot(guide, i)
                    .with_context(|| format!("Add a screenshot to step {}.", i + 1))
            })
            .collect()
    }
}

struct View {
    picture: Arc<Picture>,
    at: Relative,
    zoom: f32,
}

struct Shot {
    view: View,
    previous: Option<View>,
    index: usize,
    count: usize,
    timing: Timing,
    note: String,
}
