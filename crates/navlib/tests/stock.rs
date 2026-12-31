//! Replays scenes recorded from the stock library (`stock.txt`, made by
//! `tools/oracle/navdiff/diff.py record`) and expects the same writes.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use tidy3dmouse_navlib::{App, Engine, Value};

#[derive(Default)]
struct Scene {
    props: HashMap<String, Value>,
    writes: Vec<(String, Value)>,
}

impl App for Scene {
    fn get(&mut self, name: &'static str) -> Option<Value> {
        self.props.get(name).cloned()
    }

    fn set(&mut self, name: &'static str, value: Value) {
        self.props.insert(name.into(), value.clone());
        if name != "transaction" {
            self.writes.push((name.into(), value));
        }
    }

    // As in `navprobe`, which the scenes were recorded with.
    fn settable(&self, name: &'static str) -> bool {
        name != "view.target"
    }
}

fn parse(text: &str) -> Value {
    let (kind, rest) = text.split_once(':').unwrap();
    let v: Vec<f64> = rest.split(',').map(|x| x.parse().unwrap()).collect();
    let all = "the right number of values";
    match kind {
        "bool" => Value::Bool(v[0] != 0.0),
        "long" => Value::Long(v[0] as i32),
        "double" => Value::Double(v[0]),
        "point" => Value::Point(v.try_into().expect(all)),
        "vector" => Value::Vector(v.try_into().expect(all)),
        "matrix" => Value::Matrix(v.try_into().expect(all)),
        "plane" => Value::Plane(v.try_into().expect(all)),
        "box" => Value::Box(v.try_into().expect(all)),
        "frustum" => Value::Frustum(v.try_into().expect(all)),
        other => panic!("{other}"),
    }
}

fn numbers(v: &Value) -> Vec<f64> {
    match v {
        Value::Bool(b) => vec![f64::from(u8::from(*b))],
        Value::Long(n) => vec![f64::from(*n)],
        Value::Double(x) => vec![*x],
        Value::Point(p) | Value::Vector(p) => p.to_vec(),
        Value::Matrix(m) => m.to_vec(),
        Value::Plane(p) => p.to_vec(),
        Value::Box(b) | Value::Frustum(b) => b.to_vec(),
        Value::Str(_) => vec![],
    }
}

fn same(a: &(String, Value), b: &(String, Value)) -> bool {
    let (x, y) = (numbers(&a.1), numbers(&b.1));
    a.0 == b.0
        && std::mem::discriminant(&a.1) == std::mem::discriminant(&b.1)
        && x.len() == y.len()
        && x.iter()
            .zip(&y)
            .all(|(x, y)| (x - y).abs() <= 1e-6 * x.abs().max(1.0))
}

/// Runs script lines with the pauses `navprobe` makes.
struct Player {
    engine: Engine,
    app: Scene,
    now: Instant,
    /// `frame.time` in milliseconds.
    time: f64,
}

impl Player {
    fn new() -> Self {
        Self {
            engine: Engine::new(),
            app: Scene::default(),
            now: Instant::now(),
            time: 1000.0,
        }
    }

    fn wait(&mut self, ms: u64) {
        self.now += Duration::from_millis(ms);
    }

    fn line(&mut self, line: &str) {
        let w: Vec<&str> = line.split(' ').collect();
        let number = |i: usize| w[i].parse::<i32>().unwrap();
        let Self {
            engine, app, now, ..
        } = self;
        match w[0] {
            "prop" => {
                app.props.insert(w[1].into(), parse(w[2]));
            }
            "motion" => {
                engine.motion(app, std::array::from_fn(|i| number(i + 1)), *now);
                self.wait(100);
            }
            "cmd" => {
                engine.command(app, number(1) as u32, number(2) != 0, *now);
                self.wait(100);
            }
            "frames" => {
                for _ in 0..number(1) {
                    self.time += f64::from(number(2));
                    self.engine
                        .frame(&mut self.app, self.time / 1000.0, self.now);
                    self.wait(2);
                }
            }
            "wait" => self.wait(number(1) as u64),
            // The library hears of it from its settings file.
            "setting" => {
                let mut s = *engine.settings();
                s.set(w[1], w[2]);
                engine.set_settings(app, s);
                self.wait(150);
            }
            "write" => engine.notify(app, w[1], &parse(w[2])),
            other => panic!("{other}"),
        }
    }
}

