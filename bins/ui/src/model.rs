//! The part that the test page moves, and a small renderer for it: triangles
//! with a depth buffer, four samples for each pixel. It does not need the
//! graphics card, so that pictures of the window and tests show it too.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use eframe::egui::{Color32, ColorImage};
use tidy_ui::Theme;

type Vec3 = [f32; 3];

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|i| a[i] - b[i])
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn unit(a: Vec3) -> Vec3 {
    let length = dot(a, a).sqrt().max(1e-9);
    a.map(|v| v / length)
}

/// A rotation, as a quaternion: w, x, y, z. x points to the right, y up and z
/// to the user.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turn([f32; 4]);

impl Turn {
    /// About an axis with the length of the angle, by the right hand.
    pub fn about(axis: Vec3) -> Self {
        let angle = dot(axis, axis).sqrt();
        let (sin, cos) = (angle / 2.0).sin_cos();
        let [x, y, z] = unit(axis).map(|v| v * sin);
        Self([cos, x, y, z])
    }

    /// First this, then the other.
    pub fn then(self, Self([aw, ax, ay, az]): Self) -> Self {
        let [bw, bx, by, bz] = self.0;
        let q = [
            aw * bw - ax * bx - ay * by - az * bz,
            aw * bx + ax * bw + ay * bz - az * by,
            aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw,
        ];
        // Stays a rotation after many of them.
        let length = q.iter().map(|v| v * v).sum::<f32>().sqrt();
        Self(q.map(|v| v / length))
    }

    /// Between this one at 0 and the other at 1, the short way.
    pub fn towards(self, to: Self, part: f32) -> Self {
        let cos: f32 = (0..4).map(|i| self.0[i] * to.0[i]).sum();
        let sign = if cos < 0.0 { -1.0 } else { 1.0 };
        let angle = (cos * sign).min(1.0).acos();
        let (a, b) = match angle < 1e-3 {
            true => (1.0 - part, part),
            false => (
                ((1.0 - part) * angle).sin() / angle.sin(),
                (part * angle).sin() / angle.sin(),
            ),
        };
        let q: [f32; 4] = std::array::from_fn(|i| self.0[i] * a + to.0[i] * b * sign);
        let length = q.iter().map(|v| v * v).sum::<f32>().sqrt();
        Self(q.map(|v| v / length))
    }

    /// The point `v` after it.
    pub fn apply(self, v: Vec3) -> Vec3 {
        let [w, x, y, z] = self.0;
        let cross = |a: Vec3, b: Vec3| -> Vec3 {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let q = [x, y, z];
        let t = cross(q, v).map(|v| v * 2.0);
        let u = cross(q, t);
        std::array::from_fn(|i| v[i] + w * t[i] + u[i])
    }
}

/// Where the part is and how it is turned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// Its rotation.
    pub turn: Turn,
    /// Its place. The part is about two units wide.
    pub place: Vec3,
}

/// From this far away it is seen.
const EYE: f32 = 7.0;
/// How far it may go to each side, away and closer: it stays in sight.
const ROOM: (f32, f32, f32) = (1.5, -14.0, 3.6);

impl Pose {
    /// Seen a little from above and from the side.
    pub fn start() -> Self {
        Self {
            turn: Turn::about([0.0, -0.6, 0.0]).then(Turn::about([0.5, 0.0, 0.0])),
            place: [0.0; 3],
        }
    }

    /// Moved and turned about its middle, kept in sight.
    pub fn moved(self, shift: Vec3, turn: Vec3) -> Self {
        let p: Vec3 = std::array::from_fn(|i| self.place[i] + shift[i]);
        let (side, far, near) = ROOM;
        // Farther away there is more room.
        let side = side * (EYE - p[2].clamp(far, near)) / EYE;
        Self {
            turn: self.turn.then(Turn::about(turn)),
            place: [
                p[0].clamp(-side, side),
                p[1].clamp(-side, side),
                p[2].clamp(far, near),
            ],
        }
    }

    /// Between this one at 0 and the other at 1.
    pub fn towards(self, to: Self, part: f32) -> Self {
        Self {
            turn: self.turn.towards(to.turn, part),
            place: std::array::from_fn(|i| self.place[i] + (to.place[i] - self.place[i]) * part),
        }
    }
}

