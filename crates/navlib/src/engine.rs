//! The engine's state machine.

use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI};
use std::time::{Duration, Instant};

use crate::math::{Aabb, Pose, Rot, Vec3, add, dot, lerp, norm, scale, sub};
use crate::{App, Value};

/// `V3DCMD_*` view commands (SDK `v3dcmds.h`; which ones the library acts
/// on: 0x18005a9a0).
#[allow(missing_docs)]
pub mod v3dcmd {
    pub const FIT: u32 = 2;
    pub const TOP: u32 = 3;
    pub const LEFT: u32 = 4;
    pub const RIGHT: u32 = 5;
    pub const FRONT: u32 = 6;
    pub const BOTTOM: u32 = 7;
    pub const BACK: u32 = 8;
    pub const ROLL_CW: u32 = 9;
    pub const ROLL_CCW: u32 = 10;
    pub const ISO1: u32 = 11;
    pub const ISO2: u32 = 12;
    /// Quarter turns about the camera's own axes.
    pub const SPIN_CW: u32 = 0x22;
    pub const SPIN_CCW: u32 = 0x23;
    pub const TILT_CW: u32 = 0x24;
    pub const TILT_CCW: u32 = 0x25;
    /// The first of three: recall the views saved with 0x70..=0x72.
    pub const VIEW_1: u32 = 0x4C;
    /// The first of three.
    pub const SAVE_VIEW_1: u32 = 0x70;
}

/// Full speed for one count of cap motion: radians, or view sizes, per
/// second. Every axis is linear.
const RATE: f64 = 0.008;
/// Time step of the first frame of a motion.
const FIRST_STEP: f64 = 1.0 / 120.0;
/// Longest time step for cap motion. Animations have no limit.
const MAX_STEP: f64 = 0.064;
/// Smaller rotations are ignored.
const MIN_ANGLE: f64 = 1e-7;
/// What counts as unchanged.
const SAME: f64 = f32::EPSILON as f64;
/// The pivot search looks at this part of the view (by area).
const HIT_VIEW: f64 = 10.0;
/// How long the cap must rest before a motion ends.
const REST: Duration = Duration::from_millis(100);
/// How long a zoom button must be held.
const HOLD: Duration = Duration::from_millis(240);
/// A held zoom button zooms by 1.5 in 300 ms, in steps of 100 ms.
const ZOOM_STEP: f64 = 0.1;

/// The view's shape. Perspective frustums are scaled to a near distance of
/// at most 0.1, as the stock library does (it shows in `hit.aperture`).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lens {
    perspective: bool,
    left: f64,
    bottom: f64,
    right: f64,
    top: f64,
    near: f64,
    far: f64,
}

impl Lens {
    fn width(&self) -> f64 {
        self.right - self.left
    }

    fn height(&self) -> f64 {
        self.top - self.bottom
    }

    fn frustum(f: [f64; 6]) -> Self {
        let [l, r, b, t, near, far] = f;
        let s = if near > 0.1 { 0.1 / near } else { 1.0 };
        Self {
            perspective: true,
            left: l * s,
            right: r * s,
            bottom: b * s,
            top: t * s,
            near: near * s,
            far: far.max(1000.0),
        }
    }

    /// Without `view.frustum`: 90° high, golden aspect ratio.
    fn default_frustum() -> Self {
        let (h, w) = (0.1, 0.161_803_398_874_9);
        Self::frustum([-w, w, -h, h, 0.1, 1000.0])
    }

    fn extents(b: [f64; 6]) -> Self {
        Self {
            perspective: false,
            left: b[0],
            bottom: b[1],
            near: b[2],
            right: b[3],
            top: b[4],
            far: b[5],
        }
    }

    fn to_extents(self) -> [f64; 6] {
        [
            self.left,
            self.bottom,
            self.near,
            self.right,
            self.top,
            self.far,
        ]
    }

