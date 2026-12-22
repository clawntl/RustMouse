//! What the add-in asks SolidWorks for, and tells it. Names and arguments are
//! those of its type library, `sldworks.tlb` (docs/spec/solidworks.md).

use std::time::{Duration, Instant};

use windows::Win32::System::Variant::VARIANT;

use crate::math::{Bounds, Transform, Vec3, View, add, dot, mul, sub};
use crate::object::{Object, from_numbers, from_objects};

/// The kinds of documents (`swDocumentTypes_e`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// None is open, or another kind.
    Other,
    /// A part.
    Part,
    /// An assembly.
    Assembly,
    /// A drawing.
    Drawing,
}

impl Kind {
    /// The button bank for it: the stock add-in's names.
    pub fn bank(self) -> &'static str {
        match self {
            Self::Other => "Default",
            Self::Part => "swDocPART",
            Self::Assembly => "swDocASSEMBLY",
            Self::Drawing => "swDocDRAWING",
        }
    }
}

/// The open document.
#[derive(Debug, Clone)]
pub struct Document {
    /// `IModelDoc2`.
    pub object: Object,
    /// Its kind.
    pub kind: Kind,
}

/// Bodies of all kinds (`swAllBodies`).
const ALL_BODIES: i32 = -1;
/// `swRayPtsOptsTOPOLS | swRayPtsOptsUNBLOCK`, as the stock add-in (`0x57350`).
const RAY_OPTIONS: i32 = 10;
/// And its `Offset`.
const RAY_OFFSET: f64 = 0.001;
/// Longest search for what is in the middle of the window.
const SEARCH: Duration = Duration::from_millis(200);

/// The document in front.
pub fn document(app: &Object) -> Document {
    let object = app.object("ActiveDoc", Vec::new());
    let kind = match object.as_ref().and_then(|d| d.get::<i32>("GetType")) {
        Some(1) => Kind::Part,
        Some(2) => Kind::Assembly,
        Some(3) => Kind::Drawing,
        _ => Kind::Other,
    };
    match object {
        Some(object) => Document { object, kind },
        None => Document {
            object: app.clone(),
            kind: Kind::Other,
        },
    }
}

impl Document {
    /// Its view in front (`IModelView`).
    pub fn view(&self) -> Option<Object> {
        if self.kind == Kind::Other {
            return None;
        }
        self.object.object("ActiveView", Vec::new())
    }

    /// What tells it from others.
    pub fn title(&self) -> String {
        self.object.text("GetTitle").unwrap_or_default()
    }

    /// The box around the model.
    pub fn bounds(&self) -> Option<Bounds> {
        let numbers = match self.kind {
            Kind::Part => {
                let bodies = self.bodies();
                let all = bodies.iter().filter_map(|(_, b)| *b);
                if let Some(b) = all.reduce(Bounds::with) {
                    return Some(b);
                }
                self.object.numbers("GetPartBox", vec![true.into()])
            }
            Kind::Assembly => self.object.numbers("GetBox", vec![0.into()]),
            _ => None,
        }?;
        // SolidWorks gives zeros for an empty model.
        Bounds::from_array(&numbers).filter(|b| b.diagonal() > 0.0)
    }

    fn bodies(&self) -> Vec<(Object, Option<Bounds>)> {
        let args = vec![ALL_BODIES.into(), true.into()];
        with_boxes(self.object.objects("GetBodies2", args))
    }

    /// The nearest point of the model that a ray hits, and where it began to
    /// look: `from` is on the ray, at any depth.
    pub fn hit(&self, from: Vec3, direction: Vec3, radius: f64) -> Option<Vec3> {
        let bounds = self.bounds()?;
        // Begin in front of everything.
        let back = dot(sub(from, bounds.middle()), direction) + bounds.diagonal() + radius;
        let from = sub(from, mul(direction, back));
        let mut search = Search {
            document: &self.object,
            from,
            direction,
            radius,
            until: Instant::now() + SEARCH,
            best: None,
        };
        if self.kind == Kind::Part {
            search.bodies(self.bodies(), None);
        } else {
            let root = self
                .object
                .object("GetActiveConfiguration", Vec::new())?
                .object("GetRootComponent3", vec![true.into()])?;
            search.components(&root);
        }
        search.best.map(|(_, p)| p)
    }