struct Triangle {
    points: [Vec3; 3],
    normals: [Vec3; 3],
    /// In the colour that stands out.
    marked: bool,
}

/// A flange with a hub, six holes, and a pipe at one side.
pub struct Model(Vec<Triangle>);

const ROUND: usize = 72;

impl Default for Model {
    fn default() -> Self {
        let mut m = Self(Vec::new());
        let upright = |r: f32, a: f32, y: f32| [r * a.cos(), y, r * a.sin()];
        // Radii and heights, from the bore around the outside to the bore.
        let (low, top) = (-0.55, 0.62);
        let plate = low + 0.24;
        let (bore, hub, edge) = (0.3, 0.52, 1.1);
        let small = 0.035;
        m.around(
            &[(edge, low + small), (edge, plate - small)],
            false,
            upright,
        );
        m.around(
            &[(edge, plate - small), (edge - small, plate)],
            false,
            upright,
        );
        m.around(&[(edge - small, low), (edge, low + small)], false, upright);
        m.around(&[(hub, plate), (hub, top - small)], false, upright);
        m.around(&[(hub, top - small), (hub - small, top)], false, upright);
        m.around(&[(hub - small, top), (bore + small, top)], false, upright);
        m.around(&[(bore + small, top), (bore, top - small)], false, upright);
        m.around(&[(bore, top - small), (bore, low)], false, upright);
        let (holes, hole, circle) = (6, 0.1, 0.81);
        for y in [low, plate] {
            m.ring(bore, edge - small, y, holes, hole, circle);
        }
        for i in 0..holes {
            let a = TAU * i as f32 / holes as f32;
            let (x, z) = (circle * a.cos(), circle * a.sin());
            let wall = |r: f32, a: f32, y: f32| [x + r * a.cos(), y, z + r * a.sin()];
            m.around(&[(hole, low), (hole, plate)], false, wall);
        }
        // The pipe, which tells the sides apart.
        let side = |r: f32, a: f32, x: f32| [x, 0.19 + r * a.cos(), r * a.sin()];
        let (pipe, inner, end) = (0.26, 0.17, 1.0);
        m.around(&[(pipe, 0.4), (pipe, end - small)], true, side);
        m.around(&[(pipe, end - small), (pipe - small, end)], true, side);
        m.around(&[(pipe - small, end), (inner, end)], true, side);
        m.around(&[(inner, end), (inner, 0.54)], true, side);
        m.around(&[(inner, 0.54), (0.0, 0.54)], true, side);
        m
    }
}

impl Model {
    /// A strip around an axis, along a line of radii and heights.
    fn around(&mut self, line: &[(f32, f32); 2], marked: bool, at: impl Fn(f32, f32, f32) -> Vec3) {
        let [(r0, h0), (r1, h1)] = *line;
        let slope = (r1 - r0).hypot(h1 - h0);
        let (out, up) = ((h1 - h0) / slope, (r0 - r1) / slope);
        let normal = |a: f32| unit(sub(at(out, a, up), at(0.0, a, 0.0)));
        for i in 0..ROUND {
            let [a, b] = [i, i + 1].map(|i| TAU * i as f32 / ROUND as f32);
            let (p, q, r, s) = (at(r0, a, h0), at(r0, b, h0), at(r1, b, h1), at(r1, a, h1));
            let (na, nb) = (normal(a), normal(b));
            self.add([p, q, r], [na, nb, nb], marked);
            self.add([p, r, s], [na, nb, na], marked);
        }
    }

    fn add(&mut self, points: [Vec3; 3], normals: [Vec3; 3], marked: bool) {
        self.0.push(Triangle {
            points,
            normals,
            marked,
        });
    }

