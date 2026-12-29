use crate::guide::{Control, Relative, SCALE};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub fn distance_squared(self, other: Self) -> u64 {
        u64::from(self.x.abs_diff(other.x))
            .pow(2)
            .saturating_add(u64::from(self.y.abs_diff(other.y)).pow(2))
    }
}

/// Physical screen pixels, including negative monitor origins. Right/bottom are exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Rect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Option<Self> {
        let ok = |size| (1..=SCALE as i32).contains(&size);
        (ok(right.checked_sub(left)?) && ok(bottom.checked_sub(top)?)).then_some(Self {
            left,
            top,
            right,
            bottom,
        })
    }

    pub fn intersect(self, other: Self) -> Option<Self> {
        Self::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        )
    }

    pub fn contains(self, p: Point) -> bool {
        (self.left..self.right).contains(&p.x) && (self.top..self.bottom).contains(&p.y)
    }

    pub fn center(self) -> Point {
        Point {
            x: self.left + (self.right - self.left) / 2,
            y: self.top + (self.bottom - self.top) / 2,
        }
    }

    pub fn relative(self, p: Point) -> Option<Relative> {
        // Sample the pixel center so inverse projection does not drift by one pixel.
        let fraction = |offset: i32, size: i32| {
            ((2 * i64::from(offset) + 1) * i64::from(SCALE) / (2 * i64::from(size))) as u32
        };
        self.contains(p).then(|| Relative {
            x: fraction(p.x - self.left, self.right - self.left),
            y: fraction(p.y - self.top, self.bottom - self.top),
        })
    }

    pub fn project(self, at: Relative) -> Point {
        let offset = |v: u32, size: i32| {
            (i64::from(v) * i64::from(size) / i64::from(SCALE)).min(i64::from(size) - 1) as i32
        };
        Point {
            x: self.left + offset(at.x, self.right - self.left),
            y: self.top + offset(at.y, self.bottom - self.top),
        }
    }

    pub fn relative_bounds(self, area: Self) -> Option<(Relative, Relative)> {
        let r = self.intersect(area)?;
        Some((
            self.relative(Point {
                x: r.left,
                y: r.top,
            })?,
            self.relative(Point {
                x: r.right - 1,
                y: r.bottom - 1,
            })?,
        ))
    }

    pub fn expected_center(self, control: &Control) -> Point {
        self.project(Relative {
            x: control.min.x.midpoint(control.max.x),
            y: control.min.y.midpoint(control.max.y),
        })
    }
}

pub fn pixels(dips: i32, dpi: u32) -> i32 {
    (dips * dpi.clamp(96, 480) as i32 + 48) / 96
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub root: isize,
    pub client: Rect,
    pub point: Point,
    pub area: Option<Rect>,
    pub dpi: u32,
}

