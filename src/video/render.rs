use super::{HEIGHT, PULSE, Picture, Shot, View, WIDTH};
use crate::guide::SCALE;
use ab_glyph::{Font, FontRef, ScaleFont, point};
use std::sync::{Arc, OnceLock};
use tiny_skia::{
    Color, FillRule, FilterQuality, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint, Rect,
    Stroke, Transform,
};

const LEFT: f32 = 40.;
const TOP: f32 = 40.;
const STAGE_W: f32 = 1200.;
const STAGE_H: f32 = 552.;
const MATTE: [u8; 4] = [12, 20, 35, 255];
const MINT: [u8; 4] = [74, 244, 209, 255];
const WHITE: [u8; 4] = [247, 250, 255, 255];

#[derive(Clone, Copy)]
struct Camera {
    x: f32,
    y: f32,
    scale: f32,
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

impl View {
    fn target(&self) -> (f32, f32) {
        let image = &self.picture.pixels;
        let pixel = |at: u32, size: u32| {
            (at as f32 / SCALE as f32 * size as f32).clamp(0.5, size as f32 - 0.5)
        };
        (
            pixel(self.at.x, image.width()),
            pixel(self.at.y, image.height()),
        )
    }

    fn camera(&self, zoom: f32) -> Camera {
        let w = self.picture.pixels.width() as f32;
        let h = self.picture.pixels.height() as f32;
        let scale = (STAGE_W / w).min(STAGE_H / h) * zoom;
        let (x, y) = self.target();
        let origin = |span: f32, extent: f32, target: f32| {
            if extent <= span {
                (span - extent) * 0.5
            } else {
                (span * 0.5 - scale * target).clamp(span - extent, 0.)
            }
        };
        Camera {
            x: LEFT + origin(STAGE_W, w * scale, x),
            y: TOP + origin(STAGE_H, h * scale, y),
            scale,
        }
    }

    fn landing(&self) -> (f32, f32) {
        let cam = self.camera(self.zoom);
        let (x, y) = self.target();
        (cam.x + x * cam.scale, cam.y + y * cam.scale)
    }
}

impl Shot {
    // Reusing the same still makes a continuous camera move, not a cut back to overview.
    fn motion(&self, frame: u32) -> (Camera, (f32, f32), f32) {
        let from = self.previous.as_ref();
        let same = from.is_some_and(|v| Arc::ptr_eq(&v.picture, &self.view.picture));
        let start = if let Some(v) = from.filter(|_| same) {
            v.camera(v.zoom)
        } else {
            self.view.camera(1.)
        };
        let end = self.view.camera(self.view.zoom);
        let t = ease(frame as f32 / self.timing.arrival() as f32);
        let camera = Camera {
            x: mix(start.x, end.x, t),
            y: mix(start.y, end.y, t),
            scale: mix(start.scale, end.scale, t),
        };
        let (x, y) = from.map_or((470., 492.), View::landing);
        let (u, v) = self.view.landing();
        let opacity = if same || from.is_none() {
            1.
        } else {
            ease(frame as f32 / 7.)
        };
        (camera, (mix(x, u, t), mix(y, v, t)), opacity)
    }

    pub(super) fn render(&self, frame: u32, preview: bool) -> Pixmap {
        let divisor = if preview { 2 } else { 1 };
        let mut canvas = Pixmap::new(WIDTH / divisor, HEIGHT / divisor).unwrap();
        let k = 1. / divisor as f32;
        let scale = Transform::from_scale(k, k);
        canvas.fill(Color::from_rgba8(12, 20, 35, 255));
        let (camera, (x, y), opacity) = self.motion(frame);
        let mut draw = |picture: &Picture, cam: Camera, opacity: f32| {
            let s = cam.scale * k;
            let paint = PixmapPaint {
                opacity,
                quality: FilterQuality::Bilinear,
                ..Default::default()
            };
            let transform = Transform::from_row(s, 0., 0., s, cam.x * k, cam.y * k);
            canvas.draw_pixmap(0, 0, picture.pixels.as_ref(), &paint, transform, None);
        };
        if let Some(prev) = &self.previous
            && opacity < 1.
        {
            draw(&prev.picture, prev.camera(prev.zoom), 1. - opacity);
        }
        draw(&self.view.picture, camera, opacity);
        let mut bar = |x, y, w, h, rgba| {
            let r = Rect::from_xywh(x, y, w, h).unwrap();
            canvas.fill_rect(r, &paint(rgba), scale, None);
        };
        // Mask the crop, leaving room for the pointer even at a corner target.
        bar(0., 0., 1280., TOP, MATTE);
        bar(0., TOP + STAGE_H, 1280., 128., MATTE);
        bar(0., TOP, LEFT, STAGE_H, MATTE);
        bar(LEFT + STAGE_W, TOP, LEFT, STAGE_H, MATTE);
        bar(0., 632., 1280., 88., [22, 35, 53, 255]);
        bar(
            0.,
            714.,
            1280. * (self.index + 1) as f32 / self.count as f32,
            6.,
            MINT,
        );
        bar(221., 652., 2., 42., [60, 82, 103, 255]);

        let clicked = frame.checked_sub(self.timing.arrival());
        pointer(&mut canvas, scale, x, y, clicked);
        let label = format!("STEP {:02} / {:02}", self.index + 1, self.count);
        text(&mut canvas, &label, 40., 673., 28., MINT);
        let note = if !self.note.trim().is_empty() {
            &self.note
        } else if clicked.is_some() {
            "Click the highlighted target"
        } else {
            "Follow the cursor"
        };
        caption(&mut canvas, note.trim());
        canvas
    }
}

fn paint([r, g, b, a]: [u8; 4]) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, a);
    paint
}