    fn valid(&self) -> bool {
        [self.left, self.right, self.bottom, self.top]
            .iter()
            .all(|x| x.is_finite())
            && self.width() > 0.0
            && self.height() > 0.0
            && (!self.perspective || self.near > 0.0)
    }

    /// Extents scaled about the camera axis.
    fn scaled(mut self, s: f64) -> Self {
        self.left *= s;
        self.right *= s;
        self.bottom *= s;
        self.top *= s;
        self
    }
}

/// What the camera may do (0x18008b480).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Perspective,
    /// Orthographic.
    Free,
    /// Orthographic and not to be rotated: a 2D view, or a sketch plane
    /// seen face on.
    Flat,
}

/// A camera pose with its lens.
#[derive(Debug, Clone, Copy)]
struct ViewState {
    pose: Pose,
    lens: Lens,
}

/// What was last read from the app.
#[derive(Debug, Clone, Copy)]
struct Scene {
    view: ViewState,
    kind: Kind,
    target: Option<Vec3>,
    front: Rot,
    model: Option<Aabb>,
    selection: Option<Aabb>,
}

impl Scene {
    /// What commands and pivots are about: the selection if there is one.
    fn volume(&self) -> Option<Aabb> {
        self.selection.or(self.model)
    }
}

/// A view change in progress.
#[derive(Debug, Clone, Copy)]
struct Animation {
    from: ViewState,
    to: ViewState,
    /// The rotation goes about this point.
    center: Vec3,
    axis: Vec3,
    angle: f64,
    time: f64,
}

impl Animation {
    const ACCELERATE: f64 = 0.1;
    const TOTAL: f64 = 0.6;

    fn new(from: ViewState, to: ViewState, center: Vec3) -> Self {
        let (axis, angle) = to.pose.rot.after(&from.pose.rot.inverse()).axis_angle();
        Self {
            from,
            to,
            center,
            axis,
            angle,
            time: 0.0,
        }
    }

    /// Fraction done (0x180057d80): constant acceleration, then constant
    /// deceleration five times as long.
    fn progress(t: f64) -> f64 {
        let (up, total) = (Self::ACCELERATE, Self::TOTAL);
        if t <= 0.0 {
            0.0
        } else if t <= up {
            t * t / (up * total)
        } else if t < total {
            1.0 - (total - t).powi(2) / ((total - up) * total)
        } else {
            1.0
        }
    }

    fn state(&self) -> ViewState {
        let p = Self::progress(self.time);
        if p >= 1.0 {
            return self.to;
        }
        let r = Rot::about(self.axis, self.angle * p);
        let whole = Rot::about(self.axis, self.angle);
        // The eye relative to the centre, without the rotation.
        let a = sub(self.from.pose.pos, self.center);
        let b = whole.unapply(sub(self.to.pose.pos, self.center));
        let pose = Pose {
            rot: r.after(&self.from.pose.rot),
            pos: add(self.center, r.apply(lerp(a, b, p))),
        };
        let mix = |a: f64, b: f64| a + (b - a) * p;
        let (f, t) = (self.from.lens, self.to.lens);
        let lens = Lens {
            left: mix(f.left, t.left),
            right: mix(f.right, t.right),
            bottom: mix(f.bottom, t.bottom),
            top: mix(f.top, t.top),
            ..f
        };
        ViewState { pose, lens }
    }

    fn done(&self) -> bool {
        self.time >= Self::TOTAL - 1e-9
    }
}

/// A zoom button being held (0x180060790, 0x1800611b0).
#[derive(Debug, Clone, Copy)]
struct Zoom {
    function: u32,
    out: bool,
    since: Instant,
    /// Time into the current step, and the view at its start.
    step: Option<(f64, ViewState)>,
    /// Zooms towards this point.
    at: Vec3,
}

