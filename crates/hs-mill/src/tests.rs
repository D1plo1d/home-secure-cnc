// SPDX-License-Identifier: AGPL-3.0-or-later

//! What comes out is worked out again from the G-code alone, on a grid of its own, and compared
//! with the model.

extern crate std;

use crate::{Area, Bridges, Job, Kind, Mark, Place, Point, Solid, Stock, Tool, gcode, plan};
use hs_cut::{Line, Shape};
use std::vec::Vec;
use std::{println, vec};

/// What is left of a stock after some G-code, on places a tenth of a millimetre apart.
struct Cut {
    from: Point,
    step: f64,
    nx: usize,
    ny: usize,
    left: Vec<f64>,
    seconds: f64,
    lines: usize,
}

fn rise(tool: &Tool, far: f64) -> f64 {
    let r = tool.width / 2.0;
    match tool.kind {
        Kind::Flat => 0.0,
        Kind::Ball => r - (r * r - far * far).max(0.0).sqrt(),
        Kind::Vee => far / (tool.angle.to_radians() / 2.0).tan(),
    }
}

/// Goes through the G-code as a machine would, with its own idea of what a tool takes away.
/// Panics if a tool goes through stock as fast as through air, or takes off more at once than it
/// may.
fn run(text: &str, tools: &[(usize, Tool)], room: [Point; 2], thick: f64, step: f64) -> Cut {
    let [low, high] = room;
    let nx = ((high[0] - low[0]) / step) as usize + 1;
    let ny = ((high[1] - low[1]) / step) as usize + 1;
    let mut left = vec![thick; nx * ny];
    let (mut at, mut tool, mut seconds, mut feed) = ([0.0, 0.0, 1e3], 0, 0.0, 0.0);
    let mut turns = false;
    for line in text.lines().filter(|line| !line.starts_with(';')) {
        let mut to: Place = at;
        let mut goes = None;
        for word in line.split(' ') {
            let (letter, value) = word.split_at(1);
            let value: f64 = value.parse().unwrap();
            match letter {
                "G" if value < 2.0 => goes = Some(value as u8),
                "X" => to[0] = value,
                "Y" => to[1] = value,
                "Z" => to[2] = value + thick,
                "F" => feed = value,
                "T" => tool = value as usize - 1,
                "M" if value == 3.0 => turns = true,
                "M" if value == 5.0 => turns = false,
                _ => {}
            }
        }
        let Some(goes) = goes else { continue };
        let tool = &tools[tool].1;
        let long = (0..3).map(|i| (to[i] - at[i]).powi(2)).sum::<f64>().sqrt();
        let cuts = goes == 1;
        if cuts {
            assert!(
                turns && feed > 0.0,
                "it cuts with a tool that turns: {line}"
            );
            seconds += long / feed * 60.0;
        }
        let r = tool.width / 2.0;
        let count = (long / (step * 0.7)).ceil().max(1.0) as usize;
        if at[2] < thick + 0.01 || to[2] < thick + 0.01 {
            for k in 0..=count {
                let t = k as f64 / count as f64;
                let p = [0, 1, 2].map(|i| at[i] + t * (to[i] - at[i]));
                let range = |i: usize, n: usize| {
                    let from = ((p[i] - r - low[i]) / step).ceil().max(0.0) as usize;
                    let to = ((p[i] + r - low[i]) / step).floor().max(-1.0) + 1.0;
                    from..(to as usize).min(n)
                };
                for j in range(1, ny) {
                    for i in range(0, nx) {
                        let x = low[0] + i as f64 * step - p[0];
                        let y = low[1] + j as f64 * step - p[1];
                        let far = x.hypot(y);
                        if far > r {
                            continue;
                        }
                        let z = p[2] + rise(tool, far);
                        let left = &mut left[j * nx + i];
                        if z < *left {
                            assert!(
                                cuts || *left - z < 0.05,
                                "too fast through the stock: {line}"
                            );
                            *left = z;
                        }
                    }
                }
            }
        }
        at = to;
    }
    Cut {
        from: low,
        step,
        nx,
        ny,
        left,
        seconds,
        lines: text.lines().count(),
    }
}

fn tool(kind: Kind, width: f64, depth: f64) -> Tool {
    Tool {
        kind,
        width,
        depth,
        over: width * 0.4,
        fine: width * 0.08,
        feed: 1500.0,
        plunge: 400.0,
        turns: 18_000.0,
        reach: 30.0,
        angle: 60.0,
    }
}

