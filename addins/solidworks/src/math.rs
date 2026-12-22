//! How a movement of the cap changes a view of SolidWorks, or a part in it.
//!
//! The arithmetic of the stock add-in, `TDxSW64.dll` 3.8.0.21825 (SHA-256
//! 653dd997f464d7a98afc84f4144b6b4e124a6e2507955f3aa92325483a949e3d;
//! addresses here are RVAs in it), checked against movements recorded in
//! SolidWorks (`tests/movements.rs`). docs/spec/solidworks.md §4.
//!
//! All vectors are rows: SolidWorks shows the point `x` of a model at
//! `scale·(x·O + d) + T`, in metres on the screen, x to the right, y up and z
//! towards the user.

/// Counts of the device for a metre on the screen (`0x43430`).
const PER_METRE: f64 = 46_811.428_571_428_57;
/// Counts for a radian.
const PER_RADIAN: f64 = 5_851.428_571_428_572;
/// The view's scale stays in between.
const SCALE: (f64, f64) = (1e-4, 1e6);

/// A point or direction.
pub type Vec3 = [f64; 3];

/// The sum of two vectors.
pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|i| a[i] + b[i])
}

/// Their difference.
pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|i| a[i] - b[i])
}

/// `k` times a vector.
pub fn mul(a: Vec3, k: f64) -> Vec3 {
    a.map(|v| v * k)
}

/// The dot product.
pub fn dot(a: Vec3, b: Vec3) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

/// A rotation, by rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rot(pub [Vec3; 3]);

impl Rot {
    /// None.
    pub const NONE: Self = Self([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);

    /// The three angles at once, in radians (`0x410c0`).
    pub fn of(angles: Vec3) -> Self {
        let [(sx, cx), (sy, cy), (sz, cz)] = angles.map(f64::sin_cos);
        Self([
            [cy * cz, cy * sz, -sy],
            [sx * sy * cz - cx * sz, sx * sy * sz + cx * cz, sx * cy],
            [cx * sy * cz + sx * sz, cx * sy * sz - sx * cz, cx * cy],
        ])
    }

    /// `v·self`.
    pub fn apply(&self, v: Vec3) -> Vec3 {
        std::array::from_fn(|j| (0..3).map(|i| v[i] * self.0[i][j]).sum())
    }

    /// `self·then`: first this, then the other.
    pub fn then(&self, then: &Self) -> Self {
        Self(self.0.map(|row| then.apply(row)))
    }

    /// A part of this turn, about the same axis: none of it at 0, all at 1.
    pub fn part(&self, t: f64) -> Self {
        let r = &self.0;
        let cos = ((r[0][0] + r[1][1] + r[2][2] - 1.0) / 2.0).clamp(-1.0, 1.0);
        let angle = cos.acos();
        if t >= 1.0 || angle < 1e-9 {
            return *self;
        }
        // The matrix that multiplies by the axis, from the part of the turn
        // that differs from its inverse; half a turn has none, but its axis is
        // in the rest.
        let axis = if angle.sin() > 1e-6 {
            let k = 2.0 * angle.sin();
            [
                (r[1][2] - r[2][1]) / k,
                (r[2][0] - r[0][2]) / k,
                (r[0][1] - r[1][0]) / k,
            ]
        } else {
            let square = |i: usize| (r[i][i] + 1.0) / 2.0;
            let i = (0..3).fold(0, |a, b| if square(b) > square(a) { b } else { a });
            let length = square(i).sqrt();
            std::array::from_fn(|j| {
                if i == j {
                    length
                } else {
                    (r[i][j] + r[j][i]) / (4.0 * length)
                }
            })
        };
        let [x, y, z] = axis;
        let k = Self([[0.0, z, -y], [-z, 0.0, x], [y, -x, 0.0]]);
        let kk = k.then(&k);
        let (sin, cos) = (angle * t).sin_cos();
        Self(std::array::from_fn(|i| {
            std::array::from_fn(|j| Self::NONE.0[i][j] + sin * k.0[i][j] + (1.0 - cos) * kk.0[i][j])
        }))
    }

    /// The other way round.
    pub fn inverse(&self) -> Self {
        Self(std::array::from_fn(|i| {
            std::array::from_fn(|j| self.0[j][i])
        }))
    }
}

/// `x → scale·x·rot + shift`: what an `IMathTransform` does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    /// The rotation.
    pub rot: Rot,
    /// The shift, after everything else.
    pub shift: Vec3,
    /// The scale.
    pub scale: f64,
}