impl Zoom {
    fn advance(&mut self, here: ViewState, dt: f64, now: Instant) -> Option<ViewState> {
        if now.duration_since(self.since) < HOLD {
            return None;
        }
        let (time, from) = match self.step {
            None => (FIRST_STEP, here),
            Some((t, _)) if t >= ZOOM_STEP => (dt.min(ZOOM_STEP), here),
            Some((t, from)) => ((t + dt).min(ZOOM_STEP), from),
        };
        self.step = Some((time, from));
        let whole = 1.5f64.powf(if self.out { 1.0 } else { -1.0 } / 3.0);
        let grow = (whole - 1.0) * (time / ZOOM_STEP);
        let ViewState { mut pose, mut lens } = from;
        let at = pose.to_camera(self.at);
        let offset = if lens.perspective {
            [0.0, 0.0, -at[2] * grow]
        } else {
            lens = lens.scaled(1.0 + grow);
            [-at[0] * grow, -at[1] * grow, 0.0]
        };
        pose.pos = add(pose.pos, pose.rot.apply(offset));
        Some(ViewState { pose, lens })
    }
}

/// The navigation state of one view.
#[derive(Debug, Default)]
pub struct Engine {
    scene: Option<Scene>,
    pivot: Option<Vec3>,
    /// The pivot was chosen by the user or the app.
    user_pivot: bool,
    /// Cap motion in the SiApp frame: tx ty tz rx ry rz.
    motion: [f64; 6],
    /// Since when the cap rests.
    rest: Option<Instant>,
    /// A frame was sent since then.
    rest_sent: bool,
    /// Between `motion` true and false.
    moving: bool,
    animation: Option<Animation>,
    zoom: Option<Zoom>,
    saved: [Option<ViewState>; 3],
    /// Time of the last frame, in seconds; `None` for the first of a motion.
    last_frame: Option<f64>,
    transaction: i32,
}

impl Engine {
    /// A view nothing is known about yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether [`Engine::frame`] should be called: a motion is under way.
    pub fn moving(&self) -> bool {
        self.moving
    }

    /// The pivot last used.
    pub fn pivot(&self) -> Option<Vec3> {
        self.pivot
    }

    /// Whether the pivot was given by the app.
    pub fn user_pivot(&self) -> bool {
        self.user_pivot
    }

    /// New cap motion, in counts of the SiApp frame.
    pub fn motion(&mut self, app: &mut impl App, motion: [i32; 6], now: Instant) {
        self.motion = motion.map(f64::from);
        if self.resting() {
            self.rest.get_or_insert(now);
            return;
        }
        self.rest = None;
        self.rest_sent = false;
        self.begin(app, true);
    }

    /// Ends a motion at once, e.g. when the app loses the device.
    pub fn stop(&mut self, app: &mut impl App) {
        self.motion = [0.0; 6];
        self.animation = None;
        self.zoom = None;
        self.end(app);
    }

    /// Whether [`Engine::command`] does anything with a `V3DCMD`.
    pub fn handles(function: u32) -> bool {
        matches!(function, 2..=12 | 0x22..=0x25 | 0x2A..=0x31 | 0x4C..=0x4E | 0x70..=0x72)
    }

    /// A view command's button went down or up.
    pub fn command(&mut self, app: &mut impl App, function: u32, pressed: bool, now: Instant) {
        if !pressed {
            if self.zoom.is_some_and(|z| z.function == function) {
                self.zoom = None;
                self.idle(app);
            }
            return;
        }
        if !Self::handles(function) {
            return;
        }
        if let i @ 0..=2 = function.wrapping_sub(v3dcmd::SAVE_VIEW_1) {
            if !self.moving && self.refresh(app) {
                self.choose_pivot(app);
            }
            self.saved[i as usize] = self.scene.map(|s| s.view);
            return;
        }
        if !self.begin(app, false) {
            return;
        }
        if matches!(function, 0x2A..=0x31) {
            self.zoom = self.zoom_point(app).map(|at| Zoom {
                function,
                out: matches!(function, 0x2A | 0x2C | 0x2E | 0x31),
                since: now,
                step: None,
                at,
            });
        } else if let Some(s) = self.scene {
            if let Some(to) = self.goal(&s, function) {
                let center = s.volume().map_or(s.view.pose.pos, |v| v.center());
                self.zoom = None;
                self.animation = Some(Animation::new(s.view, to, center));
            }
        }
        self.idle(app);
    }

