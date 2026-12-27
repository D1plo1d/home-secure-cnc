// SPDX-License-Identifier: AGPL-3.0-or-later

extern crate std;

use super::*;
use alloc::string::String;
use alloc::vec;

fn square(x: f64, y: f64, size: f64) -> Line {
    let points = vec![[x, y], [x + size, y], [x + size, y + size], [x, y + size]];
    Line {
        points,
        closed: true,
    }
}

const HOW: Settings = Settings {
    cut: Burn {
        power: 80.0,
        speed: 20.0,
        count: 1.0,
    },
    mark: Burn {
        power: 10.0,
        speed: 100.0,
        count: 1.0,
    },
    area: Burn {
        power: 30.0,
        speed: 200.0,
        count: 0.5,
    },
    kerf: 0.0,
    full: 1000.0,
};

/// A square of 40 mm with a hole of 10 mm, and a filled ring in it.
fn tag() -> Drawing {
    let mut inner = square(24.0, 24.0, 4.0);
    inner.points.reverse();
    let ring = vec![square(22.0, 22.0, 8.0), inner];
    let shape = |lines| Shape {
        lines,
        evenodd: false,
    };
    let shapes = vec![
        (Does::Cut, shape(vec![square(0.0, 0.0, 40.0)])),
        (Does::Cut, shape(vec![square(5.0, 5.0, 10.0)])),
        (Does::Area, shape(ring)),
    ];
    Drawing { shapes }
}

/// Every piece that is burnt: from, to, and its `S`.
fn burnt(text: &str) -> Vec<(Point, Point, f64)> {
    let (mut at, mut out) = ([0.0; 2], Vec::new());
    for line in text.lines().filter(|line| line.starts_with('G')) {
        let of = |letter: char| {
            let mut words = line.split(' ');
            words.find_map(|w| w.strip_prefix(letter)?.parse::<f64>().ok())
        };
        let to = [of('X').unwrap_or(at[0]), of('Y').unwrap_or(at[1])];
        if line.starts_with("G1 X") && of('S').unwrap() > 0.0 {
            out.push((at, to, of('S').unwrap()));
        }
        at = to;
    }
    out
}

fn one(drawing: &Drawing) -> [Placed<'_>; 1] {
    [Placed {
        drawing,
        turn: [1.0, 0.0, 0.0, 1.0],
        at: [0.0; 2],
    }]
}

#[test]
fn holes_come_before_what_they_are_in_and_engraving_before_both() {
    let tag = tag();
    let made = gcode("A tag; M3 S9", "Birch: 3 mm", &one(&tag), &HOW);
    let head: Vec<&str> = made.text.lines().take(4).collect();
    let time = std::format!(";TIME:{}", made.seconds.ceil());
    assert_eq!(
        head,
        [
            "; for a laser cutter",
            &time,
            "; A tag  M3 S9",
            "; sheet = Birch  3 mm"
        ]
    );
    assert!(made.text.ends_with("M9\nM5\nG0 X0 Y0\nM2\n"));
    let all = burnt(&made.text);
    let first = |f: &dyn Fn(&(Point, Point, f64)) -> bool| all.iter().position(f).unwrap();
    let hole = first(&|(a, _, s)| *s == 800.0 && a[0] >= 5.0 && a[0] <= 15.0 && a[1] >= 5.0);
    let edge = first(&|(a, b, s)| *s == 800.0 && a[1] == 0.0 && b[1] == 0.0);
    assert!(hole < edge && first(&|(.., s)| *s == 300.0) == 0);
    // The ring is engraved, and not what is inside of it.
    let length = |s: f64| {
        let some = all.iter().filter(|b| b.2 == s);
        some.map(|(a, b, _)| far(*a, *b)).sum::<f64>()
    };
    assert!(
        (length(300.0) - (64.0 - 16.0) / 0.5).abs() < 0.5,
        "{}",
        length(300.0)
    );
    assert!((length(800.0) - 200.0).abs() < 1e-6);
    assert_eq!(made.room, [[0.0; 2], [40.0; 2]]);
}

