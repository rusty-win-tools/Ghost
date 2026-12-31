#[path = r"..\..\..\src\video\export\avi.rs"]
mod avi;
#[path = r"..\..\..\src\video\export\mp4.rs"]
mod mp4;
#[path = r"..\..\..\src\video\render.rs"]
mod render;

use crate::guide::{Guide, Relative};
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{Cursor, Read},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
    },
    thread::{self, JoinHandle},
};
use tiny_skia::{IntSize, Pixmap};
use windows_sys::Win32::Storage::FileSystem::MoveFileW;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const FPS: u32 = 30;
const PULSE: u32 = FPS / 3;

struct Picture {
    name: String,
    pixels: Pixmap,
}

impl Picture {
    fn open(path: &Path, available: usize) -> Result<Self> {
        let file = File::open(path)?;
        ensure!(file.metadata()?.is_file(), "Choose a PNG or JPEG file.");
        let mut bytes = Vec::new();
        file.take((32 << 20) + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= 32 << 20,
            "Each still must be 32 MiB or smaller."
        );
        let format = image::guess_format(&bytes)?;
        ensure!(
            matches!(format, ImageFormat::Png | ImageFormat::Jpeg)
                && ImageFormat::from_path(path)? == format,
            "Choose a PNG or JPEG still with the matching filename extension."
        );
        let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(128 << 20);
        reader.limits(limits);
        let mut decoder = reader.into_decoder()?;
        let (w, h) = decoder.dimensions();
        ensure!(
            (1..=16_777_216).contains(&(w as u64 * h as u64)),
            "Each image must be 16 megapixels or smaller."
        );
        ensure!(
            w as usize * h as usize * 4 <= available,
            "The 384 MiB still-image budget is full."
        );
        let orientation = decoder.orientation()?;
        let mut image = DynamicImage::from_decoder(decoder)?;
        image.apply_orientation(orientation);
        let mut rgba = image.into_rgba8();
        for p in rgba.pixels_mut().filter(|p| p[3] != 255) {
            let alpha = u16::from(p[3]);
            for c in &mut p.0[..3] {
                *c = ((u16::from(*c) * alpha + 24 * (255 - alpha)) / 255) as u8;
            }
            p[3] = 255;
        }
        let size = IntSize::from_wh(rgba.width(), rgba.height()).context("Empty still.")?;
        Ok(Self {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            pixels: Pixmap::from_vec(rgba.into_raw(), size).context("Invalid still.")?,
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
pub struct Timing {
    pub move_ds: u32,
    pub pause_ds: u32,
    pub zoom: u32,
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
    pub fn frames(self) -> u32 {
        (self.move_ds + self.pause_ds) * FPS / 10
    }
}

#[derive(Default, Clone)]
pub struct Clip {
    picture: Option<Arc<Picture>>,
    timing: Timing,
}

impl Clip {
    pub fn changed(&self) -> bool {
        self.picture.is_some() || self.timing != Timing::default()
    }
    pub fn info(&self) -> Value {
        json!({"image":self.picture.as_ref().map(|p|&p.name),"timing":self.timing,"frames":self.timing.frames()})
    }
    pub fn set_timing(&mut self, t: Timing) -> Result<()> {
        ensure!(
            (3..=40).contains(&t.move_ds)
                && (5..=120).contains(&t.pause_ds)
                && (100..=300).contains(&t.zoom),
            "Use 0.3–4 s movement, 0.5–12 s pause and 100–300% zoom."
        );
        self.timing = t;
        Ok(())
    }
    pub fn detach(&mut self) {
        self.picture = None;
    }
    pub fn still(&self) -> Result<Value> {
        let Some(pic) = &self.picture else {
            return Ok(Value::Null);
        };
        let (w, h) = (pic.pixels.width(), pic.pixels.height());
        let src = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(w, h, pic.pixels.data())
            .context("Invalid image data.")?;
        let k = (1280.0 / w.max(h) as f64).min(1.);
        let buf = image::imageops::thumbnail(
            &src,
            (w as f64 * k).round().max(1.) as u32,
            (h as f64 * k).round().max(1.) as u32,
        );
        Ok(bitmap(buf.width(), buf.height(), buf.into_raw()))
    }
}

fn available(clips: &[Clip], index: usize) -> usize {
    let mut seen = HashSet::new();
    let used: usize = clips
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != index)
        .filter_map(|(_, c)| c.picture.as_ref())
        .filter(|p| seen.insert(Arc::as_ptr(p)))
        .map(|p| p.pixels.data().len())
        .sum();
    (384_usize << 20).saturating_sub(used)
}

pub fn fill(clips: &mut [Clip], index: usize) -> Result<()> {
    let picture = clips
        .get(index)
        .and_then(|c| c.picture.clone())
        .context("Attach a still here first.")?;
    for clip in &mut clips[index + 1..] {
        clip.picture.get_or_insert_with(|| picture.clone());
    }
    Ok(())
}

pub fn reuse(clips: &mut [Clip], index: usize) -> Result<()> {
    let previous = index
        .checked_sub(1)
        .and_then(|i| clips[i].picture.clone())
        .context("The preceding step needs an image.")?;
    clips[index].picture = Some(previous);
    Ok(())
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

fn shot(guide: &Guide, clips: &[Clip], index: usize, captions: bool) -> Result<Shot> {
    let view = |i: usize| {
        Some(View {
            picture: clips[i].picture.clone()?,
            at: guide.steps[i].at,
            zoom: clips[i].timing.zoom as f32 / 100.,
        })
    };
    Ok(Shot {
        view: view(index).with_context(|| format!("Attach a still to step {}.", index + 1))?,
        previous: index.checked_sub(1).and_then(view),
        index,
        count: clips.len(),
        timing: clips[index].timing,
        note: if captions {
            guide.steps[index].note.clone()
        } else {
            String::new()
        },
    })
}

fn bitmap(width: u32, height: u32, mut rgba: Vec<u8>) -> Value {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    json!({"width":width,"height":height,"pixels":STANDARD.encode(rgba)})
}

pub fn preview(
    guide: &Guide,
    clips: &[Clip],
    index: usize,
    frame: u32,
    captions: bool,
) -> Result<Value> {
    let shot = shot(guide, clips, index, captions)?;
    let frame = shot.render(frame.min(shot.timing.frames() - 1), true);
    Ok(bitmap(frame.width(), frame.height(), frame.take()))
}

struct Pending {
    path: PathBuf,
    created: bool,
}
impl Drop for Pending {
    fn drop(&mut self) {
        if self.created {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[derive(Default)]
struct Progress {
    done: AtomicU32,
    cancel: AtomicBool,
}
impl Progress {
    fn check(&self) -> Result<()> {
        ensure!(!self.cancel.load(Relaxed), "Video export cancelled.");
        Ok(())
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn frames(
    shots: &[Shot],
    progress: &Progress,
    mut emit: impl FnMut(u32, Option<&[u8]>) -> Result<()>,
) -> Result<()> {
    let mut index = 0;
    for shot in shots {
        for frame in 0..shot.timing.frames() {
            progress.check()?;
            let raster =
                (frame <= shot.timing.arrival() + PULSE).then(|| shot.render(frame, false));
            emit(index, raster.as_ref().map(|p| p.data()))?;
            index += 1;
            progress.done.store(index, Relaxed);
        }
    }
    Ok(())
}

fn publish(path: &Path, shots: &[Shot], progress: &Progress) -> Result<()> {
    ensure!(!path.try_exists()?, "Choose an unused movie filename.");
    let mut pending = Pending {
        path: path.with_added_extension(format!("{}.pending", std::process::id())),
        created: false,
    };
    progress.check()?;
    match path.extension().and_then(|s| s.to_str()) {
        Some("avi") => avi::encode(&mut pending, shots, progress)?,
        Some("mp4") => mp4::encode(&mut pending, shots, progress)
            .context("MP4 encoding failed. Try AVI instead.")?,
        _ => anyhow::bail!("Choose MP4 or AVI."),
    }
    progress.check()?;
    ensure!(pending.path.metadata()?.len() > 0, "Empty movie.");
    // MoveFileW never replaces a file that appeared while encoding.
    if unsafe { MoveFileW(wide(&pending.path).as_ptr(), wide(path).as_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error()).context("Cannot publish the movie.");
    }
    pending.created = false;
    Ok(())
}

enum Completed {
    Movie,
    Pictures {
        index: usize,
        pictures: Vec<Arc<Picture>>,
    },
}

pub struct Job {
    worker: Option<JoinHandle<Result<Completed>>>,
    progress: Arc<Progress>,
    total: u32,
}

impl Job {
    pub fn import(clips: &[Clip], index: usize, mut paths: Vec<PathBuf>) -> Result<Self> {
        let slots = clips.get(index..).context("Choose a step to begin.")?;
        let empty = slots.iter().take_while(|c| c.picture.is_none()).count();
        ensure!(
            !slots.is_empty() && !paths.is_empty(),
            "Select a step and at least one image."
        );
        ensure!(
            paths.len() == 1 || paths.len() <= empty,
            "Multiple stills need consecutive empty steps. Choose one picture to replace an existing still."
        );
        paths.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
        let mut budget = available(clips, index);
        let total = paths.len() as u32;
        let progress = Arc::new(Progress::default());
        let p = progress.clone();
        let worker = thread::Builder::new()
            .name("Ghost stills".into())
            .spawn(move || {
                let mut pictures = Vec::with_capacity(paths.len());
                for (i, path) in paths.iter().enumerate() {
                    p.check()?;
                    let picture = Picture::open(path, budget).with_context(|| {
                        format!("Could not load the still for step {}.", index + i + 1)
                    })?;
                    budget -= picture.pixels.data().len();
                    pictures.push(Arc::new(picture));
                    p.done.fetch_add(1, Relaxed);
                }
                Ok(Completed::Pictures { index, pictures })
            })?;
        Ok(Self {
            worker: Some(worker),
            progress,
            total,
        })
    }

    pub fn start(guide: &Guide, clips: &[Clip], path: PathBuf, captions: bool) -> Result<Self> {
        guide.validate()?;
        let shots = (0..clips.len())
            .map(|i| shot(guide, clips, i, captions))
            .collect::<Result<Vec<_>>>()?;
        let total = shots.iter().map(|s| s.timing.frames()).sum();
        let progress = Arc::new(Progress::default());
        let p = progress.clone();
        let worker = thread::Builder::new()
            .name("Ghost movie".into())
            .spawn(move || publish(&path, &shots, &p).map(|_| Completed::Movie))?;
        Ok(Self {
            worker: Some(worker),
            progress,
            total,
        })
    }
    pub fn status(&self) -> Value {
        json!({"done":self.progress.done.load(Relaxed),"total":self.total,"running":!self.finished()})
    }
    pub fn finished(&self) -> bool {
        self.worker.as_ref().is_none_or(|w| w.is_finished())
    }
    pub fn cancel(&self) {
        self.progress.cancel.store(true, Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.progress.cancel.load(Relaxed)
    }
    pub fn join(&mut self, clips: &mut [Clip]) -> Result<()> {
        if let Some(w) = self.worker.take() {
            let completed = w
                .join()
                .map_err(|_| anyhow::anyhow!("Video worker stopped."))??;
            if let Completed::Pictures { index, pictures } = completed {
                self.progress.check()?;
                let slots = clips
                    .get_mut(index..index + pictures.len())
                    .context("The video track changed.")?;
                for (clip, picture) in slots.iter_mut().zip(pictures) {
                    clip.picture = Some(picture);
                }
            }
        }
        Ok(())
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn shot() -> Shot {
        let mut pixels = Pixmap::new(90, 60).unwrap();
        pixels.fill(tiny_skia::Color::WHITE);
        let picture = Arc::new(Picture {
            name: "Synthetic".into(),
            pixels,
        });
        Shot {
            view: View {
                picture,
                at: Relative {
                    x: 250000,
                    y: 800000,
                },
                zoom: 1.8,
            },
            previous: None,
            index: 0,
            count: 1,
            timing: Timing {
                move_ds: 3,
                pause_ds: 5,
                zoom: 180,
            },
            note: String::new(),
        }
    }
    #[test]
    fn fill_shares_photos_without_overwriting_later_stills_or_timings() -> Result<()> {
        let mut clips = vec![Clip::default(); 4];
        let first = shot().view.picture;
        let other = shot().view.picture;
        clips[0].picture = Some(first.clone());
        clips[1].timing.zoom = 225;
        clips[2].picture = Some(other.clone());
        assert!(Job::import(&clips, 1, vec!["a.png".into(), "b.png".into()]).is_err());
        fill(&mut clips, 0)?;
        assert_eq!(clips[1].timing.zoom, 225);
        assert!(Arc::ptr_eq(clips[1].picture.as_ref().unwrap(), &first));
        assert!(Arc::ptr_eq(clips[2].picture.as_ref().unwrap(), &other));
        assert!(Arc::ptr_eq(clips[3].picture.as_ref().unwrap(), &first));
        assert_eq!(
            available(&clips, 0),
            (384 << 20) - 2 * first.pixels.data().len()
        );
        Ok(())
    }

    #[test]
    fn cancelling_a_completed_batch_before_commit_preserves_the_track() -> Result<()> {
        let mut clips = [Clip::default(), Clip::default()];
        let worker = thread::spawn(|| {
            Ok(Completed::Pictures {
                index: 0,
                pictures: vec![shot().view.picture, shot().view.picture],
            })
        });
        let mut job = Job {
            worker: Some(worker),
            progress: Default::default(),
            total: 2,
        };
        job.cancel();
        assert!(job.join(&mut clips).is_err());
        assert!(clips.iter().all(|clip| !clip.changed()));
        Ok(())
    }

    #[test]
    fn synthetic_avi_is_decodable_and_never_overwritten() -> Result<()> {
        let path = PathBuf::from(format!("ghost-preview-check-{}.avi", std::process::id()));
        let shots = [shot()];
        publish(&path, &shots, &Progress::default())?;
        let duplicate = publish(&path, &shots, &Progress::default());
        let result = fs::read(&path);
        fs::remove_file(path)?;
        let data = result?;
        assert!(duplicate.is_err());
        let start = data
            .windows(4)
            .position(|v| v == b"00dc")
            .context("Missing frame")?
            + 8;
        let decoded = image::load_from_memory(&data[start..])?;
        assert_eq!((decoded.width(), decoded.height()), (WIDTH, HEIGHT));
        Ok(())
    }
    #[test]
    fn cancel_stops_before_next_frame_and_preview_has_a_marker() {
        let frame = shot().render(9, true);
        assert_eq!((frame.width(), frame.height()), (640, 360));
        let p = Progress::default();
        let r = frames(&[shot()], &p, |_, _| {
            p.cancel.store(true, Relaxed);
            Ok(())
        });
        assert!(r.is_err());
        assert_eq!(p.done.load(Relaxed), 1);
    }
}
