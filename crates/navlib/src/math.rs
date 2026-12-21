//! Just enough 3D maths: points, rigid poses and boxes.

/// A point or vector.
pub type Vec3 = [f64; 3];

pub(crate) fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(crate) fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn scale(a: Vec3, s: f64) -> Vec3 {
    a.map(|x| x * s)
}

pub(crate) fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn norm(a: Vec3) -> f64 {
    dot(a, a).sqrt()
}

/// `a` + (`b` − `a`)·`t`.
pub(crate) fn lerp(a: Vec3, b: Vec3, t: f64) -> Vec3 {
    add(a, scale(sub(b, a), t))
}

/// A rotation, as the images of the axes (matrix columns).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rot(pub [Vec3; 3]);

impl Rot {
    /// No rotation.
    pub const IDENTITY: Self = Self([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);

    /// Around a unit axis.
    pub fn about(axis: Vec3, angle: f64) -> Self {
        let (s, c) = angle.sin_cos();
        Self(Self::IDENTITY.0.map(|e| {
            // Rodrigues' formula.
            add(
                add(scale(e, c), scale(cross(axis, e), s)),
                scale(axis, dot(axis, e) * (1.0 - c)),
            )
        }))
    }

    /// Applies the rotation.
    pub fn apply(&self, v: Vec3) -> Vec3 {
        let [x, y, z] = self.0;
        add(add(scale(x, v[0]), scale(y, v[1])), scale(z, v[2]))
    }

    /// Applies the inverse.
    pub fn unapply(&self, v: Vec3) -> Vec3 {
        self.0.map(|axis| dot(axis, v))
    }

    /// `self` after `first`.
    pub fn after(&self, first: &Self) -> Self {
        Self(first.0.map(|c| self.apply(c)))
    }

    /// The inverse.
    pub fn inverse(&self) -> Self {
        let m = self.0;
        Self([0, 1, 2].map(|i| [m[0][i], m[1][i], m[2][i]]))
    }

    /// Unit axis and angle in 0..=π.
    pub fn axis_angle(&self) -> (Vec3, f64) {
        // By way of the quaternion, which is well conditioned at every angle.
        let m = |row: usize, col: usize| self.0[col][row];
        let trace = m(0, 0) + m(1, 1) + m(2, 2);
        let (mut w, mut v);
        if trace > 0.0 {
            let s = (trace + 1.0).sqrt() * 2.0;
            w = s / 4.0;
            v = [
                (m(2, 1) - m(1, 2)) / s,
                (m(0, 2) - m(2, 0)) / s,
                (m(1, 0) - m(0, 1)) / s,
            ];
        } else {
            let i = (0..3)
                .max_by(|&a, &b| m(a, a).total_cmp(&m(b, b)))
                .unwrap_or(0);
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            let s = (1.0 + m(i, i) - m(j, j) - m(k, k)).max(0.0).sqrt() * 2.0;
            w = (m(k, j) - m(j, k)) / s;
            v = [0.0; 3];
            v[i] = s / 4.0;
            v[j] = (m(j, i) + m(i, j)) / s;
            v[k] = (m(k, i) + m(i, k)) / s;
        }
        if w < 0.0 {
            w = -w;
            v = v.map(|x| -x);
        }
        let n = norm(v);
        if n < 1e-15 {
            return ([0.0, 0.0, 1.0], 0.0);
        }
        (scale(v, 1.0 / n), 2.0 * n.atan2(w))
    }
}

/// Where the camera is: camera to world, looking along its −Z, +Y up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// Orientation.
    pub rot: Rot,
    /// The eye.
    pub pos: Vec3,
}

impl Pose {
    /// From `view.affine` as the C API has it by default: 16 doubles, one
    /// axis after the other, the position last.
    pub fn from_matrix(m: &[f64; 16]) -> Option<Self> {
        if !m.iter().all(|x| x.is_finite()) {
            return None;
        }
        let col = |i: usize| [m[4 * i], m[4 * i + 1], m[4 * i + 2]];
        Some(Self {
            rot: Rot([col(0), col(1), col(2)]),
            pos: col(3),
        })
    }

