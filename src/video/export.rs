mod avi;
mod mp4;

use super::{FPS, HEIGHT, PULSE, Shot, WIDTH};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
};
use windows_sys::Win32::Storage::FileSystem::MoveFileW;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Format {
    #[default]
    Mp4,
    Avi,
}

impl Format {
    pub(super) fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Avi => "avi",
        }
    }
}

#[derive(Default)]
pub(super) struct Progress {
    pub(super) cancel: AtomicBool,
    pub(super) done: AtomicU32,
}

impl Progress {
    pub(super) fn check(&self) -> Result<()> {
        ensure!(!self.cancel.load(Relaxed), "Cancelled.");
        Ok(())
    }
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

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

pub(super) fn save(path: &Path, format: Format, shots: &[Shot], progress: &Progress) -> Result<()> {
    let extension = format.extension();
    ensure!(
        path.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case(extension)),
        "Choose a .{extension} file."
    );
    ensure!(!shots.is_empty(), "Add at least one step.");
    let path = std::path::absolute(path)?;
    ensure!(
        !path.try_exists()?,
        "Choose a new file name. Videos never overwrite existing files."
    );
    progress.check()?;
    let mut pending = Pending {
        path: path.with_added_extension(format!("{}.pending", std::process::id())),
        created: false,
    };
    match format {
        Format::Mp4 => mp4::encode(&mut pending, shots, progress)
            .context("MP4 failed. Check Windows Media Foundation / Media Feature Pack, or select offline AVI and retry")?,
        Format::Avi => avi::encode(&mut pending, shots, progress)?,
    }
    progress.check()?;
    ensure!(
        pending.path.metadata()?.len() > 0,
        "The encoder returned an empty video."
    );
    // Unlike rename, MoveFileW will not replace a file created while encoding.
    if unsafe { MoveFileW(wide(&pending.path).as_ptr(), wide(&path).as_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error())
            .context("Cannot publish video. Choose a new name or folder");
    }
    pending.created = false;
    Ok(())
}

// None repeats the previous raster on a stationary hold. Keep a constant frame rate
// while avoiding another render and color conversion (or JPEG encode) for each copy.
fn frames(
    shots: &[Shot],
    progress: &Progress,
    mut emit: impl FnMut(u32, Option<&[u8]>) -> Result<()>,
) -> Result<()> {
    let mut index = 0;
    for shot in shots {
        for frame in 0..shot.timing.frames() {
            progress.check()?;
            let pixels =
                (frame <= shot.timing.arrival() + PULSE).then(|| shot.render(frame, false));
            emit(index, pixels.as_ref().map(|p| p.data()))?;
            index += 1;
            progress.done.store(index, Relaxed);
        }
    }
    Ok(())
}

#[test]
fn cancellation_during_encoding_stops_before_rendering_the_next_frame() {
    let progress = Progress::default();
    let movie = [super::tests::shot()];
    let result = frames(&movie, &progress, |index, _| {
        assert_eq!(index, 0);
        progress.cancel.store(true, Relaxed);
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(progress.done.load(Relaxed), 1);
}