impl Transform {
    /// From `IMathTransform.ArrayData`.
    pub fn from_array(a: &[f64]) -> Option<Self> {
        let [r0, r1, r2, r3, r4, r5, r6, r7, r8, x, y, z, scale, ..] = *a else {
            return None;
        };
        (scale != 0.0 && a.iter().all(|v| v.is_finite())).then_some(Self {
            rot: Rot([[r0, r1, r2], [r3, r4, r5], [r6, r7, r8]]),
            shift: [x, y, z],
            scale,
        })
    }

    /// For `IMathUtility.CreateTransform`.
    pub fn to_array(self) -> [f64; 16] {
        let mut a = [0.0; 16];
        for (i, row) in self.rot.0.iter().enumerate() {
            a[3 * i..3 * i + 3].copy_from_slice(row);
        }
        a[9..12].copy_from_slice(&self.shift);
        a[12] = self.scale;
        a
    }

    /// Where a point goes.
    pub fn point(&self, p: Vec3) -> Vec3 {
        add(mul(self.rot.apply(p), self.scale), self.shift)
    }

    /// Where a point came from.
    pub fn point_back(&self, p: Vec3) -> Vec3 {
        let p = mul(sub(p, self.shift), 1.0 / self.scale);
        self.rot.inverse().apply(p)
    }
}

/// One sample of the cap: `[tx, ty, tz, rx, ry, rz]`, x to the right, y up, z
/// towards the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Input(pub [i32; 6]);

impl Input {
    /// From an event of siappdll, whose z points away from the user. The stock
    /// add-in gets its input over RPC with z turned like this (docs/spec/magellan.md).
    pub fn from_device([tx, ty, tz, rx, ry, rz]: [i32; 6]) -> Self {
        Self([tx, ty, tz.saturating_neg(), rx, ry, rz.saturating_neg()])
    }

    fn shift(&self) -> Vec3 {
        std::array::from_fn(|i| f64::from(self.0[i]) / PER_METRE)
    }

    fn turn(&self) -> Rot {
        Rot::of(std::array::from_fn(|i| {
            f64::from(self.0[3 + i]) / PER_RADIAN
        }))
    }
}

/// What an `IModelView` shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// `Scale2`.
    pub scale: f64,
    /// The rotation in `Orientation2`.
    pub rot: Rot,
    /// The shift in it.
    pub inner: Vec3,
    /// `Translation2`.
    pub shift: Vec3,
    /// `HasPerspective`.
    pub perspective: bool,
}

impl View {
    /// From `Orientation2`, a 4×4 matrix by rows, and the others.
    pub fn new(scale: f64, orientation: &[f64], shift: &[f64], perspective: bool) -> Option<Self> {
        let o: &[f64; 16] = orientation.try_into().ok()?;
        let shift: Vec3 = shift.get(..3)?.try_into().ok()?;
        let all = o.iter().chain(&shift).chain([&scale]);
        (all.into_iter().all(|v| v.is_finite()) && scale > 0.0).then_some(Self {
            scale,
            rot: Rot([[o[0], o[1], o[2]], [o[4], o[5], o[6]], [o[8], o[9], o[10]]]),
            inner: [o[12], o[13], o[14]],
            shift,
            perspective,
        })
    }

    /// For `Orientation2`.
    pub fn orientation(&self) -> [f64; 16] {
        let [a, b, c] = self.rot.0;
        let d = self.inner;
        [
            a[0], a[1], a[2], 0.0, b[0], b[1], b[2], 0.0, c[0], c[1], c[2], 0.0, d[0], d[1], d[2],
            1.0,
        ]
    }

    /// Where a point of the model is on the screen, in metres.
    pub fn on_screen(&self, p: Vec3) -> Vec3 {
        add(
            mul(add(self.rot.apply(p), self.inner), self.scale),
            self.shift,
        )
    }