fn stock(thick: f64) -> Stock {
    Stock {
        size: [200.0, 200.0, thick],
        under: 0.3,
        safe: 5.0,
        spare: 0.2,
        bridges: Some(Bridges {
            high: 1.5,
            wide: 5.0,
            apart: 80.0,
        }),
    }
}

/// Makes it, and looks at every place at how high it is and how high `goal` says that it is.
/// No more than `most` mm² may be too high.
fn check(
    solid: &Solid,
    stock: Stock,
    tools: &[Tool],
    goal: impl Fn(Point) -> Option<f64>,
    most: f64,
) -> Cut {
    let made = plan(
        Job {
            solid,
            stock,
            tools,
        },
        &mut |_| {},
    )
    .unwrap();
    let text = gcode("Test", "Wood, 3 mm", &made, tools, &stock);
    if let Ok(dir) = std::env::var("MILL_OUT") {
        std::fs::write(std::format!("{dir}/{}.gcode", text.text.len()), &text.text).unwrap();
    }
    let order: Vec<(usize, Tool)> = made.work.iter().map(|(t, _)| (*t, tools[*t])).collect();
    let [low, high] = solid.room().unwrap();
    let more = 14.0;
    let room = [
        [low[0] - more, low[1] - more],
        [high[0] + more, high[1] + more],
    ];
    let cut = run(&text.text, &order, room, stock.size[2], 0.11);
    println!(
        "{} lines, {:.0} s (said {:.0}), step {:.3}, missed {:.1}, tools {:?}",
        cut.lines,
        cut.seconds,
        text.seconds,
        made.grid.step,
        made.missed,
        made.work
            .iter()
            .map(|(t, m)| (*t, m.len()))
            .collect::<Vec<_>>()
    );
    let (mut deepest, mut highest, mut count, mut seen) = (0.0f64, 0.0f64, 0usize, 0usize);
    for j in 0..cut.ny {
        for i in 0..cut.nx {
            let p = [
                cut.from[0] + i as f64 * cut.step,
                cut.from[1] + j as f64 * cut.step,
            ];
            let round = |far: f64| {
                let all = [
                    [0.0, 0.0],
                    [1.0, 0.0],
                    [-1.0, 0.0],
                    [0.0, 1.0],
                    [0.0, -1.0],
                    [0.7, 0.7],
                    [-0.7, 0.7],
                    [0.7, -0.7],
                    [-0.7, -0.7],
                ];
                all.map(|[x, y]| {
                    goal([p[0] + x * far, p[1] + y * far]).unwrap_or(f64::NEG_INFINITY)
                })
            };
            let left = cut.left[j * cut.nx + i];
            // Not deeper than it should be, but for a hair at a wall.
            let least = round(0.03).into_iter().fold(f64::INFINITY, f64::min);
            if least > f64::NEG_INFINITY {
                seen += 1;
                if least - left > deepest {
                    deepest = least - left;
                    if deepest > 0.05 {
                        println!("too deep at {p:?}: {left}, not {least}");
                    }
                }
            }
            // Nor higher, where a tool gets to.
            let near = round(0.12);
            if near.iter().all(|z| *z > f64::NEG_INFINITY) {
                let high = near.into_iter().fold(f64::NEG_INFINITY, f64::max);
                if left - high > 0.1 {
                    count += 1;
                    if count % 200 == 1 {
                        println!(
                            "too high at {:.2} {:.2}: {left:.3}, not {high:.3}",
                            p[0], p[1]
                        );
                    }
                    highest = highest.max(left - high);
                }
            }
        }
    }
    let area = count as f64 * cut.step * cut.step;
    println!(
        "deepest {deepest:.4}, highest {highest:.3} on {area:.2} mm² of {:.0}",
        seen as f64 * cut.step * cut.step
    );
    assert!(deepest < 0.03, "{deepest} too deep");
    assert!(area <= most, "{area} mm² are up to {highest} too high");
    cut
}

fn ring(points: &[Point]) -> Line {
    Line {
        points: points.into(),
        closed: true,
    }
}

fn round(middle: Point, radius: f64, count: usize) -> Line {
    let at = |k: usize| {
        let a = k as f64 / count as f64 * core::f64::consts::TAU;
        [middle[0] + radius * a.cos(), middle[1] + radius * a.sin()]
    };
    Line {
        points: (0..count).map(at).collect(),
        closed: true,
    }
}

fn shape(lines: &[Line]) -> Shape {
    Shape {
        lines: lines.into(),
        evenodd: true,
    }
}