    /// A flat ring with a circle of holes in it.
    fn ring(&mut self, inner: f32, outer: f32, y: f32, holes: usize, hole: f32, circle: f32) {
        let half = PI / holes as f32;
        let steps = ROUND / holes / 2;
        let point = |r: f32, a: f32| [r * a.cos(), r * a.sin()];
        // The part around the hole at the angle 0: its outline, and the hole.
        let arc = |r: f32, back: bool| {
            (0..=2 * steps).map(move |i| {
                let a = half * (i as f32 / steps as f32 - 1.0);
                point(r, if back { -a } else { a })
            })
        };
        let from = |p: &[f32; 2]| p[1].atan2(p[0] - circle);
        let sort = |mut points: Vec<[f32; 2]>| {
            points.sort_by(|a, b| from(a).total_cmp(&from(b)));
            points
        };
        let outline = sort(arc(outer, false).chain(arc(inner, true)).collect());
        let round = sort(
            (0..ROUND)
                .map(|i| point(hole, TAU * i as f32 / ROUND as f32 - PI + 0.01))
                .map(|[x, z]| [x + circle, z])
                .collect(),
        );
        // Both go around the hole's middle: the next point is the one that
        // comes first.
        let (n, m) = (outline.len(), round.len());
        let angle = |points: &[[f32; 2]], i: usize| {
            from(&points[i % points.len()]) + if i >= points.len() { TAU } else { 0.0 }
        };
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            let (a, b) = (outline[i % n], round[j % m]);
            let next = if j >= m || i < n && angle(&outline, i + 1) <= angle(&round, j + 1) {
                i += 1;
                outline[i % n]
            } else {
                j += 1;
                round[j % m]
            };
            for k in 0..holes {
                let (sin, cos) = (2.0 * half * k as f32).sin_cos();
                let place = |[x, z]: [f32; 2]| [x * cos - z * sin, y, x * sin + z * cos];
                self.add([a, b, next].map(place), [[0.0, 1.0, 0.0]; 3], false);
            }
        }
    }

    /// Draws it into a picture of this size in pixels.
    pub fn draw(&self, pose: Pose, [width, height]: [usize; 2], theme: &Theme) -> ColorImage {
        const FINE: usize = 2;
        let (w, h) = (width * FINE, height * FINE);
        // How near, and the colour, of each sample.
        let mut near = vec![0.0f32; w * h];
        let mut ink = vec![[0.0f32; 3]; w * h];
        let scale = w.min(h) as f32 * 0.36 * EYE;
        let light = unit([-0.45, 0.75, 0.65]);
        let half = unit([light[0], light[1], light[2] + 1.0]);
        let body = if theme.dark { theme.dim } else { theme.control };
        let colours = [body, theme.accent].map(colour);
        for t in &self.0 {
            let corners: [[f32; 3]; 3] = t.points.map(|p| {
                let p = pose.turn.apply(p);
                let z = 1.0 / (EYE - p[2] - pose.place[2]).max(0.1);
                [
                    w as f32 / 2.0 + (p[0] + pose.place[0]) * z * scale,
                    h as f32 / 2.0 - (p[1] + pose.place[1]) * z * scale,
                    z,
                ]
            });
            let lit = t.normals.map(|n| {
                let n = pose.turn.apply(n);
                // The side that is seen.
                let n = if n[2] < 0.0 { n.map(|v| -v) } else { n };
                let shine = dot(n, half).max(0.0).powi(24) * 0.35;
                [0.32 + 0.78 * dot(n, light).max(0.0), shine]
            });
            let base = colours[usize::from(t.marked)];
            let [a, b, c] = corners;
            let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            if area.abs() < 1e-6 {
                continue;
            }
            let range = |i: usize, end: usize| {
                let low = a[i].min(b[i]).min(c[i]).floor().clamp(0.0, end as f32);
                let high = a[i].max(b[i]).max(c[i]).ceil().clamp(0.0, end as f32);
                low as usize..high as usize
            };
            for y in range(1, h) {
                for x in range(0, w) {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let side = |p: [f32; 3], q: [f32; 3]| {
                        ((q[0] - p[0]) * (py - p[1]) - (q[1] - p[1]) * (px - p[0])) / area
                    };
                    let part = [side(b, c), side(c, a), side(a, b)];
                    if part.iter().any(|&v| v < 0.0) {
                        continue;
                    }
                    let mix = |v: [f32; 3]| (0..3).map(|i| part[i] * v[i]).sum::<f32>();
                    let z = mix([a[2], b[2], c[2]]);
                    let at = y * w + x;
                    if z > near[at] {
                        near[at] = z;
                        let bright = mix(lit.map(|l| l[0]));
                        let shine = mix(lit.map(|l| l[1]));
                        ink[at] = base.map(|v| (v * bright + shine).min(1.0));
                    }
                }
            }
        }
        let mut pixels = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for x in 0..width {
                let mut sum = [0.0f32; 4];
                for i in 0..FINE * FINE {
                    let at = (y * FINE + i / FINE) * w + x * FINE + i % FINE;
                    if near[at] > 0.0 {
                        (0..3).for_each(|c| sum[c] += ink[at][c]);
                        sum[3] += 1.0;
                    }
                }
                let samples = (FINE * FINE) as f32;
                pixels.extend(sum.map(|v| (v / samples * 255.0).round() as u8));
            }
        }
        ColorImage::from_rgba_premultiplied([width, height], &pixels)
    }
}

