//! The engine's state machine.

use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI};
use std::time::{Duration, Instant};

use crate::math::{Aabb, Pose, Rot, Vec3, add, cross, dot, lerp, norm, scale, sub};
use crate::settings::{MotionModel, PivotVisibility, Settings};
use crate::{App, Value};

/// Radians per count and second, if the camera turns about itself. Half of
/// it about the axis it looks along.
const EYE_TURN: f64 = std::f64::consts::PI / 400.0;
/// Metres per count and second then: sideways, up, ahead.
const EYE_SPEED: Vec3 = [28.0 / 375.0, 14.0 / 375.0, 35.0 / 375.0];
/// How high above the floor someone who walks has their eyes, in metres, and
/// how fast they get there: metres per frame.
const EYE_HEIGHT: f64 = 1.5;
const EYE_STEP: f64 = 1.66 / 18.0;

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
    /// Orthographic, looking straight at the construction plane: the cap
    /// does not rotate it, commands do.
    Flat,
    /// Orthographic, not to be rotated at all.
    Fixed,
}

impl Kind {
    /// The cap may rotate the view.
    fn turns(self) -> bool {
        matches!(self, Kind::Perspective | Kind::Free)
    }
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
    rotatable: bool,
    /// The construction plane's normal.
    plane: Option<Vec3>,
    target: Option<Vec3>,
    /// The app lets the target be set: it goes with the camera, this far
    /// ahead of it. Otherwise the camera orbits it.
    carried: Option<f64>,
    front: Rot,
    model: Option<Aabb>,
    selection: Option<Aabb>,
}

impl Scene {
    fn kind(&self, settings: &Settings) -> Kind {
        if self.view.lens.perspective {
            Kind::Perspective
        } else if !self.rotatable {
            Kind::Fixed
        } else if settings.lock_plane && self.faces_plane() {
            Kind::Flat
        } else {
            Kind::Free
        }
    }

    /// Whether there is a pivot to show while the cap moves.
    fn shows_pivot(&self, settings: &Settings) -> bool {
        if self.view.lens.perspective {
            !settings.model.at_the_eye()
        } else {
            !self.faces_plane()
        }
    }

    /// What `MoveObjects` and `SelectionFollower` are about.
    fn followed(&self, settings: &Settings) -> Option<Aabb> {
        self.selection
            .filter(|_| settings.move_objects || settings.selection_pivot)
    }

    /// The camera turned back so that its x axis is horizontal.
    fn level(&self, rot: &Rot) -> Rot {
        let up = self.front.0[1];
        let [x, _, z] = rot.0;
        let flat = sub(x, scale(up, dot(x, up)));
        let y = cross(z, flat);
        if norm(flat) < 1e-9 || norm(y) < 1e-9 {
            return *rot;
        }
        let flat = scale(flat, 1.0 / norm(flat));
        let y = cross(z, flat);
        let y = scale(y, 1.0 / norm(y));
        Rot([flat, y, cross(flat, y)])
    }

    fn faces_plane(&self) -> bool {
        let z = self.view.pose.rot.0[2];
        self.plane.is_some_and(|n| dot(z, n).abs() >= 0.999_999_99)
    }

    /// How far ahead of a camera the target is.
    fn target_depth(&self, pose: &Pose) -> Option<f64> {
        self.target.map(|t| -pose.to_camera(t)[2])
    }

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
    /// The rotation goes about this point: the pivot.
    center: Vec3,
    axis: Vec3,
    angle: f64,
    time: f64,
    /// Quarter turns leave the lens to the cap.
    zooms: bool,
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
            zooms: to.lens != from.lens,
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
        self.time > Self::TOTAL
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
            scale(at, -grow)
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
    settings: Settings,
    /// Where the selection is, while the cap moves it (`MoveObjects`).
    object: Option<Pose>,
    /// `model.unitsToMeters`, read when it matters.
    meters: f64,
    scene: Option<Scene>,
    pivot: Option<Vec3>,
    /// The pivot was chosen by the user or the app.
    user_pivot: bool,
    /// How far ahead of the camera the point is that the cap turns it about,
    /// once the app's `view.target` has taken over from the pivot.
    focus: Option<f64>,
    /// What the app answered to the last hit test.
    hit: Option<Vec3>,
    /// Cap motion in the SiApp frame: tx ty tz rx ry rz.
    motion: [f64; 6],
    /// Since when the cap rests.
    rest: Option<Instant>,
    /// A frame was sent since then.
    rest_sent: bool,
    /// The cap took part in this motion.
    cap: bool,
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