    /// The component that can be moved: the only thing selected is it or in it.
    /// With the point at which it was picked.
    pub fn movable(&self) -> Option<(Object, Vec3)> {
        if self.kind != Kind::Assembly {
            return None;
        }
        let selection = self.object.object("SelectionManager", Vec::new())?;
        let count = selection.call("GetSelectedObjectCount2", vec![(-1).into()]);
        if i32::try_from(&count.ok()?).ok()? != 1 {
            return None;
        }
        let first = || vec![1.into(), (-1).into()];
        let mut component = selection.object("GetSelectedObjectsComponent4", first())?;
        // What is in a subassembly moves with it.
        for _ in 0..64 {
            match component.object("GetParent", Vec::new()) {
                Some(parent) if !parent.get("IsRoot").unwrap_or(false) => component = parent,
                _ => break,
            }
        }
        // Fully (3) or over (4) constrained: SolidWorks would not move it.
        let held = matches!(component.get::<i32>("GetConstrainedStatus"), Some(3 | 4));
        if held || component.get("IsFixed").unwrap_or(true) {
            return None;
        }
        let bounds = component.numbers("GetBox", vec![false.into(), false.into()]);
        let bounds = bounds.and_then(|b| Bounds::from_array(&b));
        let picked = selection.numbers("GetSelectionPoint2", first());
        let picked = picked.and_then(|p| <Vec3>::try_from(p.get(..3)?).ok());
        // Picked in the tree, there is no such point.
        let inside = |p: &Vec3| {
            bounds.is_none_or(|b| {
                let more = b.diagonal() * 0.01;
                (0..3).all(|i| p[i] >= b.0[i] - more && p[i] <= b.1[i] + more)
            })
        };
        let centre = picked
            .filter(inside)
            .or_else(|| bounds.map(|b| b.middle()))?;
        Some((component, centre))
    }
}

fn with_boxes(bodies: Vec<Object>) -> Vec<(Object, Option<Bounds>)> {
    let bounds = |b: &Object| Bounds::from_array(&b.numbers("GetBodyBox", Vec::new())?);
    let with = |b: Object| {
        let bounds = bounds(&b);
        (b, bounds)
    };
    bodies.into_iter().map(with).collect()
}

/// The search for the nearest point on a ray.
struct Search<'a> {
    document: &'a Object,
    from: Vec3,
    direction: Vec3,
    radius: f64,
    until: Instant,
    /// How far, and where.
    best: Option<(f64, Vec3)>,
}

impl Search<'_> {
    /// Whether something at least so far away can still be the nearest.
    fn nearer(&self, distance: f64) -> bool {
        self.best.is_none_or(|b| distance < b.0) && Instant::now() < self.until
    }

    /// Bodies, whose space `place` puts into the model's.
    fn bodies(&mut self, bodies: Vec<(Object, Option<Bounds>)>, place: Option<Transform>) {
        let (from, to) = match place {
            Some(t) => (
                t.point_back(self.from),
                t.point_back(add(self.from, self.direction)),
            ),
            None => (self.from, add(self.from, self.direction)),
        };
        let direction = sub(to, from);
        for (body, bounds) in bodies {
            let near = match bounds {
                Some(b) => b.hit(from, direction, self.radius),
                None => Some(0.0),
            };
            if !near.is_some_and(|n| self.nearer(n)) {
                continue;
            }
            let args = vec![
                from_objects(&[body]),
                from_numbers(&from),
                from_numbers(&direction),
                RAY_OPTIONS.into(),
                self.radius.into(),
                RAY_OFFSET.into(),
            ];
            let count = self.document.call("RayIntersections", args);
            let count = count.ok().and_then(|c| i32::try_from(&c).ok());
            let count = usize::try_from(count.unwrap_or(0)).unwrap_or(0);
            // For each: which body, ray and kind, then the point. Six numbers
            // (seen in SolidWorks 35.0), or nine where it adds the normal.
            let points = self
                .document
                .numbers("GetRayIntersectionsPoints", Vec::new());
            let points = points.filter(|_| count > 0).unwrap_or_default();
            let each = points.len() / count.max(1);
            if each < 6 {
                continue;
            }
            for hit in points.chunks_exact(each) {
                let p = [hit[3], hit[4], hit[5]];
                let p = place.map_or(p, |t| t.point(p));
                let distance = dot(sub(p, self.from), self.direction);
                if self.best.is_none_or(|b| distance < b.0) {
                    self.best = Some((distance, p));
                }
            }
        }
    }

    /// What is in an assembly, the nearest boxes first.
    fn components(&mut self, parent: &Object) {
        let mut found = Vec::new();
        for c in parent.objects("GetChildren", Vec::new()) {
            if Instant::now() > self.until {
                break;
            }
            // Shown, and loaded with its bodies.
            let shown = c.get::<i32>("Visible") == Some(1)
                && matches!(c.get::<i32>("GetSuppression2"), Some(2 | 3));
            if !shown {
                continue;
            }
            let bounds = c.numbers("GetBox", vec![false.into(), false.into()]);
            let near = match bounds.and_then(|b| Bounds::from_array(&b)) {
                Some(b) => b.hit(self.from, self.direction, self.radius),
                None => Some(0.0),
            };
            found.extend(near.map(|n| (n, c)));
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (near, c) in found {
            if !self.nearer(near) {
                break;
            }
            self.components(&c);
            let bodies = c.objects("GetBodies2", vec![ALL_BODIES.into()]);
            if !bodies.is_empty()
                && let Some(place) = transform(&c, "Transform2")
            {
                self.bodies(with_boxes(bodies), Some(place));
            }
        }
    }
}