    /// A model's direction for one of the screen.
    pub fn direction(&self, v: Vec3) -> Vec3 {
        self.rot.inverse().apply(v)
    }
    /// On the way to another view: this one at 0, the other at 1.
    pub fn towards(&self, to: &Self, t: f64) -> Self {
        if t >= 1.0 {
            return *to;
        }
        let between = |a: Vec3, b: Vec3| add(a, mul(sub(b, a), t));
        Self {
            scale: self.scale * (to.scale / self.scale).powf(t),
            rot: self.rot.then(&self.rot.inverse().then(&to.rot).part(t)),
            inner: between(self.inner, to.inner),
            shift: between(self.shift, to.shift),
            perspective: self.perspective,
        }
    }

    /// Turned about the point `centre` of the model, which stays in its place.
    pub fn turned(mut self, turn: &Rot, centre: Vec3) -> Self {
        let q = add(self.rot.apply(centre), self.inner);
        self.rot = self.rot.then(turn);
        self.inner = add(turn.apply(sub(self.inner, q)), q);
        self
    }

    /// Larger by `factor`; the place `at` of the screen stays.
    pub fn zoomed(mut self, factor: f64, at: [f64; 2]) -> Self {
        let scale = (self.scale * factor).clamp(SCALE.0, SCALE.1);
        let k = scale / self.scale;
        for (v, at) in self.shift.iter_mut().zip(at) {
            *v = *v * k + at * (1.0 - k);
        }
        self.scale = scale;
        self
    }

    /// After a movement, with the rotation about the point `centre` of the
    /// model.
    ///
    /// The stock add-in lets the view drift a little sideways when it zooms
    /// and turns in one movement; here the middle of the window stays.
    pub fn moved(self, input: &Input, centre: Vec3) -> Self {
        let shift = input.shift();
        let mut v = self;
        let factor = 1.0 + 4.0 * shift[2];
        if self.perspective {
            v.scale = (v.scale * factor).clamp(SCALE.0, SCALE.1);
        } else {
            v = v.zoomed(factor, [0.0; 2]);
        }
        v.shift = add(v.shift, shift);
        v.turned(&input.turn(), centre)
    }

    /// Only the zoom of a movement, twice as fast, at a place on the screen:
    /// what the stock add-in does while the middle mouse button is held.
    pub fn zoomed_at(self, input: &Input, at: [f64; 2]) -> Self {
        self.zoomed(1.0 + 8.0 * input.shift()[2], at)
    }

    /// After a movement in a drawing whose sheet is so large, in metres.
    pub fn moved_sheet(mut self, input: &Input, [width, height]: [f64; 2]) -> Self {
        let shift = input.shift();
        // The size of a 17 × 11 inch sheet [0x43430].
        let faster = (width + height) / 0.4953;
        self = self.zoomed(1.0 + 4.0 * shift[2], [width / 2.0, height / 2.0]);
        self.shift[0] += shift[0] * faster;
        self.shift[1] += shift[1] * faster;
        self
    }
}

/// How a movement moves a part, in the space of its assembly, and where its
/// centre of rotation is then.
///
/// Unlike the stock add-in, which moves a part as far in the model as the view
/// would move on the screen, this divides by the scale: the part moves on the
/// screen like the view does.
pub fn part_moved(view: &View, input: &Input, centre: Vec3, depth: bool) -> (Transform, Vec3) {
    let mut shift = input.shift();
    if !depth {
        shift[2] = 0.0;
    }
    let shift = view.direction(mul(shift, 1.0 / view.scale));
    let back = view.rot.inverse();
    let rot = view.rot.then(&input.turn()).then(&back);
    let new = add(centre, shift);
    let t = Transform {
        rot,
        shift: sub(new, rot.apply(centre)),
        scale: 1.0,
    };
    (t, new)
}

/// A box: its smallest and its largest corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds(pub Vec3, pub Vec3);

impl Bounds {
    /// From the six numbers SolidWorks gives, in any order of the corners.
    pub fn from_array(a: &[f64]) -> Option<Self> {
        let a: &[f64; 6] = a.get(..6)?.try_into().ok()?;
        a.iter().all(|v| v.is_finite()).then(|| {
            Self(
                std::array::from_fn(|i| a[i].min(a[i + 3])),
                std::array::from_fn(|i| a[i].max(a[i + 3])),
            )
        })
    }

    /// Around both.
    pub fn with(self, other: Self) -> Self {
        Self(
            std::array::from_fn(|i| self.0[i].min(other.0[i])),
            std::array::from_fn(|i| self.1[i].max(other.1[i])),
        )
    }