#[test]
fn same_as_stock() {
    let text = include_str!("stock.txt");
    let mut failed = vec![];
    let mut count = 0;
    for scene in text.split("scene ").skip(1) {
        let (title, body) = scene.split_once('\n').unwrap();
        let mut player = Player::new();
        let mut expected = vec![];
        for line in body.lines() {
            if let Some(set) = line.strip_prefix("set ") {
                let (name, value) = set.split_once(' ').unwrap();
                expected.push((name.to_owned(), parse(value)));
            } else {
                player.line(line);
            }
        }
        count += 1;
        let ours = &player.app.writes;
        let n = expected.len().max(ours.len());
        let differs = (0..n).find(|&i| match (expected.get(i), ours.get(i)) {
            (Some(a), Some(b)) => !same(a, b),
            _ => true,
        });
        if let Some(i) = differs {
            failed.push(format!(
                "{count} ({title}), write {i}:\n  stock {:?}\n  ours  {:?}",
                expected.get(i),
                ours.get(i)
            ));
        }
    }
    assert!(count > 90);
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The scene most tests start with, seen from +Z.
fn ortho() -> Player {
    let mut p = Player::new();
    for l in [
        "prop view.affine matrix:1,0,0,0,0,1,0,0,0,0,1,0,0,0,100,1",
        "prop view.extents box:-20,-10,-1000,20,10,1000",
        "prop view.perspective bool:0",
        "prop view.rotatable bool:1",
        "prop model.extents box:-5,-5,-5,5,5,5",
        "prop selection.empty bool:1",
    ] {
        p.line(l);
    }
    p
}

/// Unlike the stock library, which tells the app 0, 0, 0.
#[test]
fn an_app_keeps_the_pivot_it_sets() {
    let mut p = ortho();
    p.line("write pivot.position point:3,2,1");
    p.line("motion 0 0 0 0 100 0");
    p.line("frames 3 16");
    assert_eq!(p.engine.pivot(), Some([3.0, 2.0, 1.0]));
    let point = Value::Point([3.0, 2.0, 1.0]);
    for (name, value) in &p.app.writes {
        assert!(name != "pivot.position" || *value == point, "{value:?}");
    }
}

/// Unlike the stock library, whose motion never ends then.
#[test]
fn cap_motion_during_a_fit_ends() {
    let mut p = ortho();
    for l in [
        "cmd 2 1",
        "cmd 2 0",
        "frames 2 50",
        "motion 100 0 0 0 0 0",
        "frames 8 100",
        "motion 0 0 0 0 0 0",
        "frames 3 16",
    ] {
        p.line(l);
    }
    assert!(!p.engine.moving());
    assert_eq!(p.app.props["motion"], Value::Bool(false));
}

/// Unlike the stock library, whose camera gets sheared then.
#[test]
fn cap_motion_with_a_target_during_a_command_stays_rigid() {
    let mut p = ortho();
    for l in [
        "prop view.target point:3,2,1",
        "cmd 4 1",
        "cmd 4 0",
        "frames 2 50",
        "motion 100 50 20 200 100 -150",
        "frames 8 100",
    ] {
        p.line(l);
    }
    for (_, v) in p.app.writes.iter().filter(|w| w.0 == "view.affine") {
        let m = numbers(v);
        for i in [0, 4, 8] {
            let length: f64 = m[i..i + 3].iter().map(|x| x * x).sum();
            assert!((length - 1.0).abs() < 1e-9);
        }
    }
}

/// Values no app should give do not reach the view.
#[test]
fn bad_values_are_ignored() {
    for bad in [
        "prop view.affine matrix:0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0",
        "prop view.affine matrix:NaN,0,0,0,0,1,0,0,0,0,1,0,0,0,1,1",
        "prop view.extents box:0,0,0,0,0,0",
        "prop model.extents box:NaN,0,0,0,0,0",
        "prop model.extents box:5,5,5,-5,-5,-5",
        "prop view.target point:NaN,0,0",
    ] {
        let mut p = ortho();
        p.line(bad);
        for l in [
            "motion 100 50 20 200 100 -150",
            "frames 3 16",
            "motion 0 0 0 0 0 0",
            "frames 3 16",
            "cmd 2 1",
            "cmd 2 0",
            "frames 8 100",
        ] {
            p.line(l);
        }
        for (name, v) in &p.app.writes {
            assert!(
                numbers(v).iter().all(|x| x.is_finite()),
                "{bad}: {name} {v:?}"
            );
        }
    }
}

/// The motion models, against matrices the stock library wrote
/// (`models.txt`).
#[test]
fn motion_models() {
    let mut failed = vec![];
    let mut count = 0;
    for case in include_str!("models.txt").split("case ").skip(1) {
        let mut lines = case.lines();
        let head: Vec<&str> = lines.next().unwrap().split('|').collect();
        let [name, settings, pose, extra, motion] = head[..] else {
            panic!("{head:?}");
        };
        let mut p = Player::new();
        p.line(&format!("prop view.affine matrix:{pose}"));
        for l in [
            "prop view.perspective bool:1",
            "prop view.frustum frustum:-0.05,0.05,-0.04,0.04,0.1,1000",
            "prop view.rotatable bool:1",
            "prop model.extents box:-5,-5,-5,9,5,5",
            "prop selection.empty bool:1",
            "prop hit.lookat point:1,2,3",
        ] {
            p.line(l);
        }
        if !extra.is_empty() {
            p.line(&format!("prop {extra}"));
        }
        for s in settings.split(' ') {
            p.line(&format!("setting {}", s.replace('=', " ")));
        }
        p.line(&format!("motion {motion}"));
        p.line("frames 2 16");
        let ours: Vec<Vec<f64>> = p
            .app
            .writes
            .iter()
            .filter(|(n, _)| n == "view.affine")
            .map(|(_, v)| {
                let m = numbers(v);
                (0..16).filter(|i| i % 4 != 3).map(|i| m[i]).collect()
            })
            .collect();
        let stock: Vec<Vec<f64>> = lines
            .map(|l| l.split(' ').map(|x| x.parse().unwrap()).collect())
            .collect();
        count += 1;
        let worst = stock
            .iter()
            .flatten()
            .zip(ours.iter().flatten())
            // Recorded with 6 or 7 digits.
            .map(|(a, b)| (a - b).abs() / a.abs().max(1.0))
            .fold(0.0, f64::max);
        // Levelling a tilted camera, the stock library also moves the eye a
        // little (0.015 here) and mixes the axes in another order.
        let allowed = match name {
            n if n.starts_with("rolled Helicopter") => 4e-4,
            n if n.starts_with("all") => 2e-5,
            _ => 6e-6,
        };
        if ours.len() != stock.len() || worst > allowed {
            failed.push(format!("{name}: off by {worst:e}\n  {stock:?}\n  {ours:?}"));
        }
    }
    assert!(count > 40, "{count}");
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
