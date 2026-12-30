use super::{FPS, HEIGHT, Pending, Progress, Shot, WIDTH, frames, wide};
use anyhow::{Context, Result, ensure};
use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
use std::{ffi::c_void, ptr};
use windows::{
    Win32::{
        Media::MediaFoundation::*,
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
    },
    core::{GUID, HRESULT, Interface, PCWSTR, w},
};

// Resolve just the factories at runtime. A Windows N installation without
// Media Foundation can still start Ghost, edit, preview and export AVI.
type Out = *mut *mut c_void;
type Factory = unsafe extern "system" fn(Out) -> HRESULT;
type FileFactory = unsafe extern "system" fn(
    MF_FILE_ACCESSMODE,
    MF_FILE_OPENMODE,
    MF_FILE_FLAGS,
    PCWSTR,
    Out,
) -> HRESULT;
type WriterFactory = unsafe extern "system" fn(PCWSTR, *mut c_void, *mut c_void, Out) -> HRESULT;
type BufferFactory = unsafe extern "system" fn(u32, Out) -> HRESULT;
type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type Shutdown = unsafe extern "system" fn() -> HRESULT;

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct Platform(Shutdown);
impl Drop for Platform {
    fn drop(&mut self) {
        let _ = unsafe { (self.0)() };
    }
}

// The COM factory must return an owned reference to exactly T.
unsafe fn create<T: Interface>(factory: impl FnOnce(Out) -> HRESULT) -> Result<T> {
    let mut raw = ptr::null_mut();
    factory(&mut raw).ok()?;
    ensure!(!raw.is_null(), "Media Foundation returned no object.");
    Ok(unsafe { T::from_raw(raw) })
}

fn pair(a: u32, b: u32) -> u64 {
    (u64::from(a) << 32) | u64::from(b)
}

unsafe fn video_type(factory: Factory, subtype: &GUID) -> Result<IMFMediaType> {
    unsafe {
        let media: IMFMediaType = create(|out| factory(out))?;
        media.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        media.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        media.SetUINT64(&MF_MT_FRAME_SIZE, pair(WIDTH, HEIGHT))?;
        media.SetUINT64(&MF_MT_FRAME_RATE, pair(FPS, 1))?;
        media.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        media.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        media.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        media.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        Ok(media)
    }
}

pub(super) fn encode(pending: &mut Pending, shots: &[Shot], progress: &Progress) -> Result<()> {
    let path = wide(&pending.path);
    let mut yuv = vec![0; (WIDTH * HEIGHT * 3 / 2) as usize];
    let size = yuv.len() as u32;
    let time = |n: u32| i64::from(n) * 10_000_000 / i64::from(FPS);
    // All interfaces are created and released on this worker. The system DLLs
    // outlive the objects, MFShutdown and every resolved function pointer.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _com = Apartment;
        let mf = Library::load_with_flags("mfplat.dll", LOAD_LIBRARY_SEARCH_SYSTEM32)?;
        let rw = Library::load_with_flags("mfreadwrite.dll", LOAD_LIBRARY_SEARCH_SYSTEM32)?;
        let startup = *mf.get::<Startup>(b"MFStartup")?;
        let shutdown = *mf.get::<Shutdown>(b"MFShutdown")?;
        let new_type = *mf.get::<Factory>(b"MFCreateMediaType")?;
        let new_sample = *mf.get::<Factory>(b"MFCreateSample")?;
        let new_buffer = *mf.get::<BufferFactory>(b"MFCreateMemoryBuffer")?;
        let new_stream = *mf.get::<FileFactory>(b"MFCreateFile")?;
        let new_writer = *rw.get::<WriterFactory>(b"MFCreateSinkWriterFromURL")?;
        startup(MF_VERSION, MFSTARTUP_NOSOCKET).ok()?;
        let _platform = Platform(shutdown);

        let stream: IMFByteStream = create(|out| {
            new_stream(
                MF_ACCESSMODE_WRITE,
                MF_OPENMODE_FAIL_IF_EXIST,
                MF_FILEFLAGS_NONE,
                PCWSTR(path.as_ptr()),
                out,
            )
        })
        .context("Cannot create a new video staging file")?;
        pending.created = true;
        // The supplied byte stream is the destination. Only the fixed URL's
        // extension is used to select the MPEG-4 container.
        let writer: IMFSinkWriter =
            create(|out| new_writer(w!("demo.mp4"), stream.as_raw(), ptr::null_mut(), out))?;
        let output = video_type(new_type, &MFVideoFormat_H264)?;
        output.SetUINT32(&MF_MT_AVG_BITRATE, 6_000_000)?;
        let video = writer.AddStream(&output)?;
        let input = video_type(new_type, &MFVideoFormat_NV12)?;
        input.SetUINT32(&MF_MT_DEFAULT_STRIDE, WIDTH)?;
        writer
            .SetInputMediaType(video, &input, None)
            .context("Windows H.264 encoder unavailable")?;
        writer.BeginWriting()?;
        let result = frames(shots, progress, |index, rgba| {
            if let Some(pixels) = rgba {
                nv12(pixels, &mut yuv);
            }
            let buffer: IMFMediaBuffer = create(|out| new_buffer(size, out))?;
            let mut bytes = ptr::null_mut();
            buffer.Lock(&mut bytes, None, None)?;
            ptr::copy_nonoverlapping(yuv.as_ptr(), bytes, yuv.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(size)?;
            let sample: IMFSample = create(|out| new_sample(out))?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(time(index))?;
            sample.SetSampleDuration(time(index + 1) - time(index))?;
            writer.WriteSample(video, &sample)?;
            Ok(())
        })
        .and_then(|_| {
            writer
                .Finalize()
                .context("Cannot finish MP4. Check free disk space")
        });
        drop(writer);
        let _ = stream.Close();
        result?;
    }
    Ok(())
}

// Top-down, limited-range BT.709; average each 2x2 block for interleaved UV.
fn nv12(rgba: &[u8], out: &mut [u8]) {
    let width = WIDTH as usize;
    let (y, uv) = out.split_at_mut((WIDTH * HEIGHT) as usize);
    for (luma, p) in y.iter_mut().zip(rgba.as_chunks::<4>().0) {
        *luma = ((47 * i32::from(p[0]) + 157 * i32::from(p[1]) + 16 * i32::from(p[2]) + 128) >> 8)
            as u8
            + 16;
    }
    for (rows, chroma) in rgba.chunks_exact(width * 8).zip(uv.chunks_exact_mut(width)) {
        let (upper, lower) = rows.split_at(width * 4);
        for (i, pair) in chroma.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let sum = |channel: usize| {
                let x = i * 8 + channel;
                i32::from(upper[x])
                    + i32::from(lower[x])
                    + i32::from(upper[x + 4])
                    + i32::from(lower[x + 4])
            };
            let (r, g, b) = (sum(0), sum(1), sum(2));
            pair[0] = (128 + ((-26 * r - 86 * g + 112 * b + 512) >> 10)) as u8;
            pair[1] = (128 + ((112 * r - 102 * g - 10 * b + 512) >> 10)) as u8;
        }
    }
}