    /// The middle.
    pub fn middle(&self) -> Vec3 {
        mul(add(self.0, self.1), 0.5)
    }

    /// From corner to corner.
    pub fn diagonal(&self) -> f64 {
        let d = sub(self.1, self.0);
        dot(d, d).sqrt()
    }

    /// The corners of the box, made `factor` times as large.
    pub fn corners(&self, factor: f64) -> [Vec3; 8] {
        let middle = self.middle();
        std::array::from_fn(|n| {
            std::array::from_fn(|i| {
                let v = if (n >> i) & 1 == 0 {
                    self.0[i]
                } else {
                    self.1[i]
                };
                middle[i] + (v - middle[i]) * factor
            })
        })
    }

    /// How far along a ray the box, made larger by `radius`, begins; `None` if
    /// the ray passes it.
    pub fn hit(&self, from: Vec3, direction: Vec3, radius: f64) -> Option<f64> {
        let (mut near, mut far) = (0.0f64, f64::INFINITY);
        for i in 0..3 {
            let (low, high) = (self.0[i] - radius, self.1[i] + radius);
            if direction[i].abs() < 1e-12 {
                if from[i] < low || from[i] > high {
                    return None;
                }
                continue;
            }
            let a = (low - from[i]) / direction[i];
            let b = (high - from[i]) / direction[i];
            near = near.max(a.min(b));
            far = far.min(a.max(b));
        }
        (near <= far).then_some(near)
    }
}