/// Whether the stock still holds a part: from its middle one gets to the edge without going
/// through a cut.
fn holds(cut: &Cut, from: Point) -> bool {
    let to = |p: Point| {
        let at = |i: usize| ((p[i] - cut.from[i]) / cut.step) as usize;
        at(1) * cut.nx + at(0)
    };
    let mut seen = vec![false; cut.left.len()];
    let mut todo = vec![to(from)];
    while let Some(n) = todo.pop() {
        if core::mem::replace(&mut seen[n], true) || cut.left[n] <= 0.0 {
            continue;
        }
        let (i, j) = (n % cut.nx, n / cut.nx);
        if i == 0 || j == 0 || i + 1 == cut.nx || j + 1 == cut.ny {
            return true;
        }
        todo.extend([n - 1, n + 1, n - cut.nx, n + cut.nx]);
    }
    false
}

#[test]
fn a_sheet_with_holes_and_pockets_has_the_size_that_was_drawn() {
    // A plate with a round hole, a large window, a pocket, and a rabbet drawn over the edge.
    let edge = shape(&[
        ring(&[[20.0, 20.0], [100.0, 20.0], [100.0, 70.0], [20.0, 70.0]]),
        round([35.0, 45.0], 4.0, 90),
        ring(&[[48.0, 30.0], [70.0, 30.0], [70.0, 60.0], [48.0, 60.0]]),
    ]);
    let pocket = ring(&[[76.0, 32.0], [90.0, 32.0], [90.0, 50.0], [76.0, 50.0]]);
    let rabbet = ring(&[[15.0, 64.0], [105.0, 64.0], [105.0, 75.0], [15.0, 75.0]]);
    let mut solid = Solid::default();
    let areas = [(pocket, 5.0), (rabbet, 3.0)];
    let areas = areas.map(|(line, floor)| Area {
        shape: shape(&[line]),
        floor,
    });
    solid.add_sheet(edge, areas.into(), 9.0);
    let in_box = |p: Point, a: Point, b: Point| (0..2).all(|i| p[i] > a[i] && p[i] < b[i]);
    let goal = |p: Point| {
        let is = in_box(p, [20.0, 20.0], [100.0, 70.0])
            && (p[0] - 35.0).hypot(p[1] - 45.0) > 4.0
            && !in_box(p, [48.0, 30.0], [70.0, 60.0]);
        is.then(|| {
            if in_box(p, [15.0, 64.0], [105.0, 75.0]) {
                3.0
            } else if in_box(p, [76.0, 32.0], [90.0, 50.0]) {
                5.0
            } else {
                9.0
            }
        })
    };
    // Only what a round tool leaves in the pocket's corners.
    let cut = check(&solid, stock(9.0), &[tool(Kind::Flat, 3.0, 2.0)], goal, 2.5);
    assert!(holds(&cut, [30.0, 30.0]), "the plate hangs on bridges");
    assert!(
        holds(&cut, [59.0, 45.0]),
        "and so does what falls out of the window"
    );
    let at = |p: Point| {
        let at = |i: usize| ((p[i] - cut.from[i]) / cut.step).round() as usize;
        cut.left[at(1) * cut.nx + at(0)]
    };
    assert!(at([35.0, 45.0]) < 0.0, "nothing is left of a small hole");
    // Without bridges it is all cut out.
    let free = Stock {
        bridges: None,
        ..stock(9.0)
    };
    let cut = check(&solid, free, &[tool(Kind::Flat, 3.0, 2.0)], goal, 2.5);
    assert!(!holds(&cut, [30.0, 30.0]));
}

/// A block whose top is as high as `height` says, as triangles: every `step` along X and Y.
fn block(low: Point, high: Point, count: [usize; 2], height: impl Fn(Point) -> f64) -> Solid {
    let at = |i: usize, j: usize| {
        let p = [
            low[0] + (high[0] - low[0]) * i as f64 / count[0] as f64,
            low[1] + (high[1] - low[1]) * j as f64 / count[1] as f64,
        ];
        [p[0], p[1], height(p)]
    };
    let down = |[x, y, _]: Place| [x, y, 0.0];
    let mut out = Vec::new();
    for i in 0..count[0] {
        for j in 0..count[1] {
            let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
            out.extend([[a, b, c], [a, c, d]]);
            out.extend([[down(a), down(c), down(b)], [down(a), down(d), down(c)]]);
        }
    }
    let mut side = |a: Place, b: Place| {
        out.push([down(a), down(b), b]);
        out.push([down(a), b, a]);
    };
    for i in 0..count[0] {
        side(at(i, 0), at(i + 1, 0));
        side(at(i + 1, count[1]), at(i, count[1]));
    }
    for j in 0..count[1] {
        side(at(count[0], j), at(count[0], j + 1));
        side(at(0, j + 1), at(0, j));
    }
    let mut solid = Solid::default();
    solid.triangles = out;
    solid
}