fn transform(of: &Object, name: &str) -> Option<Transform> {
    let t = of.object(name, Vec::new())?;
    Transform::from_array(&t.numbers("ArrayData", Vec::new())?)
}

/// What an `IModelView` shows.
pub fn read(view: &Object) -> Option<View> {
    View::new(
        view.get("Scale2")?,
        &view.numbers("Orientation2", Vec::new())?,
        &view.numbers("Translation2", Vec::new())?,
        view.get("HasPerspective").unwrap_or(false),
    )
}

/// Changes what it shows, but does not draw it.
pub fn write(view: &Object, old: &View, new: &View) {
    if new.scale != old.scale {
        let _ = view.set("Scale2", new.scale);
    }
    if new.rot != old.rot || new.inner != old.inner {
        let _ = view.set("Orientation2", from_numbers(&new.orientation()));
    }
    // Changing the others may change this one.
    let _ = view.set("Translation2", from_numbers(&new.shift));
}

/// The window of a view.
#[derive(Debug, Clone, Copy)]
pub struct Window {
    /// Its handle.
    pub handle: isize,
    /// From the model to pixels of this window.
    pub pixels: Transform,
    /// The part of the screen nothing covers: left, top, right, bottom.
    pub visible: [f64; 4],
}

/// The window of a view.
pub fn window(view: &Object) -> Option<Window> {
    let handle: i64 = view
        .get("GetViewHWndx64")
        .or_else(|| view.get::<i32>("GetViewHWnd").map(i64::from))?;
    let visible = view.numbers("GetVisibleBox", Vec::new())?;
    Some(Window {
        handle: handle as isize,
        pixels: transform(view, "Transform")?,
        visible: visible.get(..4)?.try_into().ok()?,
    })
}

/// The size of a drawing's sheet, in metres.
pub fn sheet(document: &Document) -> Option<[f64; 2]> {
    let sheet = document.object.object("GetCurrentSheet", Vec::new())?;
    // Paper, template, the scale's two numbers, first angle, width, height.
    let p = sheet.numbers("GetProperties2", Vec::new())?;
    let size = [*p.get(5)?, *p.get(6)?];
    size.iter().all(|&v| v > 0.0).then_some(size)
}

/// How a part is moved.
#[derive(Debug, Clone, Copy)]
pub struct Dragging {
    /// Stop it at others.
    pub collisions: bool,
    /// With a sound.
    pub sound: bool,
    /// Mate it.
    pub smart_mates: bool,
}

/// A part that is being moved (`IDragOperator`).
#[derive(Debug)]
pub struct Drag {
    operator: Object,
    maths: Object,
    document: Document,
}

/// Any rebuild that is needed: the stock add-in's `Rebuild` after a movement.
const REBUILD: i32 = 4;

impl Drag {
    /// Begins (`0x42d60`).
    pub fn begin(
        app: &Object,
        document: &Document,
        component: &Object,
        how: Dragging,
    ) -> Option<Self> {
        let maths = app.object("GetMathUtility", Vec::new())?;
        let operator = document.object.object("GetDragOperator", Vec::new())?;
        if how.collisions {
            let _ = operator.set("HighlightClashes", true);
            let _ = operator.set("HearClashes", how.sound);
            let all = document
                .object
                .object("GetActiveConfiguration", Vec::new())
                .and_then(|c| c.object("GetRootComponent3", vec![true.into()]))
                .map(|root| root.objects("GetChildren", Vec::new()));
            let args = vec![
                from_objects(&all.unwrap_or_default()),
                false.into(),
                true.into(),
            ];
            let _ = operator.call("CollisionDetection", args);
            let _ = operator.set("CollisionDetectionEnabled", true);
        }
        if how.smart_mates {
            let _ = operator.set("SmartMating", true);
        }
        let yes = |r: windows::core::Result<VARIANT>| {
            r.is_ok_and(|v| bool::try_from(&v).unwrap_or(false))
        };
        let added = yes(operator.call("AddComponent", vec![component.into(), false.into()]));
        (added && yes(operator.call("BeginDrag", Vec::new()))).then(|| Self {
            operator,
            maths,
            document: document.clone(),
        })
    }

    /// Moves it, unless something is in the way.
    pub fn by(&self, change: &Transform) -> bool {
        let args = vec![from_numbers(&change.to_array())];
        let Some(change) = self.maths.object("CreateTransform", args) else {
            return false;
        };
        let moved = self.operator.call("DragAsUI", vec![(&change).into()]);
        moved.is_ok_and(|v| bool::try_from(&v).unwrap_or(false))
    }

    /// Ends (`0x42980`).
    pub fn end(self) {
        self.operator.run("EndDrag");
        let _ = self.document.object.call("Rebuild", vec![REBUILD.into()]);
    }
}

/// The main window.
pub fn frame(app: &Object) -> Option<isize> {
    let frame = app.object("Frame", Vec::new())?;
    let handle: i64 = frame
        .get("GetHWndx64")
        .or_else(|| frame.get::<i32>("GetHWnd").map(i64::from))?;
    Some(handle as isize)
}