    /// The settings in force.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Changes the settings and what depends on them.
    pub fn set_settings(&mut self, app: &mut impl App, settings: Settings) {
        let old = std::mem::replace(&mut self.settings, settings);
        if old == settings {
            return;
        }
        if settings.suspended {
            self.motion = [0.0; 6];
        }
        self.focus = None;
        if self.moving {
            self.object = self.grasp(app);
            self.read_units(app);
        }
        if self.refresh(app) && !self.user_pivot {
            self.choose_pivot(app);
        }
        self.show_pivot(app, self.moving && self.cap);
    }

    /// Whether the pivot was given by the app.
    pub fn user_pivot(&self) -> bool {
        self.user_pivot
    }

    /// New cap motion, in counts of the SiApp frame.
    pub fn motion(&mut self, app: &mut impl App, motion: [i32; 6], now: Instant) {
        if self.settings.suspended && motion != [0; 6] {
            return;
        }
        self.motion = motion.map(f64::from);
        if self.resting() {
            self.rest.get_or_insert(now);
            return;
        }
        self.rest = None;
        self.rest_sent = false;
        self.begin(app);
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
            if !self.moving {
                self.refresh_for_motion(app);
            }
            self.saved[i as usize] = self.scene.map(|s| s.view);
            return;
        }
        let zooms = matches!(function, 0x2A..=0x31);
        if zooms {
            if !self.moving && !self.refresh_for_motion(app) {
                return;
            }
            self.hit = None;
            self.want_hit(app);
            // Without a pointer these buttons do nothing.
            let Some(at) = self.zoom_point(app, function) else {
                return;
            };
            self.start(app, false, true);
            self.zoom = Some(Zoom {
                function,
                out: matches!(function, 0x2A | 0x2C | 0x2E | 0x31),
                since: now,
                step: None,
                at,
            });
            return;
        }
        let mut told = false;
        if function == v3dcmd::FIT && read_selection(app).is_none() {
            app.set("hit.selectionOnly", Value::Bool(false));
            told = true;
        }
        if !self.moving && !self.refresh_for_motion(app) {
            return;
        }
        self.start(app, false, told);
        if let Some(s) = self.scene {
            if let Some(to) = self.goal(&s, function) {
                let center = self.pivot.unwrap_or(s.view.pose.pos);
                self.zoom = None;
                let mut animation = Animation::new(s.view, to, center);
                if same(&to.pose.matrix(), &s.view.pose.matrix()) && to.lens == s.view.lens {
                    // Nothing to do: over with the next frame.
                    app.set("view.affine", Value::Matrix(to.pose.matrix()));
                    animation.time = Animation::TOTAL;
                }
                self.animation = Some(animation);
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
            if s.kind(&self.settings) == Kind::Fixed {
                return Some(s.view);
            }
            let r = Rot::about(pose.rot.apply(axis), angle);
            return Some(ViewState {
                pose: pose.rotated(&r, self.pivot?),
                lens,
            });
        }
        let volume = s.volume()?;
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
        let rot = local
            .filter(|_| s.kind(&self.settings) != Kind::Fixed)
            .map_or(pose.rot, |l| s.front.after(&l));
        // With a target the camera stays that far from it.
        let depth = s.target_depth(&pose).unwrap_or(0.0);
        let ahead = add(pose.pos, scale(pose.rot.0[2], -depth));
        let pos = add(ahead, scale(rot.0[2], depth));
        let turned = ViewState {
            pose: Pose { rot, pos },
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
                if self.scene.is_none() && self.refresh_all(app) {
                    // The stock library tells the app 0, 0, 0 here, which
                    // would undo what the app just set.
                    self.user_pivot = true;
                    self.pivot = Some(*p);
                    self.choose_pivot(app);
                }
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
        let resting = self.resting();
        let over =
            resting && self.rest_sent && self.rest.is_none_or(|t| now.duration_since(t) >= REST);
        if over && self.animation.is_none() && self.zoom.is_none() {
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
            let v = ViewState {
                lens: if a.zooms { v.lens } else { scene.view.lens },
                ..v
            };
            let force = if a.zooms { Force::All } else { Force::Pose };
            write_view(app, &mut scene, v, force, None);
            self.focus = self.focus.and(scene.target_depth(&v.pose));
        } else if let Some(v) = self
            .zoom
            .as_mut()
            .and_then(|z| z.advance(scene.view, step, now))
        {
            write_view(app, &mut scene, v, Force::Pose, None);
        }
        if ended {
            self.animation = None;
            if !self.resting() {
                self.show_pivot(app, true);
            }
        }
        if !resting && self.object.is_some() {
            self.carry(app, &scene, step.min(MAX_STEP));
        } else if resting {
            if let Some(v) = self.stand(app, scene.view) {
                write_view(app, &mut scene, v, Force::Nothing, None);
            }
        } else {
            if let Some(v) = self.moved(&scene, step.min(MAX_STEP)) {
                let v = self.stand(app, v).unwrap_or(v);
                // The target takes over once the camera has moved.
                let taken = scene
                    .target
                    .filter(|_| scene.carried.is_none() && !self.at_the_eye(&scene))
                    .filter(|_| self.focus.is_none() && v.pose.pos != scene.view.pose.pos);
                if taken.is_some() {
                    self.focus = scene.target_depth(&v.pose);
                }
                write_view(app, &mut scene, v, Force::Nothing, taken);
            }
        }
        self.scene = Some(scene);
        app.set("transaction", Value::Long(0));
        if over && self.cap {
            // The cap is done, an animation is not.
            self.cap = false;
            self.show_pivot(app, false);
        }
        if ended {
            self.idle(app);
        }
    }

    fn resting(&self) -> bool {
        self.motion == [0.0; 6]
    }

    fn show_pivot(&self, app: &mut impl App, moving: bool) {
        let show = match self.settings.pivot {
            PivotVisibility::Hidden => false,
            PivotVisibility::Shown => true,
            PivotVisibility::Moving => moving,
        };
        let any = self.scene.is_some_and(|s| s.shows_pivot(&self.settings));
        app.set("pivot.visible", Value::Bool(show && any));
    }

    /// Whether the cap moves the camera about itself.
    fn at_the_eye(&self, s: &Scene) -> bool {
        s.view.lens.perspective && self.settings.model.at_the_eye()
    }

    fn read_units(&mut self, app: &mut impl App) {
        self.meters = 1.0;
        if self.scene.is_some_and(|s| self.at_the_eye(&s)) {
            if let Some(Value::Double(m)) = app.get("model.unitsToMeters") {
                if m.is_finite() && m > 0.0 {
                    self.meters = m;
                }
            }
        }
    }

    /// The selection's position, if the cap is to move it.
    fn grasp(&self, app: &mut impl App) -> Option<Pose> {
        self.scene
            .filter(|s| self.settings.move_objects && s.selection.is_some())?;
        match app.get("selection.affine") {
            Some(Value::Matrix(m)) => Pose::from_matrix(&m),
            _ => None,
        }
    }

    /// Moves the selection with the cap.
    fn carry(&mut self, app: &mut impl App, s: &Scene, dt: f64) {
        let (Some(object), Some(pivot)) = (self.object, self.pivot) else {
            return;
        };
        let [tx, ty, tz, rx, ry, rz] = self.motion.map(|m| m * RATE * dt);
        let ViewState { pose, lens } = s.view;
        let mut moved = object;
        let angle = norm([rx, ry, rz]);
        if s.kind(&self.settings).turns() && angle > MIN_ANGLE {
            let axis = pose.rot.apply(scale([rx, ry, -rz], 1.0 / angle));
            moved = moved.rotated(&Rot::about(axis, angle), pivot);
        }
        let (half, depth) = if lens.perspective {
            let distance = norm(sub(pose.pos, pivot));
            (distance * lens.height() / (2.0 * lens.near), distance)
        } else {
            (lens.width() / 2.0, lens.width() / 2.0)
        };
        let offset = pose.rot.apply([tx * half, ty * half, -tz * depth]);
        moved.pos = add(moved.pos, offset);
        let m = moved.matrix();
        if dt <= 0.0 || !m.iter().all(|x| x.is_finite()) {
            return;
        }
        let pivot = add(pivot, offset);
        (self.object, self.pivot) = (Some(moved), Some(pivot));
        app.set("selection.affine", Value::Matrix(m));
        app.set("pivot.position", Value::Point(pivot));
    }

    /// The camera after `dt` of a cap motion about itself.
    fn flown(&self, s: &Scene, dt: f64) -> ViewState {
        let model = self.settings.model;
        let ViewState { mut pose, lens } = s.view;
        let [tx, ty, tz, rx, ry, rz] = self.motion.map(|m| m * dt);
        let [rx, ry, rz] = [rx * EYE_TURN, ry * EYE_TURN, -rz * EYE_TURN / 2.0];
        let turn = if model.level() {
            // About the vertical and two horizontal axes.
            let up = s.front.0[1];
            let x = s.level(&pose.rot).0[0];
            Rot([x, up, cross(x, up)]).apply([rx, ry, rz])
        } else {
            pose.rot.apply([rx, ry, rz])
        };
        let angle = norm(turn);
        if angle > MIN_ANGLE {
            pose.rot = Rot::about(scale(turn, 1.0 / angle), angle).after(&pose.rot);
        }
        if model.level() || (self.settings.lock_horizon && angle > MIN_ANGLE) {
            pose.rot = s.level(&pose.rot);
        }
        let frame = if model.level() {
            let (x, up) = (pose.rot.0[0], s.front.0[1]);
            Rot([x, up, cross(x, up)])
        } else {
            pose.rot
        };
        let ty = if model == MotionModel::Walk { 0.0 } else { ty };
        let way = [tx * EYE_SPEED[0], ty * EYE_SPEED[1], -tz * EYE_SPEED[2]];
        pose.pos = add(pose.pos, scale(frame.apply(way), 1.0 / self.meters));
        ViewState { pose, lens }
    }

    /// The camera one frame closer to eye level above the floor, for
    /// [`MotionModel::Walk`].
    fn stand(&self, app: &mut impl App, mut v: ViewState) -> Option<ViewState> {
        let busy = self.animation.is_some() || self.zoom.is_some();
        if !v.lens.perspective || self.settings.model != MotionModel::Walk || !self.cap || busy {
            return None;
        }
        let Some(Value::Plane([a, b, c, d])) = app.get("model.floorPlane") else {
            return None;
        };
        let (n, length) = ([a, b, c], norm([a, b, c]));
        if !(length > 0.0 && length.is_finite() && d.is_finite()) {
            return None;
        }
        let height = (dot(n, v.pose.pos) + d) / length;
        let missing = EYE_HEIGHT / self.meters - height;
        let step = EYE_STEP / self.meters;
        let by = if missing.abs() < 2.0 * step {
            missing
        } else {
            step.copysign(missing)
        };
        v.pose.pos = add(v.pose.pos, scale(n, by / length));
        Some(v)
    }

    /// The camera after `dt` of the current cap motion (0x180053c20). In
    /// [`MotionModel::Examine`] the scene follows the cap, in the others the
    /// camera does.
    fn moved(&mut self, s: &Scene, dt: f64) -> Option<ViewState> {
        let pivot = self.pivot?;
        s.volume()?;
        if dt <= 0.0 {
            return None;
        }
        if self.at_the_eye(s) {
            return Some(self.flown(s, dt));
        }
        let rate = match self.settings.model {
            MotionModel::Examine => RATE,
            _ => -RATE,
        };
        let [tx, ty, tz, rx, ry, rz] = self.motion.map(|m| m * rate * dt);
        let level = |rot: Rot| match self.settings.lock_horizon {
            true => s.level(&rot),
            false => rot,
        };
        let ViewState { mut pose, mut lens } = s.view;
        let angle = norm([rx, ry, rz]);
        if let Some(depth) = self.focus {
            // Like a camera on an orbit (0x180052870): it turns about the
            // point it looks at and does not pan.
            let axis = pose.rot.0[2];
            let at = add(pose.pos, scale(axis, -depth));
            if s.kind(&self.settings).turns() && angle > MIN_ANGLE {
                let about = pose.rot.apply(scale([rx, ry, -rz], 1.0 / angle));
                pose.rot = level(Rot::about(about, -angle).after(&pose.rot));
            }
            let mut distance = depth;
            if lens.perspective {
                distance += (tz * depth).max(lens.near - depth);
            } else {
                lens = lens.scaled(tz.exp());
            }
            pose.pos = add(at, scale(pose.rot.0[2], distance));
            self.focus = Some(distance);
            return Some(ViewState { pose, lens });
        }
        if s.kind(&self.settings).turns() && angle > MIN_ANGLE {
            // The cap's z axis points into the screen, the camera's out of it.
            let axis = pose.rot.apply(scale([rx, ry, -rz], 1.0 / angle));
            let turn = Rot::about(axis, -angle);
            let turn = match self.settings.lock_horizon {
                true => level(turn.after(&pose.rot)).after(&pose.rot.inverse()),
                false => turn,
            };
            pose = pose.rotated(&turn, pivot);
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
        let Some((view, rotatable, plane)) = read_view(app) else {
            return false;
        };
        let target = read_point(app, "view.target");
        self.scene = Some(Scene {
            view,
            rotatable,
            plane,
            target,
            carried: carried(app, &view.pose, target),
            selection: read_selection(app),
            // Kept while nothing says it changed, as the stock library does.
            model: old.model.or_else(|| read_box(app, "model.extents")),
            ..old
        });
        true
    }

    fn refresh_all(&mut self, app: &mut impl App) -> bool {
        let Some((view, rotatable, plane)) = read_view(app) else {
            return false;
        };
        // `coordinateSystem` is not needed: everything the engine writes is
        // relative to the camera or to `views.front`.
        let front = match app.get("views.front") {
            Some(Value::Matrix(m)) => Pose::from_matrix(&m).map_or(Rot::IDENTITY, |p| p.rot),
            _ => Rot::IDENTITY,
        };
        let target = read_point(app, "view.target");
        self.scene = Some(Scene {
            view,
            rotatable,
            plane,
            front,
            target,
            carried: carried(app, &view.pose, target),
            selection: read_selection(app),
            model: read_box(app, "model.extents"),
        });
        true
    }

    /// Starts a motion (0x180067400) for the cap or for a command. False if
    /// the app has no view.
    fn begin(&mut self, app: &mut impl App) -> bool {
        if !self.moving && !self.refresh_for_motion(app) {
            return false;
        }
        self.start(app, true, false);
        true
    }

    fn refresh_for_motion(&mut self, app: &mut impl App) -> bool {
        let first = self.scene.is_none();
        if !self.refresh(app) {
            return false;
        }
        let followed = self.scene.and_then(|s| s.followed(&self.settings));
        if first || self.pivot.is_none() || followed.is_some() {
            self.choose_pivot(app);
        }
        self.object = self.grasp(app);
        self.read_units(app);
        true
    }

    /// Tells the app that a motion starts, unless one is under way. `told`:
    /// it need not hear about `hit.selectionOnly`.
    fn start(&mut self, app: &mut impl App, cap: bool, told: bool) {
        self.cap |= cap;
        if self.moving {
            return;
        }
        if self.hit.is_none() && !told {
            let selected = self.scene.is_some_and(|s| s.selection.is_some());
            let only = self.settings.selection_pivot && selected;
            app.set("hit.selectionOnly", Value::Bool(only));
        }
        self.moving = true;
        self.last_frame = None;
        app.set("motion", Value::Bool(true));
        self.show_pivot(app, cap);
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
        self.cap = false;
        self.focus = None;
        self.object = None;
        self.show_pivot(app, false);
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
        self.hit = None;
        if !(self.user_pivot && self.pivot.is_some()) {
            if let Some(selection) = scene.followed(&self.settings) {
                let p = selection.center();
                self.pivot = Some(p);
                app.set("pivot.position", Value::Point(p));
                return;
            }
            let Some(volume) = scene.model else {
                return;
            };
            let auto = if self.settings.auto_pivot {
                self.auto_pivot(app, &scene.view, &volume)
            } else {
                None
            };
            self.pivot = Some(auto.unwrap_or_else(|| volume.center()));
        }
        self.want_hit(app);
        if let Some(p) = self.pivot {
            app.set("pivot.position", Value::Point(p));
        }
    }

    /// Perspective views want a hit in any case, though nothing the default
    /// settings do depends on it.
    fn want_hit(&mut self, app: &mut impl App) {
        let Some(s) = self
            .scene
            .filter(|s| s.view.lens.perspective && self.hit.is_none())
        else {
            return;
        };
        let ViewState { pose, lens } = s.view;
        if s.model.is_some_and(|m| m.in_camera(pose).min[2] < 1e-5) {
            let aperture = lens.width() / HIT_VIEW.sqrt();
            let direction = scale(pose.rot.0[2], -1.0);
            self.hit = hit(app, aperture, direction, pose.pos);
        }
    }

    /// The point the user looks at, if the volume is larger than the view
    /// (0x180083ec0). `None` means the volume's centre.
    fn auto_pivot(&mut self, app: &mut impl App, v: &ViewState, volume: &Aabb) -> Option<Vec3> {
        let tolerance = norm(volume.size()) / 100.0;
        let old = self.pivot.filter(|p| volume.contains(*p, tolerance));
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
            return old;
        }
        let size = b.size();
        let (w, h) = (size[0] / lens.width(), size[1] / lens.height());
        let seen = if lens.perspective {
            b.center()[2].abs() / (size[2] / 2.0 + lens.near * w.max(h))
        } else {
            1.0 / w.max(h)
        };
        // A view just fitted is at 1.
        if seen > 1.0 + 1e-9 {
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
            let hit = hit(app, part.width(), direction, eye);
            self.hit = hit;
            if let Some(hit) = hit {
                if volume.contains(hit, tolerance) {
                    return Some(hit);
                }
            }
        }
        old
    }

    /// What a zoom button zooms towards.
    fn zoom_point(&self, app: &mut impl App, function: u32) -> Option<Vec3> {
        let s = self.scene?;
        let volume = s.model?;
        let pointer = read_point(app, "pointer.position")?;
        let ViewState { pose, lens } = s.view;
        let straight = matches!(function, 0x2C | 0x2D | 0x31);
        if !lens.perspective {
            return Some(if straight { pose.pos } else { pointer });
        }
        let to = sub(pointer, pose.pos);
        let direction = scale(to, 1.0 / norm(to).max(f64::MIN_POSITIVE));
        // As much as the stock library asks for (0.0008 of a view 0.08 wide).
        let aperture = lens.width() / 100.0;
        let ahead = |z: f64| pose.to_world([0.0, 0.0, z]);
        let b = volume.in_camera(pose);
        // From inside, half as far as the volume reaches.
        let front = ahead(if b.max[2] < 0.0 {
            b.max[2]
        } else {
            b.min[2].min(0.0) / 2.0
        });
        if straight {
            // Straight ahead, whatever the pointer is at.
            let hit = self.hit.filter(|p| volume.contains(*p, SAME));
            return Some(hit.map_or(front, |p| ahead(pose.to_camera(p)[2])));
        }
        if !crosses(&volume, pose.pos, direction) {
            return Some(front);
        }
        let hit = hit(app, aperture, direction, pose.pos);
        if hit.is_none() {
            app.set(
                "hit.aperture",
                Value::Double(lens.width() / HIT_VIEW.sqrt()),
            );
        }
        // Else as far as the volume's front.
        Some(hit.filter(|p| volume.contains(*p, SAME)).unwrap_or(front))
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

/// Whether a ray meets a box.
fn crosses(b: &Aabb, eye: Vec3, direction: Vec3) -> bool {
    let (mut near, mut far) = (0.0f64, f64::INFINITY);
    for i in 0..3 {
        if direction[i] == 0.0 {
            if eye[i] < b.min[i] || eye[i] > b.max[i] {
                return false;
            }
            continue;
        }
        let p = (b.min[i] - eye[i]) / direction[i];
        let q = (b.max[i] - eye[i]) / direction[i];
        near = near.max(p.min(q));
        far = far.min(p.max(q));
    }
    near <= far
}

/// Asks the app what a ray meets.
fn hit(app: &mut impl App, aperture: f64, direction: Vec3, eye: Vec3) -> Option<Vec3> {
    app.set("hit.aperture", Value::Double(aperture));
    app.set("hit.direction", Value::Vector(direction));
    app.set("hit.lookfrom", Value::Point(eye));
    read_point(app, "hit.lookat")
}

/// What to write even if it did not change, as the stock library does in
/// animations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Force {
    Nothing,
    Pose,
    All,
}

/// Writes the parts of a view that changed, or are forced. A new `pivot`
/// goes between the two.
fn write_view(app: &mut impl App, s: &mut Scene, v: ViewState, force: Force, pivot: Option<Vec3>) {
    let extents = v.lens.to_extents();
    let m = v.pose.matrix();
    if !extents.iter().chain(&m).all(|x| x.is_finite()) {
        return;
    }
    let old = s.view;
    s.view = v;
    let zoomed = force == Force::All || !same(&extents, &old.lens.to_extents());
    if !v.lens.perspective && zoomed {
        app.set("view.extents", Value::Box(extents));
    }
    if let Some(p) = pivot {
        app.set("pivot.position", Value::Point(p));
    }
    if force != Force::Nothing || !same(&m, &old.pose.matrix()) {
        // The stock bridge does this for Onshape (onshape.wamp, t=83737).
        if let Some(depth) = s.carried {
            let target = v.pose.to_world([0.0, 0.0, -depth]);
            s.target = Some(target);
            app.set("view.target", Value::Point(target));
        }
        app.set("view.affine", Value::Matrix(m));
    }
}

/// How far ahead of the camera the target is, if it is to go along.
fn carried(app: &impl App, pose: &Pose, target: Option<Vec3>) -> Option<f64> {
    let depth = -pose.to_camera(target?)[2];
    (depth.is_finite() && app.settable("view.target")).then_some(depth)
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

/// The camera, whether it may be rotated, and the construction plane.
fn read_view(app: &mut impl App) -> Option<(ViewState, bool, Option<Vec3>)> {
    let pose = read_pose(app)?;
    let (lens, rotatable, plane) = if read_bool(app, "view.perspective") == Some(true) {
        let lens = match app.get("view.frustum") {
            Some(Value::Frustum(f)) => Lens::frustum(f),
            _ => Lens::default_frustum(),
        };
        (lens, true, None)
    } else {
        let Some(Value::Box(b)) = app.get("view.extents") else {
            return None;
        };
        let plane = match app.get("view.constructionPlane") {
            Some(Value::Plane([a, b, c, _])) => Some([a, b, c]),
            _ => None,
        };
        let rotatable = read_bool(app, "view.rotatable") != Some(false);
        (Lens::extents(b), rotatable, plane)
    };
    lens.valid()
        .then_some((ViewState { pose, lens }, rotatable, plane))
}