#[test]
fn a_piece_has_the_size_that_was_drawn_whatever_the_beam_takes() {
    let tag = tag();
    let how = Settings { kerf: 0.2, ..HOW };
    let made = gcode("tag", "", &one(&tag), &how);
    // The beam takes 0.1 mm to each side of where it goes.
    assert!((made.room[0][0] + 0.1).abs() < 1e-9 && (made.room[1][1] - 40.1).abs() < 1e-9);
    let cuts: Vec<_> = burnt(&made.text)
        .into_iter()
        .filter(|b| b.2 == 800.0)
        .collect();
    let hole = bounds(cuts.iter().take(4).flat_map(|(a, b, _)| [a, b]));
    assert_eq!(hole, [[5.1; 2], [14.9; 2]]);
    // Whichever way round it was drawn, turned over as well, and with a point twice.
    let mut line = square(0.0, 0.0, 10.0);
    line.points.reverse();
    line.points.push(line.points[0]);
    let out = widened(vec![line], 1.0);
    assert_eq!(bounds(&out[0].points), [[-0.5; 2], [10.5; 2]]);
    // An open line stays where it is.
    let open = Line {
        points: vec![[0.0, 0.0], [5.0, 0.0]],
        closed: false,
    };
    assert_eq!(widened(vec![open.clone()], 1.0), [open]);
}

#[test]
fn pieces_do_not_touch_and_stay_on_the_sheet() {
    // As good as random.
    let mut dice = 7u64;
    let mut roll = |most: f64| {
        dice = dice
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        5.0 + (dice >> 40) as f64 / (1u64 << 24) as f64 * most
    };
    for round in 0..200 {
        let count = 1 + round % 40;
        let mut pieces: Vec<Point> = (0..count).map(|_| [roll(120.0), roll(60.0)]).collect();
        pieces.push([500.0, 10.0]);
        let room = [300.0, 200.0];
        let mut puts = nest(&pieces, room, 2.0);
        assert_eq!(puts.pop(), Some(None), "there is no place for that one");
        let boxes: Vec<_> = puts
            .iter()
            .map(|put| {
                let put = put.unwrap();
                let [w, d] = pieces[put.piece];
                let size = if put.turned { [d, w] } else { [w, d] };
                (
                    put.sheet,
                    put.at,
                    [put.at[0] + size[0], put.at[1] + size[1]],
                )
            })
            .collect();
        for (k, (sheet, low, high)) in boxes.iter().enumerate() {
            assert!((0..2).all(|i| low[i] >= 2.0 - 1e-6 && high[i] <= room[i] - 2.0 + 1e-6));
            for (other, less, more) in &boxes[..k] {
                let apart = (0..2)
                    .any(|i| low[i] >= more[i] + 2.0 - 1e-6 || less[i] >= high[i] + 2.0 - 1e-6);
                assert!(sheet != other || apart, "{round}: {low:?} {less:?}");
            }
        }
        let sheets = 1 + boxes.iter().map(|b| b.0).max().unwrap();
        let area: f64 = pieces[..count].iter().map(|p| p[0] * p[1]).sum();
        // No worse than half full, but for the last.
        assert!(
            (sheets as f64 - 1.0) < area / (0.5 * room[0] * room[1]) + 1.0,
            "{round}: {sheets}"
        );
    }
}

#[test]
fn the_engine_takes_only_what_makes_sense() {
    let mut engine = Engine::new();
    assert_eq!(engine.call(Ops::Printer as u32, &[1000.0]), Some(vec![]));
    let line = [0.0, 0.0, 1.0, 1.0, 3.0, 0.0, 0.0, 10.0, 0.0, 10.0, 10.0];
    let drawing = [&[1.0][..], &line].concat();
    assert_eq!(engine.call(Ops::Add as u32, &drawing), Some(vec![1.0]));
    // Cut short, or promising more than there is.
    for end in 0..drawing.len() {
        assert_eq!(engine.call(Ops::Add as u32, &drawing[..end]), None, "{end}");
    }
    assert_eq!(engine.call(Ops::Add as u32, &[1e12]), None);
    assert_eq!(engine.call(Ops::Add as u32, &[f64::NAN]), None);
    let how = [80.0, 20.0, 2.0, 10.0, 100.0, 1.0, 30.0, 200.0, 0.1, 0.0];
    assert_eq!(engine.call(Ops::Changes as u32, &how), Some(vec![]));
    let mut wrong = how;
    wrong[1] = 0.0;
    assert_eq!(engine.call(Ops::Changes as u32, &wrong), None);
    // A quarter turn, and 20 mm to the right.
    let place = [1.0, 1.0, 0.0, -1.0, 1.0, 0.0, 20.0, 0.0];
    let made = engine.call(Ops::Slice as u32, &place).unwrap();
    assert_eq!(made[1..], [10.0, 0.0, 20.0, 10.0]);
    let text: String = engine.text("Bracket\nBirch");
    assert!(text.contains("; Bracket\n; sheet = Birch\n") && text.contains(" S800\n"));
    assert_eq!(text.matches("G1 X").count(), 6, "twice round: {text}");
    assert_eq!(engine.call(Ops::Slice as u32, &[1.0, 9.0]), None);
    assert_eq!(engine.call(99, &[]), None);
}