/// Between the four nearest places of a [`block`], as its triangles are.
fn on_block(
    low: Point,
    high: Point,
    count: [usize; 2],
    height: impl Fn(Point) -> f64,
) -> impl Fn(Point) -> Option<f64> {
    move |p| {
        let to = |i: usize| (p[i] - low[i]) / (high[i] - low[i]) * count[i] as f64;
        let (x, y) = (to(0), to(1));
        if x < 0.0 || y < 0.0 || x >= count[0] as f64 || y >= count[1] as f64 {
            return None;
        }
        let of = |i: f64, j: f64| {
            height([
                low[0] + (high[0] - low[0]) * i / count[0] as f64,
                low[1] + (high[1] - low[1]) * j / count[1] as f64,
            ])
        };
        let (i, j) = (x.floor(), y.floor());
        let (u, v) = (x - i, y - j);
        let (a, c) = (of(i, j), of(i + 1.0, j + 1.0));
        Some(if u >= v {
            let b = of(i + 1.0, j);
            a + u * (b - a) + v * (c - b)
        } else {
            let d = of(i, j + 1.0);
            a + v * (d - a) + u * (c - d)
        })
    }
}

#[test]
fn a_dome_is_round() {
    // Half a ball of 15 mm on a plate of 4 mm, in a stock that is 3 mm too thick.
    let height = |[x, y]: Point| {
        let far = (x - 40.0).hypot(y - 35.0);
        4.0 + (225.0 - far * far).max(0.0).sqrt()
    };
    let (low, high, count) = ([15.0, 12.0], [65.0, 58.0], [200, 184]);
    let solid = block(low, high, count, height);
    let tools = [tool(Kind::Flat, 6.0, 3.0), tool(Kind::Ball, 4.0, 2.0)];
    // At the foot of the ball stays what is round in the tool.
    check(
        &solid,
        stock(22.0),
        &tools,
        on_block(low, high, count, height),
        60.0,
    );
}

#[test]
fn hills_and_a_slope() {
    let height = |[x, y]: Point| 8.0 + 3.0 * (x / 6.0).sin() * (y / 8.0).cos() + (x - 30.0) / 12.0;
    let (low, high, count) = ([10.0, 10.0], [70.0, 50.0], [150, 100]);
    let solid = block(low, high, count, height);
    let tools = [tool(Kind::Flat, 6.0, 3.0), tool(Kind::Ball, 3.0, 1.5)];
    check(
        &solid,
        stock(16.0),
        &tools,
        on_block(low, high, count, height),
        1.0,
    );
    // With one end mill alone too, only not as smooth.
    check(
        &solid,
        stock(16.0),
        &tools[..1],
        on_block(low, high, count, height),
        700.0,
    );
}

/// Numbers that look random, and are the same each time.
struct Dice(u64);

impl Dice {
    fn next(&mut self, low: f64, high: f64) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        low + (high - low) * (self.0 % 100_000) as f64 / 1e5
    }

    /// A shape with corners all round, some of them pointing inwards.
    fn star(&mut self, middle: Point, size: f64) -> Line {
        let count = self.next(3.0, 12.0) as usize;
        let mut line = round(middle, 1.0, count);
        for p in &mut line.points {
            let far = self.next(0.35, 1.0) * size;
            *p = [0, 1].map(|i| middle[i] + (p[i] - middle[i]) * far);
        }
        line
    }
}

#[test]
fn whatever_is_drawn_nothing_of_it_is_cut_off() {
    let many: u64 = std::env::var("SEEDS").map_or(6, |v| v.parse().unwrap());
    for seed in 1..=many {
        let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let edge = dice.star([60.0, 60.0], 45.0);
        let hole = dice.star([60.0, 60.0], 12.0);
        let thick = dice.next(3.0, 14.0);
        let edge = shape(&[edge, hole]);
        let count = dice.next(0.0, 5.0) as usize;
        let mut areas = Vec::new();
        for _ in 0..count {
            let middle = [dice.next(30.0, 90.0), dice.next(30.0, 90.0)];
            let size = dice.next(4.0, 25.0);
            areas.push(Area {
                shape: shape(&[dice.star(middle, size)]),
                floor: dice.next(0.3, thick - 0.3),
            });
        }
        let mut solid = Solid::default();
        solid.add_sheet(edge.clone(), areas.clone(), thick);
        let goal = |p: Point| {
            crate::solid::is_in(&edge, p).then(|| {
                let there = areas.iter().filter(|a| crate::solid::is_in(&a.shape, p));
                there.fold(thick, |z, a| z.min(a.floor))
            })
        };
        let wide = dice.next(1.0, 9.0);
        let depth = dice.next(0.5, 5.0);
        let mut tools = vec![tool(Kind::Flat, wide, depth)];
        if dice.next(0.0, 1.0) > 0.5 {
            tools.push(tool(Kind::Flat, wide / 2.0, depth / 2.0));
        }
        println!("seed {seed}: {wide:.1} mm, {thick:.1} thick, {count} areas");
        let stock = Stock {
            spare: if seed % 3 == 0 { 0.0 } else { 0.25 },
            ..stock(thick)
        };
        let cut = check(&solid, stock, &tools, goal, f64::INFINITY);
        let middle = edge.lines[0].points[0];
        let inside = [0, 1].map(|i| middle[i] + (60.0 - middle[i]) * 0.02);
        if goal(inside) > Some(1.6) {
            assert!(holds(&cut, inside), "it hangs on its bridges");
        }
    }
}

