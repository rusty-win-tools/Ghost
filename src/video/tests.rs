use super::{
    export::{Format, Progress, save},
    *,
};
use crate::{
    Document,
    guide::{SCALE, Step},
};
use image::{Rgb, RgbImage, Rgba, RgbaImage};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = PathBuf::from(format!(
            ".ghost-movie-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn step(x: u32) -> Step {
    Step {
        app: "Fixture.exe".into(),
        class: "Frame".into(),
        at: Relative { x, y: 400_000 },
        note: "A private note".into(),
        control: None,
    }
}

fn picture() -> Arc<Picture> {
    let pixels = RgbaImage::from_fn(400, 184, |x, _| {
        if x < 200 {
            Rgba([222, 20, 30, 255])
        } else {
            Rgba([20, 42, 225, 255])
        }
    });
    Arc::new(Picture {
        name: "Synthetic.png".into(),
        pixels: Pixmap::from_vec(pixels.into_raw(), IntSize::from_wh(400, 184).unwrap()).unwrap(),
    })
}

pub(super) fn shot() -> Shot {
    let mut doc = Document::default();
    doc.recorded(step(850_000), None);
    doc.video.clips[0].picture = Some(picture());
    doc.video.clips[0].timing = Timing {
        move_ds: 1,
        pause_ds: 1,
        zoom: 200,
    };
    doc.video.movie(&doc.guide).unwrap().remove(0)
}

#[test]
fn image_import_checks_the_budget_and_freezes_only_visible_pixels() {
    let dir = Fixture::new();
    let png = dir.0.join("shot.png");
    RgbaImage::from_pixel(32, 16, Rgba([198, 56, 90, 0]))
        .save(&png)
        .unwrap();
    assert!(Picture::open(&png, 1024).is_err());
    let snapshot = Picture::open(&png, MAX_IMAGES).unwrap();
    fs::write(&png, b"not an image").unwrap();
    assert!(Picture::open(&png, MAX_IMAGES).is_err());
    assert_eq!(&snapshot.pixels.data()[..4], &[24, 24, 24, 255]);
    let jpg = dir.0.join("shot.jpg");
    RgbImage::from_pixel(24, 24, Rgb([15, 210, 15]))
        .save(&jpg)
        .unwrap();
    let jpeg = Picture::open(&jpg, MAX_IMAGES).unwrap();
    assert!(jpeg.pixels.data()[1] > 200);
}

#[test]
fn images_and_edits_follow_the_step_without_changing_the_guide_format() {
    let mut doc = Document::default();
    doc.recorded(step(0), None);
    doc.recorded(step(SCALE), None);
    let original = serde_json::to_vec(&doc.guide).unwrap();
    doc.video.clips[1].picture = Some(picture());
    doc.video.clips[1].timing.pause_ds = 27;
    assert!(doc.video.movie(&doc.guide).is_err());
    assert_eq!(original, serde_json::to_vec(&doc.guide).unwrap());
    doc.reorder(-1);
    let first = doc.video.shot(&doc.guide, 0).unwrap();
    assert_eq!(first.view.at.x, SCALE);
    assert!(first.note.is_empty());
    assert_eq!(doc.video.locate(116), Some((0, 116)));
    assert_eq!(doc.video.locate(117), Some((1, 0)));
    assert_eq!(doc.video.locate(doc.video.total()), None);
    doc.video.clips[1].picture = doc.video.clips[0].picture.clone();
    assert_eq!(
        doc.video.budget_replacing(0),
        MAX_IMAGES - first.view.picture.pixels.data().len()
    );
    doc.video.captions = true;
    let movie = doc.video.movie(&doc.guide).unwrap();
    assert_eq!(movie[1].note, "A private note");
    assert_eq!(movie[1].previous.as_ref().unwrap().at.x, SCALE);
    doc.recorded(step(15), Some(0));
    assert!(doc.video.clips[0].picture.is_none());
    assert!(doc.video.clips[1].picture.is_some());
}

#[test]
fn preview_and_export_pan_to_the_same_target_and_hold_after_the_click() {
    let mut shot = shot();
    shot.timing.pause_ds = 18;
    let pixel = |frame: &Pixmap, x: u32, y: u32| -> [u8; 4] {
        let i = ((y * frame.width() + x) * 4) as usize;
        frame.data()[i..i + 4].try_into().unwrap()
    };
    let start = shot.render(0, false);
    let click = shot.render(shot.timing.arrival(), false);
    let preview = shot.render(shot.timing.arrival(), true);
    assert_eq!(pixel(&start, 180, 300), [222, 20, 30, 255]);
    assert_eq!(pixel(&click, 180, 300), [20, 42, 225, 255]);
    assert_eq!(pixel(&click, 180, 300), pixel(&preview, 90, 150));
    // At 2x zoom the right edge clamps the crop, placing the target at (880, 316).
    let halo = pixel(&click, 859, 316);
    assert!(halo[1] > 210 && halo[0] < 100, "{halo:?}");
    assert!(pixel(&click, 888, 330)[0] > 230);
    let hold = shot.render(shot.timing.arrival() + PULSE, true);
    assert_ne!(hold.data(), preview.data());
    assert_eq!(
        hold.data(),
        shot.render(shot.timing.frames() - 1, true).data()
    );
}

#[test]
fn offline_avi_index_seeks_to_decodable_first_and_last_frames() {
    let dir = Fixture::new();
    let path = dir.0.join("Demo 01.avi");
    let shots = [shot()];
    let progress = Progress::default();
    save(&path, Format::Avi, &shots, &progress).unwrap();
    let bytes = fs::read(&path).unwrap();
    let le = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
    let tag = |fourcc: &[u8]| bytes.windows(4).position(|w| w == fourcc).unwrap();
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(le(4) + 8, bytes.len());
    assert_eq!(&bytes[8..12], b"AVI ");
    let count = le(tag(b"avih") + 24);
    assert_eq!(count, 6);
    assert_eq!(progress.done.load(Relaxed), 6);
    assert_eq!(le(tag(b"strh") + 32), 30);
    let movi = tag(b"movi");
    let idx = movi + le(movi - 4);
    assert_eq!(&bytes[idx..idx + 4], b"idx1");
    assert_eq!(le(idx + 4), count * 16);
    let decode = |i| {
        let entry = idx + 8 + i * 16;
        let start = movi + le(entry + 8);
        let size = le(entry + 12);
        assert_eq!(&bytes[start..start + 4], b"00dc");
        assert_eq!(le(start + 4), size);
        image::load_from_memory(&bytes[start + 8..start + 8 + size])
            .unwrap()
            .into_rgb8()
    };
    let first = decode(0);
    let last = decode(count - 1);
    assert_eq!(last.dimensions(), (1280, 720));
    assert!(first.get_pixel(180, 300)[0] > 200);
    assert!(last.get_pixel(180, 300)[2] > 200);
    assert!(save(&path, Format::Avi, &shots, &Progress::default()).is_err());
    assert_eq!(bytes, fs::read(path).unwrap());
}

#[test]
fn errors_and_cancel_do_not_publish_or_remove_someone_elses_pending_file() {
    let dir = Fixture::new();
    let path = dir.0.join("out.avi");
    let shots = [shot()];
    let progress = Progress::default();
    let pending = path.with_added_extension(format!("{}.pending", std::process::id()));
    fs::write(&pending, b"keep").unwrap();
    assert!(save(&path, Format::Avi, &shots, &progress).is_err());
    assert_eq!(fs::read(&pending).unwrap(), b"keep");
    fs::remove_file(&pending).unwrap();
    progress.cancel.store(true, Relaxed);
    assert!(save(&path, Format::Avi, &shots, &progress).is_err());
    assert!(!pending.exists() && !path.exists());
}

#[test]
#[ignore = "requires Windows Media Foundation with the H.264 encoder"]
fn windows_mp4_contains_h264_video_and_a_sample_for_each_frame() {
    let dir = Fixture::new();
    let path = dir.0.join("Demo 01.mp4");
    save(&path, Format::Mp4, &[shot()], &Progress::default()).unwrap();
    let bytes = fs::read(path).unwrap();
    assert_eq!(&bytes[4..8], b"ftyp");
    for tag in [b"moov", b"mdat", b"avc1"] {
        assert!(bytes.windows(4).any(|w| w == tag));
    }
    let sizes = bytes.windows(4).position(|w| w == b"stsz").unwrap();
    let samples = u32::from_be_bytes(bytes[sizes + 12..sizes + 16].try_into().unwrap());
    assert_eq!(samples, 6);
}
