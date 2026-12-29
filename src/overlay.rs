use crate::{
    desktop::monitor_dpi,
    target::{Point, pixels},
};
use anyhow::{Result, ensure};
use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Foundation::{HWND, POINT, RECT, SIZE},
        Graphics::Gdi::*,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub headline: String,
    pub detail: String,
    pub recording: bool,
}

pub struct Overlay {
    marker: Layer,
    badge: Layer,
    previous: Option<(Notice, u32, i32)>,
}

impl Overlay {
    pub fn new() -> Result<Self> {
        Ok(Self {
            marker: Layer::new()?,
            badge: Layer::new()?,
            previous: None,
        })
    }

    pub fn present(&mut self, notice: &Notice, point: Option<Point>) -> Result<()> {
        let monitor = unsafe {
            match point {
                Some(p) => MonitorFromPoint(POINT { x: p.x, y: p.y }, MONITOR_DEFAULTTONEAREST),
                None => MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY),
            }
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        ensure!(
            unsafe { GetMonitorInfoW(monitor, &mut info) } != 0,
            "Cannot locate the display."
        );
        let work = info.rcWork;
        let dpi = monitor_dpi(monitor);
        let px = |v| pixels(v, dpi);
        let margin = px(16);
        let width = px(412).min(work.right - work.left - 2 * margin);
        let lines = notice
            .headline
            .encode_utf16()
            .count()
            .div_ceil(38)
            .clamp(1, 4);
        let height = px(66 + 21 * (lines as i32 - 1));
        ensure!(width > 0, "Display work area is too small.");
        let stamp = (notice.clone(), dpi, width);
        if self.previous.as_ref() != Some(&stamp) {
            self.badge.paint(width, height, |dc| {
                draw_badge(dc, width, height, dpi, notice)
            })?;
            self.previous = Some(stamp);
        }
        let near_bottom = point.is_some_and(|p| p.y > work.bottom - height - px(72));
        let y = if near_bottom {
            work.top + margin
        } else {
            work.bottom - margin - height
        };
        self.badge.show(work.right - width - margin, y)?;
        if let Some(p) = point {
            let half = px(48);
            if self.marker.width != 2 * half {
                self.marker
                    .paint(half * 2, half * 2, |dc| draw_marker(dc, dpi))?;
            }
            self.marker.show(p.x - half, p.y - half)?;
        } else {
            self.hide_marker();
        }
        Ok(())
    }

    pub fn hide_marker(&self) {
        unsafe { ShowWindow(self.marker.window, SW_HIDE) };
    }
}

struct Layer {
    window: HWND,
    width: i32,
}

impl Drop for Layer {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.window) };
    }
}

impl Layer {
    fn new() -> Result<Self> {
        // On layered windows WS_EX_TRANSPARENT routes hit testing to the windows below.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST,
                w!("STATIC"),
                null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            )
        };
        ensure!(
            !window.is_null(),
            "Cannot create the click-through overlay."
        );
        Ok(Self { window, width: 0 })
    }

    fn show(&self, x: i32, y: i32) -> Result<()> {
        let shown = unsafe {
            SetWindowPos(
                self.window,
                HWND_TOPMOST,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        };
        ensure!(shown != 0, "Cannot position the overlay.");
        Ok(())
    }

    fn paint(&mut self, width: i32, height: i32, draw: impl FnOnce(HDC)) -> Result<()> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            ensure!(!dc.is_null(), "Cannot create the overlay canvas.");
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
                DeleteDC(dc);
                anyhow::bail!("Cannot allocate the overlay image.");
            }
            let old = SelectObject(dc, bitmap);
            let count = (width * height) as usize;
            bits.cast::<u32>().write_bytes(0, count);
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SelectObject(dc, GetStockObject(DC_PEN));
            draw(dc);
            GdiFlush();
            // The bitmap is only our own artwork; no screen DC is sampled.
            for pixel in std::slice::from_raw_parts_mut(bits.cast::<u32>(), count) {
                if *pixel & 0x00ff_ffff != 0 {
                    *pixel |= 0xff00_0000;
                }
            }
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                SourceConstantAlpha: 224,
                AlphaFormat: AC_SRC_ALPHA as u8,
                BlendFlags: 0,
            };
            let ok = UpdateLayeredWindow(
                self.window,
                null_mut(),
                null(),
                &SIZE {
                    cx: width,
                    cy: height,
                },
                dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            );
            SelectObject(dc, old);
            DeleteObject(bitmap);
            DeleteDC(dc);
            ensure!(ok != 0, "Cannot draw the click-through overlay.");
        }
        self.width = width;
        Ok(())
    }
}

const NAVY: u32 = 0x281a11;
const MINT: u32 = 0xc4e660;
const ROSE: u32 = 0x9582ff;

fn fill(dc: HDC, color: u32) {
    unsafe {
        SetDCBrushColor(dc, color);
        SetDCPenColor(dc, color);
    }
}

fn draw_marker(dc: HDC, dpi: u32) {
    let px = |v| pixels(v, dpi);
    unsafe {
        for (radius, color) in [(18, NAVY), (16, MINT), (12, NAVY), (10, 0)] {
            fill(dc, color);
            Ellipse(
                dc,
                px(48 - radius),
                px(48 - radius),
                px(48 + radius),
                px(48 + radius),
            );
        }
        // A little two-eyed pointer leaves the actual click point open.
        let tail = [
            (52, 52),
            (83, 65),
            (87, 87),
            (80, 82),
            (74, 87),
            (68, 82),
            (63, 87),
            (61, 67),
        ]
        .map(|(x, y)| POINT { x: px(x), y: px(y) });
        fill(dc, MINT);
        SetDCPenColor(dc, NAVY);
        Polygon(dc, tail.as_ptr(), tail.len() as i32);
        fill(dc, NAVY);
        for x in [68, 77] {
            Ellipse(dc, px(x), px(69), px(x + 4), px(75));
        }
    }
}

fn draw_badge(dc: HDC, w: i32, h: i32, dpi: u32, notice: &Notice) {
    let px = |v| pixels(v, dpi);
    let accent = if notice.recording { ROSE } else { MINT };
    unsafe {
        fill(dc, NAVY);
        SetDCPenColor(dc, accent);
        RoundRect(dc, 0, 0, w, h, px(24), px(24));
        fill(dc, accent);
        Ellipse(dc, px(15), px(17), px(25), px(27));
        SetBkMode(dc, TRANSPARENT as i32);
        for (text, top, bottom, size, color, format) in [
            (
                &notice.headline,
                px(11),
                h - px(33),
                16,
                0xffffff,
                DT_WORDBREAK,
            ),
            (
                &notice.detail,
                h - px(32),
                h - px(9),
                13,
                0xdfcbbc,
                DT_SINGLELINE | DT_VCENTER,
            ),
        ] {
            let font = CreateFontW(
                -px(size),
                0,
                0,
                0,
                FW_SEMIBOLD as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                w!("Segoe UI"),
            );
            let old = SelectObject(dc, font);
            let line: Vec<_> = text.encode_utf16().collect();
            let mut bounds = RECT {
                left: px(36),
                top,
                right: w - px(12),
                bottom,
            };
            SetTextColor(dc, color);
            DrawTextW(
                dc,
                line.as_ptr(),
                line.len() as i32,
                &mut bounds,
                format | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
            SelectObject(dc, old);
            DeleteObject(font);
        }
    }
}