#[test]
fn a_line_is_as_deep_as_it_is_said_to_be() {
    let mut solid = Solid::default();
    let line = Line {
        points: [[10.0, 10.0], [50.0, 10.0], [50.0, 40.0]].into(),
        closed: false,
    };
    solid.marks.push(Mark { line, floor: 4.0 });
    let tools = [tool(Kind::Flat, 6.0, 3.0), tool(Kind::Vee, 6.0, 1.0)];
    let made = plan(
        Job {
            solid: &solid,
            stock: stock(6.0),
            tools: &tools,
        },
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(made.work.len(), 1, "only the point is needed");
    let text = gcode("Line", "", &made, &tools, &stock(6.0)).text;
    assert!(text.contains("; tool 1 = V-bit, 60°") && !text.contains("M6"));
    let cut = run(&text, &[(0, tools[1])], [[0.0; 2], [60.0, 50.0]], 6.0, 0.1);
    let at = |x: f64, y: f64| {
        cut.left[(y * 10.0).round() as usize * cut.nx + (x * 10.0).round() as usize]
    };
    assert!((4.0..4.07).contains(&at(30.0, 10.0)) && (4.0..4.07).contains(&at(50.0, 25.0)));
    // 2 mm deep with 60 degrees it is 1.15 mm to each side.
    assert_eq!((at(30.0, 11.3), at(30.0, 8.7)), (6.0, 6.0));
    assert!(at(30.0, 11.0) < 5.8);
}

/// Blocks that may stand in each other, and hang over each other.
#[test]
fn blocks_that_hang_over_others_are_cut_straight_down() {
    let many: u64 = std::env::var("SEEDS").map_or(4, |v| v.parse().unwrap());
    for seed in 1..=many {
        let mut dice = Dice(seed.wrapping_mul(0x2545_f491_4f6c_dd1d));
        let mut boxes = vec![[[20.0, 20.0, 0.0], [70.0, 60.0, dice.next(2.0, 6.0)]]];
        for _ in 0..dice.next(1.0, 6.0) as usize {
            let low = [
                dice.next(10.0, 60.0),
                dice.next(10.0, 50.0),
                dice.next(0.0, 8.0),
            ];
            let more = [
                dice.next(3.0, 25.0),
                dice.next(3.0, 25.0),
                dice.next(2.0, 9.0),
            ];
            boxes.push([low, [0, 1, 2].map(|i| low[i] + more[i])]);
        }
        let mut solid = Solid::default();
        for [low, high] in &boxes {
            let mut one = block([low[0], low[1]], [high[0], high[1]], [1, 1], |_| high[2]);
            for p in one.triangles.iter_mut().flatten().filter(|p| p[2] == 0.0) {
                p[2] = low[2];
            }
            solid.triangles.extend(one.triangles);
        }
        let goal = |p: Point| {
            let here = |b: &&[Place; 2]| (0..2).all(|i| p[i] > b[0][i] && p[i] < b[1][i]);
            boxes
                .iter()
                .filter(here)
                .map(|b| b[1][2])
                .max_by(f64::total_cmp)
        };
        println!("seed {seed}: {} blocks", boxes.len());
        let wide = dice.next(2.0, 6.0);
        let tools = [tool(Kind::Flat, wide, dice.next(1.0, 4.0))];
        let made = plan(
            Job {
                solid: &solid,
                stock: stock(18.0),
                tools: &tools,
            },
            &mut |_| {},
        );
        assert_eq!(
            made.unwrap().hidden > 0.0,
            boxes[1..].iter().any(|b| b[0][2] > 0.05)
        );
        check(&solid, stock(18.0), &tools, goal, f64::INFINITY);
    }
}