    /// The view a command leads to.
    fn goal(&self, s: &Scene, function: u32) -> Option<ViewState> {
        use v3dcmd::*;
        const X: Vec3 = [1.0, 0.0, 0.0];
        const Y: Vec3 = [0.0, 1.0, 0.0];
        const Z: Vec3 = [0.0, 0.0, 1.0];
        let ViewState { pose, lens } = s.view;
        if let i @ 0..=2 = function.wrapping_sub(VIEW_1) {
            return self.saved[i as usize].filter(|v| v.lens.perspective == lens.perspective);
        }
        let volume = s.volume()?;
        // Quarter turns keep the distance.
        let turn = match function {
            ROLL_CW => Some((Z, FRAC_PI_2)),
            ROLL_CCW => Some((Z, -FRAC_PI_2)),
            SPIN_CW => Some((Y, FRAC_PI_2)),
            SPIN_CCW => Some((Y, -FRAC_PI_2)),
            TILT_CW => Some((X, FRAC_PI_2)),
            TILT_CCW => Some((X, -FRAC_PI_2)),
            _ => None,
        };
        if let Some((axis, angle)) = turn {
            let r = Rot::about(pose.rot.apply(axis), angle);
            return Some(ViewState {
                pose: pose.rotated(&r, volume.center()),
                lens,
            });
        }
        // The angle from which a cube's corner points at the camera.
        let iso = -FRAC_1_SQRT_2.atan();
        let local = match function {
            FIT => None,
            FRONT => Some(Rot::IDENTITY),
            TOP => Some(Rot::about(X, -FRAC_PI_2)),
            BOTTOM => Some(Rot::about(X, FRAC_PI_2)),
            RIGHT => Some(Rot::about(Y, FRAC_PI_2)),
            LEFT => Some(Rot::about(Y, -FRAC_PI_2)),
            BACK => Some(Rot::about(Y, PI)),
            ISO1 => Some(Rot::about(Y, FRAC_PI_4).after(&Rot::about(X, iso))),
            ISO2 => Some(Rot::about(Y, PI + FRAC_PI_4).after(&Rot::about(X, iso))),
            _ => return None,
        };
        let rot = local.map_or(pose.rot, |l| s.front.after(&l));
        let turned = ViewState {
            pose: Pose { rot, ..pose },
            lens,
        };
        Some(fit(turned, &volume))
    }

    /// Something the app says changed.
    pub fn notify(&mut self, app: &mut impl App, name: &str, value: &Value) {
        match (name, value) {
            ("view.affine", Value::Matrix(m)) => {
                if let (Some(s), Some(p)) = (&mut self.scene, Pose::from_matrix(m)) {
                    s.view.pose = p;
                }
            }
            ("view.extents", Value::Box(b)) => {
                let lens = Lens::extents(*b);
                if let Some(s) = &mut self.scene {
                    if !s.view.lens.perspective && lens.valid() {
                        s.view.lens = lens;
                    }
                }
            }
            ("pivot.position", Value::Point(p)) => {
                self.user_pivot = true;
                self.pivot = Some(*p);
            }
            ("pivot.user", Value::Bool(user)) => {
                self.user_pivot = *user;
                if *user {
                    if let Some(p) = read_point(app, "pivot.position") {
                        self.pivot = Some(p);
                    }
                }
            }
            (
                "model.extents"
                | "coordinateSystem"
                | "views.front"
                | "view.perspective"
                | "view.rotatable"
                | "view.constructionPlane"
                | "view.frustum"
                | "view.target",
                _,
            ) if self.scene.is_some() && self.refresh_all(app) => {
                self.choose_pivot(app);
            }
            _ => {}
        }
    }