impl Target {
    fn includes(self, event: Mouse) -> bool {
        event.root == self.root
            && self.client.contains(event.point)
            && match self.area {
                Some(area) => area.contains(event.point),
                None => {
                    self.point.distance_squared(event.point) <= (pixels(12, self.dpi) as u64).pow(2)
                }
            }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Mouse {
    pub down: bool,
    pub root: isize,
    pub point: Point,
    pub time: u32,
    pub visible: u64,
}

impl Mouse {
    pub fn released_by(self, up: Self, dpi: u32) -> bool {
        self.down
            && !up.down
            && self.root == up.root
            && up.time.wrapping_sub(self.time) <= 2_000
            && self.point.distance_squared(up.point) <= (pixels(5, dpi) as u64).pow(2)
    }
}

#[derive(Default)]
pub struct Playback {
    pub index: usize,
    pub skipped: usize,
    pub point_only: bool,
    pub target: Option<Target>,
    generation: u64,
    pressed: Option<Mouse>,
}

impl Playback {
    pub fn track(&mut self, target: Option<Target>) {
        if self.target != target {
            self.pressed = None;
            self.generation += 1;
            self.target = target;
        }
    }

    // A queued click predating the displayed marker cannot satisfy the next step.
    pub fn visible_id(&self) -> u64 {
        if self.target.is_some() {
            self.generation
        } else {
            0
        }
    }

    pub fn use_point(&mut self) {
        self.track(None);
        self.point_only = true;
    }

    pub fn skip(&mut self) {
        self.skipped += 1;
        self.advance();
    }

    fn advance(&mut self) {
        self.track(None);
        self.index += 1;
        self.point_only = false;
    }

    pub fn mouse(&mut self, event: Mouse) -> bool {
        let Some(target) = self.target else {
            return false;
        };
        let hit = event.visible == self.visible_id() && target.includes(event);
        if event.down {
            self.pressed = hit.then_some(event);
        } else if self
            .pressed
            .take()
            .is_some_and(|down| hit && down.released_by(event, target.dpi))
        {
            self.advance();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_pixels_round_trip_across_negative_monitors_and_edges() {
        let client = Rect::new(-3840, -90, -1919, 990).unwrap();
        for x in -3840..-1919 {
            let p = Point { x, y: 989 };
            assert_eq!(client.project(client.relative(p).unwrap()), p);
        }
        assert_eq!(client.relative(Point { x: -1919, y: 10 }), None);
        assert_eq!(
            client.project(Relative { x: SCALE, y: 0 }),
            Point { x: -1920, y: -90 }
        );
        assert!(Rect::new(2, 0, 2, 10).is_none());
        assert!(Rect::new(i32::MIN, 0, i32::MAX, 1).is_none());
    }

    #[test]
    fn projection_follows_new_client_origin_and_size_without_double_scaling() {
        let small = Rect::new(40, 80, 840, 480).unwrap();
        let at = small.relative(Point { x: 240, y: 380 }).unwrap();
        let moved = Rect::new(-1200, 10, 0, 610).unwrap();
        assert_eq!(moved.project(at), Point { x: -900, y: 460 });
        assert_eq!(pixels(12, 144), 18);
        let clipped = small
            .relative_bounds(Rect::new(-10, 0, 60, 180).unwrap())
            .unwrap();
        assert_eq!(small.project(clipped.0), Point { x: 40, y: 80 });
        assert_eq!(small.project(clipped.1), Point { x: 59, y: 179 });
    }

    fn target() -> Target {
        Target {
            root: 9,
            client: Rect::new(0, 0, 500, 500).unwrap(),
            point: Point { x: 160, y: 90 },
            area: Some(Rect::new(120, 80, 200, 100).unwrap()),
            dpi: 144,
        }
    }

    #[test]
    fn only_completed_clicks_inside_the_current_visible_target_advance() {
        let mut p = Playback::default();
        let mut down = Mouse {
            root: 9,
            down: true,
            time: 12,
            point: Point { x: 121, y: 99 },
            visible: 1,
        };
        let up = |event: Mouse| Mouse {
            down: false,
            time: 120,
            ..event
        };
        assert!(!p.mouse(down));
        p.track(Some(target()));
        for miss in [
            Mouse { root: 42, ..down },
            Mouse { visible: 0, ..down },
            Mouse {
                point: Point { x: 121, y: 100 },
                ..down
            },
        ] {
            assert!(!p.mouse(miss));
            assert!(!p.mouse(up(miss)));
        }
        assert!(!p.mouse(down));
        assert!(!p.mouse(Mouse {
            point: target().point,
            ..up(down)
        }));
        assert!(!p.mouse(down));
        assert!(p.mouse(up(down)));
        assert_eq!(p.index, 1);
        p.track(Some(target()));
        assert!(!p.mouse(down));
        assert!(!p.mouse(up(down)));
        down.visible = p.visible_id();
        assert!(!p.mouse(down));
        p.track(None);
        assert!(!p.mouse(up(down)));
        p.skip();
        assert_eq!((p.index, p.skipped), (2, 1));
    }

    #[test]
    fn point_override_is_for_one_step_and_scales_click_tolerance() {
        let mut p = Playback::default();
        p.use_point();
        p.track(Some(Target {
            area: None,
            ..target()
        }));
        for offset in [19, 18] {
            let down = Mouse {
                root: 9,
                down: true,
                time: u32::MAX - 20,
                point: Point {
                    x: 160 + offset,
                    y: 90,
                },
                visible: p.visible_id(),
            };
            p.mouse(down);
            assert_eq!(
                p.mouse(Mouse {
                    down: false,
                    time: 12,
                    ..down
                }),
                offset == 18
            );
        }
        assert_eq!(p.index, 1);
        assert!(!p.point_only);
    }
}