/// How much of a quarter turn or other animated change is done after a part
/// `t` of its time.
pub fn eased(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The isometric view from behind: SolidWorks has no name for it. The
/// model's y axis points up, and the viewer is at (−1, 1, −1).
pub fn isometric_behind() -> Rot {
    let (a, b, c) = (0.5f64.sqrt(), 1.0 / 6f64.sqrt(), 1.0 / 3f64.sqrt());
    Rot([[-a, b, -c], [0.0, 2.0 * b, c], [a, b, -c]])
}

/// Turns counts into steps, keeping what is left over: the lines a tree is
/// scrolled by.
#[derive(Debug, Default)]
pub struct Steps(i32);

impl Steps {
    /// Counts for one step.
    const SIZE: i32 = 600;

    /// Adds `counts`; the whole steps in the sum.
    pub fn add(&mut self, counts: i32) -> i32 {
        if counts.signum() * self.0.signum() < 0 {
            self.0 = 0;
        }
        self.0 = self.0.saturating_add(counts);
        let steps = self.0 / Self::SIZE;
        self.0 %= Self::SIZE;
        steps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-12)
    }

    fn view() -> View {
        View {
            scale: 2.0,
            rot: Rot::of([0.3, -0.7, 1.1]),
            inner: [0.01, 0.02, 0.03],
            shift: [0.1, -0.2, 0.05],
            perspective: false,
        }
    }

    #[test]
    fn parts_of_a_turn() {
        let same = |a: Rot, b: Rot| (0..3).all(|i| close(a.0[i], b.0[i]));
        let half = std::f64::consts::PI;
        let diagonal = Rot::of([0.4, 0.3, 0.0]);
        let turns = [
            Rot::of([0.0, 0.0, half / 2.0]),
            Rot::of([-half / 2.0, 0.0, 0.0]),
            Rot::of([0.3, -0.7, 1.1]),
            Rot::of([0.0, half, 0.0]),
            // Half a turn about another axis.
            diagonal
                .inverse()
                .then(&Rot::of([half, 0.0, 0.0]))
                .then(&diagonal),
            Rot::NONE,
        ];
        for turn in turns {
            let third = turn.part(1.0 / 3.0);
            assert!(same(third.then(&third).then(&third), turn), "{turn:?}");
            assert!(same(turn.part(0.0), Rot::NONE));
            assert_eq!(turn.part(1.0), turn);
        }
        let quarter = Rot::of([0.0, 0.0, half / 2.0]);
        assert!(same(quarter.part(0.5), Rot::of([0.0, 0.0, half / 4.0])));
    }

    #[test]
    fn on_the_way_to_a_view() {
        let from = view();
        let mut to = from.turned(&Rot::of([1.0, 0.0, 0.5]), [0.1; 3]);
        to.scale = 8.0;
        let half = from.towards(&to, 0.5);
        assert!((half.scale - 4.0).abs() < 1e-12);
        assert_eq!(from.towards(&to, 1.0), to);
        let start = from.towards(&to, 0.0);
        assert!(close(
            start.on_screen([1.0, 2.0, 3.0]),
            from.on_screen([1.0, 2.0, 3.0])
        ));
    }

    #[test]
    fn the_centre_stays() {
        let (v, centre) = (view(), [0.2, 0.1, -0.3]);
        let new = v.moved(&Input([0, 0, 0, 200, -90, 40]), centre);
        assert!(close(v.on_screen(centre), new.on_screen(centre)));
        assert_ne!(v.rot, new.rot);
    }

    #[test]
    fn zooming_keeps_the_place() {
        let v = view();
        let at = v.on_screen([0.0; 3]);
        let new = v.zoomed_at(&Input([50, 0, 300, 90, 0, 0]), [at[0], at[1]]);
        assert!(new.scale > v.scale);
        let after = new.on_screen([0.0; 3]);
        assert!((after[0] - at[0]).abs() < 1e-12 && (after[1] - at[1]).abs() < 1e-12);
        // Never out of SolidWorks' range.
        assert_eq!(v.zoomed(1e9, [0.0; 2]).scale, 1e6);
        assert_eq!(v.zoomed(-3.0, [0.0; 2]).scale, 1e-4);
    }

    /// A part moves on the screen as far as the view would, and turns the same
    /// way.
    #[test]
    fn parts_move_like_the_view() {
        let (v, centre) = (view(), [0.2, 0.1, -0.3]);
        let input = Input([120, -60, 0, 80, 40, -30]);
        let (t, new) = part_moved(&v, &input, centre, false);
        assert!(close(t.point(centre), new));
        let whole = v.moved(&input, centre);
        for p in [centre, [0.0; 3], [0.4, -0.2, 0.1]] {
            assert!(close(v.on_screen(t.point(p)), whole.on_screen(p)));
        }
        let away = Input([0, 0, 300, 0, 0, 0]);
        assert_eq!(part_moved(&v, &away, centre, false).1, centre);
        let (_, deep) = part_moved(&v, &away, centre, true);
        let moved = sub(v.on_screen(deep), v.on_screen(centre));
        assert!(close(moved, [0.0, 0.0, 300.0 / PER_METRE]));
    }

    #[test]
    fn transforms_and_back() {
        let t = Transform {
            rot: Rot::of([1.0, 0.2, -0.4]),
            shift: [3.0, 2.0, 1.0],
            scale: 500.0,
        };
        assert_eq!(Transform::from_array(&t.to_array()), Some(t));
        let p = [0.1, 0.2, 0.3];
        assert!(close(t.point_back(t.point(p)), p));
        assert_eq!(Transform::from_array(&[0.0; 16]), None);
    }

    #[test]
    fn boxes_and_rays() {
        let b = Bounds::from_array(&[1.0, 1.0, 1.0, -1.0, -1.0, -1.0]).unwrap();
        assert_eq!(b, Bounds([-1.0; 3], [1.0; 3]));
        let z = [0.0, 0.0, 1.0];
        assert_eq!(b.hit([0.0, 0.0, -5.0], z, 0.0), Some(4.0));
        assert_eq!(b.hit([2.0, 0.0, -5.0], z, 0.0), None);
        assert_eq!(b.hit([2.0, 0.0, -5.0], z, 1.5), Some(2.5));
        assert_eq!(b.hit([0.0, 0.0, 5.0], z, 0.0), None);
        assert_eq!(b.corners(0.5)[7], [0.5; 3]);
    }

    #[test]
    fn behind_is_a_rotation() {
        let r = isometric_behind();
        let one = r.then(&r.inverse());
        for (row, expect) in one.0.iter().zip(Rot::NONE.0) {
            assert!(close(*row, expect));
        }
        let [a, b, c] = r.0;
        let cross = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        assert!(close(cross, c));
        // What is up in the model is up on the screen, and not to the side.
        assert!(b[0] == 0.0 && b[1] > 0.0);
    }

    #[test]
    fn steps_keep_the_rest() {
        let mut s = Steps::default();
        assert_eq!((s.add(350), s.add(350), s.add(1000)), (0, 1, 1));
        assert_eq!((s.add(-350), s.add(-350)), (0, -1));
    }
}