    /// One frame. `time` is the frame's time in seconds.
    pub fn frame(&mut self, app: &mut impl App, time: f64, now: Instant) {
        if !self.moving {
            return;
        }
        let Some(mut scene) = self.scene else {
            return;
        };
        let resting = self.resting() && self.animation.is_none() && self.zoom.is_none();
        if resting && self.rest_sent && self.rest.is_none_or(|t| now.duration_since(t) >= REST) {
            self.end(app);
            return;
        }
        // The first frame at rest is still sent, empty.
        self.rest_sent = resting;
        let step = self.last_frame.map_or(FIRST_STEP, |t| (time - t).max(0.0));
        self.last_frame = Some(time);

        self.transaction = self.transaction.wrapping_add(1).max(1);
        app.set("transaction", Value::Long(self.transaction));
        let mut ended = false;
        if let Some(a) = &mut self.animation {
            a.time += step;
            let v = a.state();
            ended = a.done();
            write_view(app, &mut scene, v, true);
        } else if let Some(v) = self
            .zoom
            .as_mut()
            .and_then(|z| z.advance(scene.view, step, now))
        {
            write_view(app, &mut scene, v, false);
        }
        if ended {
            self.animation = None;
            if !self.resting() {
                show_pivot(app, scene.kind != Kind::Flat);
            }
        }
        if !self.resting() {
            if let Some(v) = self.moved(&scene, step.min(MAX_STEP)) {
                write_view(app, &mut scene, v, false);
            }
        }
        self.scene = Some(scene);
        if let Some(target) = scene.target.filter(|_| !self.user_pivot) {
            if self.pivot != Some(target) {
                self.pivot = Some(target);
                app.set("pivot.position", Value::Point(target));
            }
        }
        app.set("transaction", Value::Long(0));
        if ended {
            self.idle(app);
        }
    }

    fn resting(&self) -> bool {
        self.motion == [0.0; 6]
    }

    /// The camera after `dt` of the current cap motion (0x180053c20 with
    /// the "object" model: the scene follows the cap).
    fn moved(&self, s: &Scene, dt: f64) -> Option<ViewState> {
        let pivot = self.pivot?;
        s.volume()?;
        if dt <= 0.0 {
            return None;
        }
        let [tx, ty, tz, rx, ry, rz] = self.motion.map(|m| m * RATE * dt);
        let ViewState { mut pose, mut lens } = s.view;
        let angle = norm([rx, ry, rz]);
        if s.kind != Kind::Flat && angle > MIN_ANGLE {
            let axis = pose.rot.apply(scale([rx, ry, rz], 1.0 / angle));
            pose = pose.rotated(&Rot::about(axis, -angle), pivot);
        }
        let offset = if lens.perspective {
            let distance = norm(sub(pose.pos, pivot));
            let half = lens.height() / (2.0 * lens.near);
            [-tx * distance * half, -ty * distance * half, tz * distance]
        } else {
            let half = lens.width() / 2.0;
            lens = lens.scaled(tz.exp());
            [-tx * half, -ty * half, 0.0]
        };
        pose.pos = add(pose.pos, pose.rot.apply(offset));
        Some(ViewState { pose, lens })
    }

    /// Reads what a motion starts from. False if the app has no view.
    fn refresh(&mut self, app: &mut impl App) -> bool {
        let Some(old) = self.scene else {
            return self.refresh_all(app);
        };
        let Some((view, kind)) = read_view(app) else {
            return false;
        };
        self.scene = Some(Scene {
            view,
            kind,
            target: read_point(app, "view.target"),
            selection: read_selection(app),
            // Kept while nothing says it changed, as the stock library does.
            model: old.model.or_else(|| read_box(app, "model.extents")),
            ..old
        });
        true
    }

