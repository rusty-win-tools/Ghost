use super::{FPS, HEIGHT, Pending, Progress, Shot, WIDTH, frames};
use anyhow::{Context, Result, ensure};
use image::{ImageBuffer, Rgba, codecs::jpeg::JpegEncoder};
use std::{
    fs::File,
    io::{BufWriter, Seek, SeekFrom, Write},
};

fn words(out: &mut impl Write, values: &[u32]) -> std::io::Result<()> {
    for value in values {
        out.write_all(&value.to_le_bytes())?;
    }
    Ok(())
}

fn tag(name: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*name)
}

// Classic RIFF AVI, one independently decodable MJPEG stream and a seek index.
fn header(out: &mut impl Write, count: u32) -> std::io::Result<()> {
    let buffer = WIDTH * HEIGHT * 3;
    words(
        out,
        &[
            tag(b"RIFF"),
            0,
            tag(b"AVI "),
            tag(b"LIST"),
            192,
            tag(b"hdrl"),
        ],
    )?;
    words(
        out,
        &[
            tag(b"avih"),
            56,
            1_000_000 / FPS,
            0,
            0,
            0x10,
            count,
            0,
            1,
            buffer,
            WIDTH,
            HEIGHT,
            0,
            0,
            0,
            0,
        ],
    )?;
    words(out, &[tag(b"LIST"), 116, tag(b"strl")])?;
    words(
        out,
        &[
            tag(b"strh"),
            56,
            tag(b"vids"),
            tag(b"MJPG"),
            0,
            0,
            0,
            1,
            FPS,
            0,
            count,
            buffer,
            u32::MAX,
            0,
            0,
            WIDTH | (HEIGHT << 16),
        ],
    )?;
    words(
        out,
        &[
            tag(b"strf"),
            40,
            40,
            WIDTH,
            HEIGHT,
            1 | (24 << 16),
            tag(b"MJPG"),
            buffer,
            0,
            0,
            0,
            0,
        ],
    )
}

pub(super) fn encode(pending: &mut Pending, shots: &[Shot], progress: &Progress) -> Result<()> {
    let file = File::create_new(&pending.path).context("Cannot create a new video staging file")?;
    pending.created = true;
    let mut out = BufWriter::new(file);
    let count = shots.iter().map(|s| s.timing.frames()).sum::<u32>();
    header(&mut out, count)?;
    let list = out.stream_position()?;
    words(&mut out, &[tag(b"LIST"), 0, tag(b"movi")])?;
    let mut size = 4_u32;
    let mut index = Vec::with_capacity(count as usize);
    let mut jpeg = Vec::new();
    frames(shots, progress, |_, pixels| {
        if let Some(rgba) = pixels {
            jpeg.clear();
            let image = ImageBuffer::<Rgba<u8>, _>::from_raw(WIDTH, HEIGHT, rgba).unwrap();
            JpegEncoder::new_with_quality(&mut jpeg, 90).encode_image(&image)?;
        }
        let n = jpeg.len() as u32;
        let padded = n + (n & 1);
        ensure!(
            list + 24 + u64::from(size + padded) + u64::from(count) * 16 < 2 << 30,
            "AVI would exceed 2 GiB. Shorten pauses or choose MP4."
        );
        index.push([tag(b"00dc"), 0x10, size, n]);
        words(&mut out, &[tag(b"00dc"), n])?;
        out.write_all(&jpeg)?;
        if padded != n {
            out.write_all(&[0])?;
        }
        size += 8 + padded;
        Ok(())
    })?;
    words(&mut out, &[tag(b"idx1"), count * 16])?;
    for entry in index {
        words(&mut out, &entry)?;
    }
    let end = out.stream_position()?;
    out.seek(SeekFrom::Start(list + 4))?;
    words(&mut out, &[size])?;
    out.seek(SeekFrom::Start(4))?;
    words(&mut out, &[end as u32 - 8])?;
    out.flush()?;
    out.get_ref().sync_all()?;
    Ok(())
}