    /// The reverse of [`Pose::from_matrix`].
    pub fn matrix(&self) -> [f64; 16] {
        let mut m = [0.0; 16];
        for (i, c) in self.rot.0.iter().chain([&self.pos]).enumerate() {
            m[4 * i..4 * i + 3].copy_from_slice(c);
        }
        m[15] = 1.0;
        m
    }

    pub(crate) fn to_world(self, p: Vec3) -> Vec3 {
        add(self.rot.apply(p), self.pos)
    }

    pub(crate) fn to_camera(self, p: Vec3) -> Vec3 {
        self.rot.unapply(sub(p, self.pos))
    }

    /// Rotated about a point in the world.
    pub(crate) fn rotated(self, r: &Rot, pivot: Vec3) -> Self {
        Self {
            rot: r.after(&self.rot),
            pos: add(pivot, r.apply(sub(self.pos, pivot))),
        }
    }
}

/// An axis-aligned box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    /// Smallest coordinates.
    pub min: Vec3,
    /// Largest coordinates.
    pub max: Vec3,
}

impl Aabb {
    /// From a `box_t`; `None` if it is inside out or not finite.
    pub fn new(b: &[f64; 6]) -> Option<Self> {
        let b = Self {
            min: [b[0], b[1], b[2]],
            max: [b[3], b[4], b[5]],
        };
        (0..3)
            .all(|i| b.min[i].is_finite() && b.max[i].is_finite() && b.min[i] <= b.max[i])
            .then_some(b)
    }

    pub(crate) fn center(&self) -> Vec3 {
        scale(add(self.min, self.max), 0.5)
    }

    pub(crate) fn size(&self) -> Vec3 {
        sub(self.max, self.min)
    }

    pub(crate) fn corners(&self) -> [Vec3; 8] {
        std::array::from_fn(|i| {
            std::array::from_fn(|k| {
                if (i >> k) & 1 == 0 {
                    self.min[k]
                } else {
                    self.max[k]
                }
            })
        })
    }

    /// The box around this one in camera coordinates.
    pub(crate) fn in_camera(&self, camera: Pose) -> Self {
        let mut b = Self {
            min: [f64::INFINITY; 3],
            max: [f64::NEG_INFINITY; 3],
        };
        for c in self.corners() {
            let c = camera.to_camera(c);
            for (i, x) in c.into_iter().enumerate() {
                b.min[i] = b.min[i].min(x);
                b.max[i] = b.max[i].max(x);
            }
        }
        b
    }

    /// Whether a point is inside, give or take `eps`, which counts both as
    /// a length and as a fraction of the coordinates (stock 0x18006ab10).
    pub(crate) fn contains(&self, p: Vec3, eps: f64) -> bool {
        let below = |a: f64, b: f64| b - a >= eps && b - a > a.abs().max(b.abs()) * eps;
        (0..3).all(|i| !below(p[i], self.min[i]) && !below(self.max[i], p[i]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_angle_round_trip() {
        let axis = scale([1.0, -2.0, 0.5], 1.0 / norm([1.0, -2.0, 0.5]));
        for angle in [1e-6, 0.3, 1.6, 3.0, std::f64::consts::PI] {
            let r = Rot::about(axis, angle);
            let (a, t) = r.axis_angle();
            let back = Rot::about(a, t);
            for (x, y) in r.0.iter().flatten().zip(back.0.iter().flatten()) {
                assert!((x - y).abs() < 1e-9, "{angle}");
            }
        }
        assert_eq!(Rot::IDENTITY.axis_angle().1, 0.0);
    }

    #[test]
    fn camera_frame() {
        let p = Pose {
            rot: Rot::about([0.0, 0.0, 1.0], 0.5),
            pos: [1.0, 2.0, 3.0],
        };
        let q = p.to_camera(p.to_world([4.0, 5.0, 6.0]));
        assert!(norm(sub(q, [4.0, 5.0, 6.0])) < 1e-12);
        assert_eq!(Pose::from_matrix(&p.matrix()), Some(p));
    }
}