    fn refresh_all(&mut self, app: &mut impl App) -> bool {
        let Some((view, kind)) = read_view(app) else {
            return false;
        };
        // `coordinateSystem` is not needed: everything the engine writes is
        // relative to the camera or to `views.front`.
        let front = match app.get("views.front") {
            Some(Value::Matrix(m)) => Pose::from_matrix(&m).map_or(Rot::IDENTITY, |p| p.rot),
            _ => Rot::IDENTITY,
        };
        self.scene = Some(Scene {
            view,
            kind,
            front,
            target: read_point(app, "view.target"),
            selection: read_selection(app),
            model: read_box(app, "model.extents"),
        });
        true
    }

    /// Starts a motion (0x180067400) for the cap or for a command. False if
    /// the app has no view.
    fn begin(&mut self, app: &mut impl App, cap: bool) -> bool {
        if !self.moving {
            let first = self.scene.is_none();
            if !self.refresh(app) {
                return false;
            }
            if first || self.pivot.is_none() {
                self.choose_pivot(app);
            }
            app.set("hit.selectionOnly", Value::Bool(false));
            self.moving = true;
            self.last_frame = None;
            app.set("motion", Value::Bool(true));
        } else if cap {
            return true;
        }
        let flat = self.scene.is_some_and(|s| s.kind == Kind::Flat);
        show_pivot(app, cap && !flat);
        true
    }

    /// Ends the motion unless something still moves.
    fn idle(&mut self, app: &mut impl App) {
        if self.resting() && self.animation.is_none() && self.zoom.is_none() {
            self.end(app);
        }
    }

    /// Ends a motion (0x180067c70) and chooses the next one's pivot.
    fn end(&mut self, app: &mut impl App) {
        if !self.moving {
            return;
        }
        self.moving = false;
        show_pivot(app, false);
        app.set("motion", Value::Bool(false));
        let selection = read_selection(app);
        let model = read_box(app, "model.extents");
        let pose = read_pose(app);
        if let Some(s) = &mut self.scene {
            s.selection = selection;
            s.model = model;
            s.view.pose = pose.unwrap_or(s.view.pose);
        }
        self.choose_pivot(app);
    }

    /// Picks the point to rotate about (0x180084b40) and tells the app.
    fn choose_pivot(&mut self, app: &mut impl App) {
        let Some(scene) = self.scene else {
            return;
        };
        if !(self.user_pivot && self.pivot.is_some()) {
            let Some(volume) = scene.volume() else {
                return;
            };
            let auto = self.auto_pivot(app, &scene.view, &volume);
            self.pivot = Some(auto.unwrap_or_else(|| volume.center()));
        }
        if let Some(p) = self.pivot {
            app.set("pivot.position", Value::Point(p));
        }
    }

    /// The point the user looks at, if the volume is larger than the view
    /// (0x180083ec0). `None` means the volume's centre.
    fn auto_pivot(&self, app: &mut impl App, v: &ViewState, volume: &Aabb) -> Option<Vec3> {
        let tolerance = norm(volume.size()) / 100.0;
        let old = || self.pivot.filter(|p| volume.contains(*p, tolerance));
        let mut b = volume.in_camera(v.pose);
        let mut eye = v.pose.pos;
        let mut lens = v.lens;
        if !lens.perspective && b.max[2] > 0.0 {
            // Orthographic views reach behind the eye; step back from the
            // volume.
            let back = b.max[2] + 1e-5 + lens.near.max(0.0);
            eye = add(eye, scale(v.pose.rot.0[2], back));
            b.min[2] -= back;
            b.max[2] -= back;
            lens.near = 0.0;
            lens.far += back;
        }
        if b.min[2] >= 1e-5 {
            return old();
        }
        let size = b.size();
        let (w, h) = (size[0] / lens.width(), size[1] / lens.height());
        let seen = if lens.perspective {
            b.center()[2].abs() / (size[2] / 2.0 + lens.near * w.max(h))
        } else {
            1.0 / w.max(h)
        };
        if seen > 1.0 {
            return None;
        }
        let half = 0.5 / HIT_VIEW.sqrt();
        let part = Lens {
            left: -lens.width() * half,
            right: lens.width() * half,
            bottom: -lens.height() * half,
            top: lens.height() * half,
            ..lens
        };
        if meets(&part, &b) {
            let direction = scale(v.pose.rot.0[2], -1.0);
            if let Some(hit) = hit(app, part.width(), direction, eye) {
                if volume.contains(hit, tolerance) {
                    return Some(hit);
                }
            }
        }
        old()
    }