fn colour(c: Color32) -> Vec3 {
    let [r, g, b, _] = c.to_array();
    [r, g, b].map(|v| f32::from(v) / 255.0)
}

/// How the part is turned for one of the view keys.
pub fn view(key: rustmouse_hid::VirtualKey) -> Option<Turn> {
    use rustmouse_hid::VirtualKey::*;
    let turn = match key {
        Front => [0.0; 3],
        Back => [0.0, PI, 0.0],
        Top => [FRAC_PI_2, 0.0, 0.0],
        Bottom => [-FRAC_PI_2, 0.0, 0.0],
        Right => [0.0, -FRAC_PI_2, 0.0],
        Left => [0.0, FRAC_PI_2, 0.0],
        Iso1 => return Some(Pose::start().turn),
        Iso2 => return Some(Turn::about([0.0, PI, 0.0]).then(Pose::start().turn)),
        _ => return None,
    };
    Some(Turn::about(turn))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3)
    }

    #[test]
    fn turns() {
        let quarter = Turn::about([0.0, 0.0, FRAC_PI_2]);
        assert!(close(quarter.apply([1.0, 0.0, 0.0]), [0.0, 1.0, 0.0]));
        let tilt = Turn::about([FRAC_PI_2, 0.0, 0.0]);
        // First about z, then about x.
        assert!(close(
            quarter.then(tilt).apply([1.0, 0.0, 0.0]),
            [0.0, 0.0, 1.0]
        ));
        let half = Turn::about([0.0; 3]).towards(quarter, 0.5);
        let r = std::f32::consts::FRAC_1_SQRT_2;
        assert!(close(half.apply([1.0, 0.0, 0.0]), [r, r, 0.0]));
        // From above, what was on top points to the user; from the right, what
        // was at the right.
        use rustmouse_hid::VirtualKey::{K1, Right, Top};
        assert!(close(
            view(Top).unwrap().apply([0.0, 1.0, 0.0]),
            [0.0, 0.0, 1.0]
        ));
        assert!(close(
            view(Right).unwrap().apply([1.0, 0.0, 0.0]),
            [0.0, 0.0, 1.0]
        ));
        assert_eq!(view(K1), None);
    }

    #[test]
    fn stays_in_sight() {
        let ctx = eframe::egui::Context::default();
        tidy_ui::theme::install(&ctx);
        let theme = Theme::of(&ctx);
        let model = Model::default();
        let seen = |pose| {
            let image = model.draw(pose, [120, 90], &theme);
            image.pixels().iter().filter(|p| p.a() > 0).count()
        };
        let start = seen(Pose::start());
        assert!(start > 1000, "{start} pixels");
        for way in 0..3 {
            for sign in [-1.0, 1.0] {
                let mut shift = [0.0; 3];
                shift[way] = 100.0 * sign;
                let pose = Pose::start().moved(shift, [0.0; 3]);
                let now = seen(pose);
                assert!(now > 40, "{shift:?}: {now} pixels");
                // Away is smaller, closer is larger.
                if way == 2 {
                    assert_eq!(now > start, sign > 0.0);
                }
            }
        }
        // One can look through the bore from above.
        let top = Pose {
            turn: view(rustmouse_hid::VirtualKey::Top).unwrap(),
            place: [0.0; 3],
        };
        let image = model.draw(top, [90, 90], &theme);
        assert_eq!(image.pixels()[45 * 90 + 45].a(), 0);
    }
}
