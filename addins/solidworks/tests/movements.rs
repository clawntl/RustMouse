//! The arithmetic gives what the stock add-in gave in SolidWorks
//! (`movements.txt`).

use Tidy3DMouseSW::math::{Input, Vec3, View, add, mul, sub};

fn numbers(text: &str) -> Vec<f64> {
    text.split(',').map(|n| n.parse().unwrap()).collect()
}

#[test]
fn as_recorded() {
    let lines = include_str!("movements.txt").lines();
    let mut count = 0;
    for line in lines.filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split(' ').collect();
        let perspective = f[1] == "1";
        let view = |at: usize| {
            let scale = numbers(f[at])[0];
            View::new(scale, &numbers(f[at + 1]), &numbers(f[at + 2]), perspective).unwrap()
        };
        let input = numbers(f[2]);
        let input = Input(std::array::from_fn(|i| input[i] as i32));
        let (before, after) = (view(4), view(7));
        let mut drift = [0.0; 3];
        let ours = if f[0] == "3" {
            before.moved_sheet(&input, [0.4318, 0.2794])
        } else {
            let centre: Vec3 = numbers(f[3]).try_into().unwrap();
            let ours = before.moved(&input, centre);
            if !perspective {
                // What the stock add-in does not get right: it takes the point
                // of the model in the middle of the window before it turns.
                let turn = before.rot.inverse().then(&ours.rot);
                let q = add(before.rot.apply(centre), before.inner);
                let middle = before.shift.map(|v| -v / before.scale);
                let turned = add(turn.apply(sub(middle, q)), q);
                drift = mul(sub(turned, middle), before.scale - ours.scale);
                drift[2] = 0.0;
            }
            ours
        };
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-14 * b.abs().max(1.0), "{line}");
        near(ours.scale, after.scale);
        for (a, b) in ours.orientation().iter().zip(after.orientation()) {
            near(*a, b);
        }
        for i in 0..3 {
            near(ours.shift[i] + drift[i], after.shift[i]);
        }
        count += 1;
    }
    assert_eq!(count, 57);
}