    /// What a zoom button zooms towards.
    fn zoom_point(&self, app: &mut impl App) -> Option<Vec3> {
        let s = self.scene?;
        let volume = s.volume()?;
        let Some(pointer) = read_point(app, "pointer.position") else {
            return Some(volume.center());
        };
        let ViewState { pose, lens } = s.view;
        if !lens.perspective {
            return Some(pointer);
        }
        let to = sub(pointer, pose.pos);
        let direction = scale(to, 1.0 / norm(to).max(f64::MIN_POSITIVE));
        // As much as the stock library asks for (0.0008 of a view 0.08 wide).
        let aperture = lens.width() / 100.0;
        hit(app, aperture, direction, pose.pos)
            .filter(|p| volume.contains(*p, SAME))
            .or_else(|| enter(&volume, pose.pos, direction))
            .or_else(|| Some(volume.center()))
    }
}

/// Moves the camera, without turning it, until a volume fills the view
/// (0x18008e030).
fn fit(v: ViewState, volume: &Aabb) -> ViewState {
    const MARGIN: f64 = 1.2;
    let ViewState { mut pose, mut lens } = v;
    let b = volume.in_camera(pose);
    let (c, size) = (b.center(), b.size());
    let z = if lens.perspective {
        let part = (size[0] / lens.width()).max(size[1] / lens.height());
        if norm(size) <= 1e-5 {
            0.0
        } else {
            c[2] + lens.near * part + size[2] / 2.0
        }
    } else {
        let aspect = lens.width() / lens.height();
        let half = size[0].max(size[1] * aspect) * MARGIN / 2.0;
        if half > 1e-5 {
            lens.left = -half;
            lens.right = half;
            lens.bottom = -half / aspect;
            lens.top = half / aspect;
        }
        (c[2] + size[2] * MARGIN / 2.0).max(0.0)
    };
    pose.pos = pose.to_world([c[0], c[1], z]);
    ViewState { pose, lens }
}

/// Whether a box in camera coordinates and a view volume overlap: no face
/// of either separates them (0x18006a770).
fn meets(view: &Lens, b: &Aabb) -> bool {
    // How wide the view is at a depth, in units of the near face.
    let spread = |z: f64| if view.perspective { z / view.near } else { 1.0 };
    let corners: [Vec3; 8] = std::array::from_fn(|i| {
        let z = if i & 4 == 0 { view.near } else { view.far };
        let x = if i & 1 == 0 { view.left } else { view.right };
        let y = if i & 2 == 0 { view.bottom } else { view.top };
        [x * spread(z), y * spread(z), -z]
    });
    // How far a point is inside each face of the view.
    let inside = |c: Vec3| {
        let s = spread(-c[2]);
        [
            c[0] - view.left * s,
            view.right * s - c[0],
            c[1] - view.bottom * s,
            view.top * s - c[1],
            -c[2] - view.near,
            view.far + c[2],
        ]
    };
    let points = b.corners().map(inside);
    (0..6).all(|i| points.iter().any(|p| p[i] >= -SAME))
        && (0..3).all(|i| {
            corners.iter().any(|c| c[i] >= b.min[i] - SAME)
                && corners.iter().any(|c| c[i] <= b.max[i] + SAME)
        })
}