fn pointer(canvas: &mut Pixmap, scale: Transform, x: f32, y: f32, clicked: Option<u32>) {
    let halo = PathBuilder::from_circle(x, y, 21.).unwrap();
    canvas.fill_path(
        &halo,
        &paint([64, 250, 208, 55]),
        FillRule::Winding,
        scale,
        None,
    );
    let stroke = |width| Stroke {
        width,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    canvas.stroke_path(&halo, &paint([3, 18, 40, 190]), &stroke(7.), scale, None);
    canvas.stroke_path(&halo, &paint(MINT), &stroke(4.), scale, None);
    if let Some(age) = clicked.filter(|&age| age < PULSE) {
        let t = age as f32 / PULSE as f32;
        let wave = PathBuilder::from_circle(x, y, 9. + 28. * t).unwrap();
        let color = [255, 190, 73, ((1. - t) * 255.) as u8];
        canvas.stroke_path(&wave, &paint(color), &stroke(6.), scale, None);
    }
    let mut path = PathBuilder::new();
    path.move_to(x, y);
    for (dx, dy) in [
        (2., 29.),
        (9., 22.),
        (15., 35.),
        (22., 32.),
        (16., 20.),
        (26., 19.),
    ] {
        path.line_to(x + dx, y + dy);
    }
    path.close();
    let arrow = path.finish().unwrap();
    canvas.stroke_path(&arrow, &paint(MATTE), &stroke(5.), scale, None);
    canvas.fill_path(&arrow, &paint(WHITE), FillRule::Winding, scale, None);
}

fn font() -> &'static FontRef<'static> {
    static FONT: OnceLock<FontRef<'static>> = OnceLock::new();
    FONT.get_or_init(|| FontRef::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT).unwrap())
}

fn caption(canvas: &mut Pixmap, note: &str) {
    let f = font().as_scaled(32.);
    let advance = |c| f.h_advance(f.glyph_id(c));
    let width = note.chars().map(advance).sum::<f32>();
    let fit = |w: f32| 32. * 980. / w;
    if fit(width) >= 25. {
        text(canvas, note, 252., 673., fit(width).min(32.), WHITE);
        return;
    }
    // Prefer a word break near the visual midpoint; still fit long unbroken labels.
    let mut len = 0.;
    let mut best = f32::MAX;
    let mut split = 0;
    let mut size = 25.;
    for (i, c) in note.char_indices() {
        let penalty = if c.is_whitespace() { 0. } else { width * 0.12 };
        let score = (len - width * 0.5).abs() + penalty;
        if score < best {
            best = score;
            split = i;
            size = fit(len.max(width - len)).clamp(14., 25.);
        }
        len += advance(c);
    }
    let (first, rest) = note.split_at(split);
    text(canvas, first, 252., 657., size, WHITE);
    text(canvas, rest.trim_start(), 252., 688., size, WHITE);
}

fn text(canvas: &mut Pixmap, value: &str, x: f32, y: f32, size: f32, color: [u8; 4]) {
    let width = canvas.width();
    let k = width as f32 / WIDTH as f32;
    let font = font();
    let font = font.as_scaled(size * k);
    let mut pos = point(x * k, y * k + (font.ascent() + font.descent()) * 0.5);
    for c in value.chars() {
        let mut glyph = font.scaled_glyph(c);
        if pos.x + font.h_advance(glyph.id) > width as f32 - 36. * k {
            break;
        }
        glyph.position = pos;
        pos.x += font.h_advance(glyph.id);
        if let Some(outline) = font.outline_glyph(glyph) {
            let bounds = outline.px_bounds();
            outline.draw(|x, y, alpha| {
                let x = x + bounds.min.x as u32;
                let y = y + bounds.min.y as u32;
                if x < width && y < canvas.height() {
                    let start = ((y * width + x) * 4) as usize;
                    let pixel = &mut canvas.data_mut()[start..start + 3];
                    for (p, v) in pixel.iter_mut().zip(color) {
                        *p = mix(*p as f32, v as f32, alpha) as u8;
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{guide::Relative, video::tests::shot};

    #[test]
    fn panning_between_edge_targets_keeps_the_camera_and_pointer_continuous() {
        for (w, h) in [(1, 1), (320, 640), (1280, 400)] {
            let mut shot = shot();
            shot.timing.move_ds = 12;
            shot.view.picture = Arc::new(Picture {
                name: "Fixture".into(),
                pixels: Pixmap::new(w, h).unwrap(),
            });
            shot.view.zoom = 3.;
            shot.view.at = Relative { x: SCALE, y: 0 };
            let before = View {
                picture: shot.view.picture.clone(),
                at: Relative { x: 0, y: SCALE },
                zoom: 2.,
            };
            let previous = before.landing();
            let scale = before.camera(before.zoom).scale;
            shot.previous = Some(before);
            let (camera, cursor, opacity) = shot.motion(0);
            assert_eq!(scale, camera.scale);
            assert_eq!(previous, cursor);
            assert_eq!(opacity, 1.);
            for n in 0..shot.timing.frames() {
                let (_, (x, y), _) = shot.motion(n);
                assert!((LEFT..=LEFT + STAGE_W).contains(&x));
                assert!((TOP..=TOP + STAGE_H).contains(&y));
            }
        }
    }
}