/// Where a ray enters a box.
fn enter(b: &Aabb, eye: Vec3, direction: Vec3) -> Option<Vec3> {
    let (mut near, mut far) = (0.0f64, f64::INFINITY);
    for i in 0..3 {
        if direction[i] == 0.0 {
            if eye[i] < b.min[i] || eye[i] > b.max[i] {
                return None;
            }
            continue;
        }
        let p = (b.min[i] - eye[i]) / direction[i];
        let q = (b.max[i] - eye[i]) / direction[i];
        near = near.max(p.min(q));
        far = far.min(p.max(q));
    }
    (near <= far).then(|| add(eye, scale(direction, near)))
}

fn show_pivot(app: &mut impl App, show: bool) {
    app.set("pivot.visible", Value::Bool(show));
}

/// Asks the app what a ray meets.
fn hit(app: &mut impl App, aperture: f64, direction: Vec3, eye: Vec3) -> Option<Vec3> {
    app.set("hit.aperture", Value::Double(aperture));
    app.set("hit.direction", Value::Vector(direction));
    app.set("hit.lookfrom", Value::Point(eye));
    read_point(app, "hit.lookat")
}

/// Writes the parts of a view that changed. `always` writes the pose even
/// if it did not, as the stock library does in animations.
fn write_view(app: &mut impl App, s: &mut Scene, v: ViewState, always: bool) {
    let extents = v.lens.to_extents();
    let m = v.pose.matrix();
    if !extents.iter().chain(&m).all(|x| x.is_finite()) {
        return;
    }
    let old = s.view;
    s.view = v;
    if !v.lens.perspective && !same(&extents, &old.lens.to_extents()) {
        app.set("view.extents", Value::Box(extents));
    }
    if always || !same(&m, &old.pose.matrix()) {
        app.set("view.affine", Value::Matrix(m));
    }
}

fn same(a: &[f64], b: &[f64]) -> bool {
    a.iter()
        .zip(b)
        .all(|(a, b)| (a - b).abs() <= SAME * a.abs().max(b.abs()))
}

fn read_pose(app: &mut impl App) -> Option<Pose> {
    match app.get("view.affine") {
        Some(Value::Matrix(m)) => Pose::from_matrix(&m),
        _ => None,
    }
}

fn read_point(app: &mut impl App, name: &'static str) -> Option<Vec3> {
    match app.get(name) {
        Some(Value::Point(p)) if p.iter().all(|x| x.is_finite()) => Some(p),
        _ => None,
    }
}

fn read_bool(app: &mut impl App, name: &'static str) -> Option<bool> {
    match app.get(name) {
        Some(Value::Bool(b)) => Some(b),
        _ => None,
    }
}

fn read_box(app: &mut impl App, name: &'static str) -> Option<Aabb> {
    match app.get(name) {
        Some(Value::Box(b)) => Aabb::new(&b),
        _ => None,
    }
}

fn read_selection(app: &mut impl App) -> Option<Aabb> {
    if read_bool(app, "selection.empty") == Some(false) {
        read_box(app, "selection.extents")
    } else {
        None
    }
}

/// The camera and what may be done with it.
fn read_view(app: &mut impl App) -> Option<(ViewState, Kind)> {
    let pose = read_pose(app)?;
    let (lens, kind) = if read_bool(app, "view.perspective") == Some(true) {
        let lens = match app.get("view.frustum") {
            Some(Value::Frustum(f)) => Lens::frustum(f),
            _ => Lens::default_frustum(),
        };
        (lens, Kind::Perspective)
    } else {
        let Some(Value::Box(b)) = app.get("view.extents") else {
            return None;
        };
        let facing = match app.get("view.constructionPlane") {
            Some(Value::Plane([a, b, c, _])) => dot(pose.rot.0[2], [a, b, c]).abs() >= 0.999_999_99,
            _ => false,
        };
        let rotatable = read_bool(app, "view.rotatable") != Some(false);
        let kind = if facing || !rotatable {
            Kind::Flat
        } else {
            Kind::Free
        };
        (Lens::extents(b), kind)
    };
    lens.valid().then_some((ViewState { pose, lens }, kind))
}
