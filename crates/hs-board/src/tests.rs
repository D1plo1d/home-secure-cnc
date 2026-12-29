// SPDX-License-Identifier: AGPL-3.0-or-later

//! What comes out is looked at by programs that share nothing with those that made it: they read
//! the G-code and know the board only as it was drawn.

extern crate std;

use crate::*;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use hs_mill::Kind;

/// Numbers that look random, and are the same each time.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as f64 / (1u64 << 31) as f64
    }

    fn of(&mut self, low: f64, high: f64) -> f64 {
        low + self.next() * (high - low)
    }

    fn pick(&mut self, count: usize) -> usize {
        (self.next() * count as f64) as usize % count
    }
}

const V_BIT: Cutter = Cutter {
    kind: Kind::Vee,
    width: 0.1,
    angle: 30.0,
    depth: 0.1,
    feed: 300.0,
    plunge: 90.0,
    turns: 12_000.0,
    reach: 6.0,
};
const END_MILL: Cutter = Cutter {
    kind: Kind::Flat,
    width: 1.0,
    angle: 60.0,
    depth: 0.6,
    feed: 200.0,
    plunge: 60.0,
    turns: 10_000.0,
    reach: 6.0,
};
const HOW: How = How {
    thick: 1.6,
    under: 0.2,
    safe: 4.0,
    near: 0.1,
    copies: [1, 1],
    bridges: Some(Bridges {
        high: 0.6,
        wide: 3.0,
        apart: 40.0,
    }),
    pins: Some(Pins {
        width: 1.0,
        deep: 4.0,
        seen: false,
    }),
};

fn drill(width: f64) -> Drill {
    Drill {
        width,
        depth: 0.7,
        plunge: 60.0,
        turns: 10_000.0,
        reach: 10.0,
    }
}

fn off(p: Point, a: Point, b: Point) -> f64 {
    let way = [b[0] - a[0], b[1] - a[1]];
    let square = way[0] * way[0] + way[1] * way[1];
    let t = if square > 0.0 {
        (((p[0] - a[0]) * way[0] + (p[1] - a[1]) * way[1]) / square).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p[0] - a[0] - t * way[0]).hypot(p[1] - a[1] - t * way[1])
}

/// How far two lines are from each other.
fn apart([a, b]: [Point; 2], [c, d]: [Point; 2]) -> f64 {
    let turn = |a: Point, b: Point, c: Point| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    if turn(a, b, c) * turn(a, b, d) < 0.0 && turn(c, d, a) * turn(c, d, b) < 0.0 {
        return 0.0;
    }
    off(a, c, d)
        .min(off(b, c, d))
        .min(off(c, a, b))
        .min(off(d, a, b))
}

/// What G-code says: with which tool, from where to where, and whether fast.
fn read(text: &str) -> Vec<(usize, Place, Place, bool)> {
    let mut at = [0.0, 0.0, 100.0];
    let (mut tool, mut out) = (1, Vec::new());
    for line in text.lines() {
        if let Some(n) = line.strip_prefix("M6 T") {
            tool = n.parse().unwrap();
        }
        let Some(moves) = line.strip_prefix('G').filter(|l| l.starts_with(['0', '1'])) else {
            continue;
        };
        let mut to = at;
        for word in moves[1..].split_whitespace() {
            let v: f64 = word[1..].parse().unwrap();
            match &word[..1] {
                "X" => to[0] = v,
                "Y" => to[1] = v,
                "Z" => to[2] = v,
                "F" => assert!(v > 0.0),
                other => panic!("{other}"),
            }
        }
        out.push((tool, at, to, moves.starts_with('0')));
        at = to;
    }
    out
}

/// Lines, each with half of its width.
type Net = Vec<([Point; 2], f64)>;

/// A board that somebody has drawn at random: pads with tracks between them, each net on its own;
/// and the Gerber file for it.
fn drawn(dice: &mut Dice, size: Point) -> (Vec<Net>, String) {
    let mut nets = Vec::new();
    let mut text = String::from("%FSLAX46Y46*%\n%MOMM*%\n%LPD*%\nG01*\n");
    let mut tips = Vec::new();
    let coordinate = |[x, y]: Point| format!("X{}Y{}", (x * 1e6).round(), (y * 1e6).round());
    for _ in 0..4 + dice.pick(12) {
        let mut net = Vec::new();
        let place =
            |dice: &mut Dice| [0, 1].map(|i| (dice.of(1.5, size[i] - 1.5) * 1e3).round() / 1e3);
        let mut at = place(dice);
        for _ in 0..1 + dice.pick(3) {
            let to = match dice.pick(3) {
                0 => at,
                _ => {
                    let to = place(dice);
                    // Not all the way across everything.
                    [0, 1].map(|i| ((at[i] + 0.3 * (to[i] - at[i])) * 1e3).round() / 1e3)
                }
            };
            let half = (dice.of(0.1, 0.9) * 1e3).round() / 1e3;
            net.push(([at, to], half));
            at = to;
        }
        for (ends, half) in &net {
            let number = 10 + tips.len();
            tips.push(format!("%ADD{number}C,{}*%\n", 2.0 * half));
            text += &format!(
                "{}D{number}*\n{}D02*\n{}D01*\n",
                tips[tips.len() - 1],
                coordinate(ends[0]),
                coordinate(ends[1])
            );
        }
        nets.push(net);
    }
    text += "M02*\n";
    (nets, text)
}

fn edge_of([w, h]: Point) -> Vec<[Point; 2]> {
    let corners = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]];
    // In no order, and one of them the other way round.
    let line = |a: usize, b: usize| [corners[a], corners[b]];
    [line(2, 3), line(0, 1), line(2, 1), line(3, 0)].into()
}

/// Looks at 60 boards: no copper that should stay is touched, whatever is too close together is
/// said to be joined, and nothing else is.
#[test]
fn copper_that_should_stay_does() {
    let runs = std::env::var("RUNS").map_or(60, |runs| runs.parse().unwrap());
    let (mut clean, mut joined) = (0, 0);
    for seed in 1..=runs {
        let mut dice = Dice(seed);
        let size = [dice.of(12.0, 30.0), dice.of(10.0, 25.0)];
        let (nets, text) = drawn(&mut dice, size);
        let layer = Layer::read(&text).unwrap();
        let side = dice.pick(2);
        let mut board = Board {
            edge: edge_of(size),
            ..Board::default()
        };
        board.copper[side] = Some(layer.things);
        let copper = Copper {
            tool: V_BIT,
            wide: [0.0, 0.5, 1.2, 1e6][dice.pick(4)],
            over: dice.of(0.3, 0.8),
        };
        let made = mill(&board, Some(&copper), &[], None, &HOW, &mut |_| {}).unwrap();
        let (gcode, _) = write::mill("A board", "FR4", &made, &HOW, None);
        // Back to where it was drawn.
        let margin = (made.stock[0] - size[0]) / 2.0;
        let back = |[x, y, _]: Place| {
            let x = if side == 1 { made.stock[0] - x } else { x };
            [x - margin, y - (made.stock[1] - size[1]) / 2.0]
        };
        let half = V_BIT.wide(V_BIT.depth) / 2.0;
        let mut nearest = f64::INFINITY;
        for (_, a, b, fast) in read(&gcode) {
            assert!(
                !fast || a[2].min(b[2]) > 0.4 || (a[0], a[1]) == (b[0], b[1]),
                "{seed}"
            );
            if a[2].min(b[2]) >= 0.0 {
                continue;
            }
            assert!(b[2] >= -0.1 - 1e-9);
            for (ends, wide) in nets.iter().flatten() {
                nearest = nearest.min(apart([back(a), back(b)], *ends) - wide - half);
            }
        }
        assert!(nearest > -0.004, "{seed}: {nearest}");
        // Which nets are too close, and which only just.
        let mut group: Vec<usize> = (0..nets.len()).collect();
        let mut gaps = Vec::new();
        for i in 0..nets.len() {
            for j in 0..i {
                let gap = nets[i]
                    .iter()
                    .flat_map(|(a, r)| nets[j].iter().map(move |(b, s)| apart(*a, *b) - r - s));
                let gap = gap.fold(f64::INFINITY, f64::min);
                if gap < 0.02 {
                    let (from, to) = (group[i], group[j]);
                    group.iter_mut().for_each(|g| {
                        if *g == from {
                            *g = to
                        }
                    });
                }
                gaps.push((i, j, gap));
            }
        }
        gaps.retain(|(i, j, _)| group[*i] != group[*j]);
        if gaps.iter().any(|(_, _, gap)| *gap < 2.0 * half - 0.03) {
            assert!(!made.joined.is_empty(), "{seed}: {gaps:?}");
            joined += 1;
        } else if gaps.iter().all(|(_, _, gap)| *gap > 2.0 * half + 0.03) {
            assert!(made.joined.is_empty(), "{seed}: {:?}", made.joined);
            clean += 1;
        }
    }
    assert!(clean > 5 && joined > 5, "{clean} {joined}");
}

/// Holes are where they were drawn, all the way through and as wide; the board has its size, and
/// hangs on its bridges.
#[test]
fn holes_and_edge_are_where_they_were_drawn() {
    for seed in 1..=40 {
        let mut dice = Dice(1000 + seed);
        let size = [dice.of(20.0, 45.0), dice.of(18.0, 40.0)];
        let mut holes = Vec::new();
        for _ in 0..12 {
            let place =
                |dice: &mut Dice| [dice.of(4.0, size[0] - 4.0), dice.of(4.0, size[1] - 4.0)];
            let from = place(&mut dice);
            let slot = dice.pick(4) == 0;
            let to = if slot {
                [from[0] + 1.5, from[1] + 0.7]
            } else {
                from
            };
            let wide = [0.8, 0.83, 1.0, 1.3, 2.2, 3.2][dice.pick(6)];
            holes.push(Hole {
                from,
                to,
                wide,
                plated: false,
            });
        }
        let copies = [1 + dice.pick(2), 1 + dice.pick(2)];
        let how = How { copies, ..HOW };
        let board = Board {
            edge: edge_of(size),
            holes: holes.clone(),
            ..Board::default()
        };
        let made = mill(
            &board,
            None,
            &[drill(0.8)],
            Some(&END_MILL),
            &how,
            &mut |_| {},
        )
        .unwrap();
        let too_small = holes.iter().filter(|h| h.wide < 0.9 && h.is_slot()).count();
        assert_eq!(made.left.iter().map(|(_, n)| n).sum::<usize>(), too_small);
        assert!(!made.narrow);
        let (gcode, _) = write::mill("A board", "", &made, &how, None);
        assert_eq!(made.work.last().unwrap().name, "end mill, 1 mm");
        let moves = read(&gcode);
        let names: Vec<&Work> = made.work.iter().collect();
        let cuts: Vec<_> = moves
            .iter()
            .filter(|(_, a, b, fast)| !fast && a[2].min(b[2]) < 0.0)
            .collect();
        for (_, a, b, fast) in &moves {
            // Through the air only where there is none of the board, and never sideways in it.
            assert!(!fast || a[2].min(b[2]) > 0.4 || (a[0], a[1]) == (b[0], b[1]));
        }
        for i in 0..copies[0] {
            for j in 0..copies[1] {
                let corner = [
                    2.0 + i as f64 * (size[0] + 3.0),
                    2.0 + j as f64 * (size[1] + 3.0),
                ];
                let local = |p: Place| [p[0] - corner[0], p[1] - corner[1]];
                let within = |p: Point, by: f64| (0..2).all(|k| p[k] > -by && p[k] < size[k] + by);
                let mut outside = 0.0;
                for (tool, a, b, _) in &cuts {
                    let width = if names[tool - 1].name.starts_with("drill") {
                        0.8
                    } else {
                        1.0
                    };
                    let (p, q) = (local(*a), local(*b));
                    if !within(p, 1.1) && !within(q, 1.1) {
                        continue;
                    }
                    // In a hole, or outside.
                    let hole = holes.iter().any(|h| {
                        let room = (h.wide - width) / 2.0 + if h.wide < 0.9 { 0.05 } else { 0.006 };
                        off(p, h.from, h.to) < room && off(q, h.from, h.to) < room
                    });
                    let clear = [p, q].iter().all(|p| {
                        // Its corners are round for the middle of the tool.
                        let out = [0, 1].map(|k| (-p[k]).max(p[k] - size[k]));
                        out[0].max(0.0).hypot(out[1].max(0.0)) > width / 2.0 - 0.006
                    });
                    assert!(hole || clear, "{seed}: {p:?} {q:?}");
                    if !hole && b[2] < -1.05 && a[2] < -1.05 {
                        outside += (q[0] - p[0]).hypot(q[1] - p[1]);
                    }
                }
                // Three passes below the bridges at most, each round but for these.
                let round = 2.0 * (size[0] + size[1]) + core::f64::consts::PI;
                assert!(outside > round, "{seed}: {outside} {round}");
                let deepest = cuts.iter().filter(|(_, a, b, _)| {
                    let (p, q) = (local(*a), local(*b));
                    a[2] < -1.79
                        && b[2] < -1.79
                        && within(p, 0.6)
                        && within(q, 0.6)
                        && !within(p, 0.4)
                });
                let along: f64 = deepest
                    .map(|(_, a, b, _)| (a[0] - b[0]).hypot(a[1] - b[1]))
                    .sum();
                let bridges = (round / 40.0).round().max(2.0);
                // The tool's own width comes on top of each.
                assert!(
                    along < 2.0 * (round - bridges * 4.0) + 0.1,
                    "{seed}: {along} {round}"
                );
                for h in holes.iter().filter(|h| !(h.wide < 0.9 && h.is_slot())) {
                    let through = cuts.iter().any(|(_, _, b, _)| {
                        b[2] <= -1.8 + 1e-6 && off(local(*b), h.from, h.to) < h.wide / 2.0
                    });
                    assert!(through, "{seed}: {h:?}");
                }
            }
        }
    }
}

/// A place on the front and the same on the back are the same place of the stock, once it is
/// turned over on its pins.
#[test]
fn both_sides_meet() {
    let dot = |x: f64, y: f64| Vec::from([(true, Thing::Stroke([[x, y]; 2], 0.8))]);
    let board = Board {
        copper: [Some(dot(103.0, 207.0)), Some(dot(103.0, 207.0))],
        edge: edge_of([20.0, 15.0])
            .into_iter()
            .map(|line| line.map(|[x, y]| [x + 100.0, y + 200.0]))
            .collect(),
        holes: [Hole {
            from: [103.0, 207.0],
            to: [103.0, 207.0],
            wide: 1.0,
            plated: true,
        }]
        .into(),
    };
    let copper = Copper {
        tool: V_BIT,
        wide: 0.0,
        over: 0.5,
    };
    let no_pins = How { pins: None, ..HOW };
    assert!(
        mill(
            &board,
            Some(&copper),
            &[drill(1.0)],
            Some(&END_MILL),
            &no_pins,
            &mut |_| {}
        )
        .is_err()
    );
    let made = mill(
        &board,
        Some(&copper),
        &[drill(1.0)],
        Some(&END_MILL),
        &HOW,
        &mut |_| {},
    )
    .unwrap();
    let is: Vec<(&str, bool)> = made
        .work
        .iter()
        .map(|w| (w.name.as_str(), w.turned))
        .collect();
    assert_eq!(
        is,
        [
            ("V-bit, 30°", false),
            ("drill, 1 mm", false),
            ("V-bit, 30°", true),
            ("end mill, 1 mm", false)
        ]
    );
    let middle = |k: usize| {
        let cut = made.work[k].moves.iter().filter(|m| m.to[2] < 0.0);
        let room = gerber::room(cut.map(|m| [m.to[0], m.to[1]]));
        [0, 1].map(|i| (room[0][i] + room[1][i]) / 2.0)
    };
    let (front, back) = (middle(0), middle(2));
    let near = |a: f64, b: f64| assert!((a - b).abs() < 0.003, "{a} {b}");
    near(front[0] + back[0], made.stock[0]);
    near(front[1], back[1]);
    let drilled: Vec<Place> = made.work[1]
        .moves
        .iter()
        .map(|m| m.to)
        .filter(|p| p[2] < 0.0)
        .collect();
    near(drilled[0][0], front[0]);
    near(drilled[0][1], front[1]);
    // The pins are where the stock is turned over, and go into what is under it.
    let pins: Vec<&Place> = drilled.iter().filter(|p| p[2] < -5.0).collect();
    assert_eq!(pins.len(), 2);
    for p in pins {
        near(p[0], made.stock[0] / 2.0);
        near(p[2], -5.6);
    }
    let (text, _) = write::mill("Two sides", "FR4, 1.6 mm", &made, &HOW, Some([5, 4]));
    assert!(text.contains("; tool 3 = V-bit, 30°, after turning the stock over\n"));
    assert_eq!(text.matches("BED_MESH_CALIBRATE").count(), 2);
    assert!(!text.contains("SEE_"));

    // With a camera there are no pins: it looks for the two holes, once, when that side begins.
    let by_eye = How {
        pins: Some(Pins {
            width: 1.0,
            deep: 0.0,
            seen: true,
        }),
        ..HOW
    };
    let tools = (&[drill(1.0)], Some(&END_MILL));
    let seen = mill(
        &board,
        Some(&copper),
        tools.0,
        tools.1,
        &by_eye,
        &mut |_| {},
    )
    .unwrap();
    let deepest = |moves: &[crate::Move]| moves.iter().map(|m| m.to[2]).fold(0.0, f64::min);
    assert!((deepest(&seen.work[1].moves) + 2.1).abs() < 1e-9);
    let (text, _) = write::mill("Two sides", "", &seen, &by_eye, Some([5, 4]));
    let [x, y] = [made.stock[0] / 2.0, made.stock[1] - 3.5].map(crate::mill::number);
    let line = format!(
        "\nSEE_STOCK MARK1={x},3.5,1 MARK2={x},{y},1 SAFE=4 FAST=2400\nBED_MESH_CALIBRATE MESH_MIN=6,6 "
    );
    assert_eq!(text.matches(&line).count(), 1, "{line} {text}");
    let (before, after) = text.split_once("SEE_STOCK").unwrap();
    assert!(before.ends_with("M5\nM6 T3\nG0 Z4\n") && after.contains("M6 T4"));
}

/// With cameras the job says what is to be looked at, and the machine works out where it goes.
#[test]
fn what_is_done_by_sight_is_said() {
    let sorts = [Sort {
        thick: 0.5,
        even: true,
    }];
    let tape = Tape {
        sort: 0,
        at: [100.0, 20.0, 2.0],
        way: 90.0,
        apart: 2.0,
        lies: 0.0,
        count: 12,
        hole: Some([2.0, 3.5, 1.5]),
    };
    let base = Base {
        at: [10.0, 5.0, 1.6],
        turn: 90.0,
        marks: [Some([1.0, 2.0, 1.0]), Some([30.0, 20.0, 1.0]), None, None],
    };
    let part = Part {
        sort: 0,
        at: [4.0, 6.0],
        turn: 180.0,
    };
    let jig = Jig {
        up: true,
        down: true,
        waste: Some([50.0, 60.0, 9.0]),
        ..JIG
    };
    let write = |jig: &Jig| {
        put(
            "B",
            &["R".into()],
            &sorts,
            &[tape],
            &[base],
            &[part; 3],
            jig,
        )
        .unwrap()
    };
    let done = write(&jig);
    let looks: Vec<&str> = done
        .text
        .lines()
        .filter(|l| l.starts_with("SEE_"))
        .collect();
    assert_eq!(looks.len(), 6);
    assert!(
        looks[0].starts_with("SEE_BEGIN UP=1 PUMP=1 TURNS=1 SAFE=")
            && looks[0].ends_with(" WASTE=50,60,9")
    );
    assert_eq!(
        looks[1],
        "SEE_BOARD BOARD=1 MARK1=1,2,1 MARK2=30,20,1 X=10 Y=5 Z=1.6 TURN=90"
    );
    // Seen along the tape the holes are on the left. There is one beside every other part, and the
    // last of those is the one to look at, even though only three are wanted.
    assert_eq!(
        looks[2],
        "SEE_TAPE TAPE=1 HOLE=-3.5,2,1.5 LAST=10 X=100 Y=20 Z=2 WAY=90 APART=2 LIES=0 COUNT=12"
    );
    assert_eq!(
        looks[5],
        "SEE_PART TAPE=1 PART=2 BOARD=1 X=4 Y=6 Z=1.6 TURN=180 THICK=0.5 EVEN=1"
    );
    assert!(done.text.contains("; room = "));
    // The needle goes nowhere by itself.
    assert_eq!(done.text.lines().filter(|l| l.starts_with("G1")).count(), 1);
    let blind = write(&Jig { up: false, ..jig });
    assert!(blind.text.contains("UP=0") && blind.text.contains("MARK1"));
    let blind = write(&Jig { down: false, ..jig });
    assert!(!blind.text.contains("MARK1") && !blind.text.contains("HOLE"));
}

#[test]
fn drill_files_are_read() {
    let kicad = "M48\n; DRILL file {KiCad 9.0} date 2026\n; #@! TF.FileFunction,NonPlated,1,2,NPTH\nFMAT,2\nMETRIC\nT1C0.800\nT2C1.000\n%\nG90\nG05\nT1\nX10.5Y-20.25\nT2\nX1.0Y2.0G85X3.0Y2.0\nT0\nM30\n";
    let (all, what) = holes(kicad).unwrap();
    assert_eq!(what, What::Holes(false));
    assert_eq!(all.len(), 2);
    assert_eq!(
        (all[0].from, all[0].wide, all[0].plated),
        ([10.5, -20.25], 0.8, false)
    );
    assert_eq!((all[1].from, all[1].to), ([1.0, 2.0], [3.0, 2.0]));
    // Inches, and without zeros at the end, or in front.
    for (zeros, x) in [("LZ", "X015"), ("TZ", "X15000")] {
        let text = format!("M48\nINCH,{zeros}\nT01C0.0320\n%\nT01\n{x}Y-005\nM30\n");
        let (all, _) = holes(&text).unwrap();
        assert!(
            (all[0].from[0] - 1.5 * 25.4).abs() < 1e-9,
            "{zeros}: {all:?}"
        );
        assert!((all[0].wide - 0.8128).abs() < 1e-9);
    }
    // A slot that is milled.
    let routed = "M48\nMETRIC\nT1C1.0\n%\nT1\nG00X1Y1\nM15\nG01X5.0Y1.0\nM16\nG05\nX9.0Y9.0\nM30\n";
    let (all, _) = holes(&routed.replace("X1Y1", "X1.0Y1.0")).unwrap();
    assert_eq!(all.iter().filter(|h| h.is_slot()).count(), 1);
    assert_eq!(all.len(), 2);
    assert!(holes("M48\nMETRIC\nT1C1.0\n%\nT2\nX1.0Y1.0\n").is_err());
    assert!(holes("M48\nMETRIC\nT1C1.0\n%\nX1.0Y1.0\n").is_err());
}

#[test]
fn what_a_file_is_it_says() {
    let of = |said: &str| {
        Layer::read(&format!("{said}\n%FSLAX46Y46*%\n%MOMM*%\nM02*"))
            .unwrap()
            .what
    };
    assert_eq!(
        of("%TF.FileFunction,Copper,L1,Top*%"),
        What::Copper(Side::Front)
    );
    assert_eq!(
        of("G04 #@! TF.FileFunction,Copper,L2,Bot*"),
        What::Copper(Side::Back)
    );
    assert_eq!(
        of("%TF.FileFunction,Copper,L2,Inr*%"),
        What::Copper(Side::Inner)
    );
    assert_eq!(of("%TF.FileFunction,Profile,NP*%"), What::Edge);
    assert_eq!(of("%TF.FileFunction,Soldermask,Top*%"), What::Other);
    assert_eq!(of("G04 Nothing*"), What::Unsaid);
}

/// Bytes that make no sense are refused, or read as nothing: never does it hang or give up.
#[test]
fn nonsense_is_survived() {
    let good = [
        drawn(&mut Dice(7), [20.0, 15.0]).1,
        "M48\nMETRIC\nT1C0.8\n%\nT1\nX1.0Y2.0\nX1.0Y2.0G85X3.0Y2.0\nR05X1.0\nM30\n".to_string(),
        "%FSLAX24Y24*%%MOIN*%%AMA*1,1,$1+0.1,0,0*4,1,3,0,0,$1,0,0,$1,0,0,45*7,0,0,0.5,0.3,0.1,0*%%ADD10A,0.2*%%SRX2Y2I1J1*%G36*X0Y0D02*G03X1000Y1000I0J1000D01*X0Y0D01*G37*D10*X500D03*%SR*%M02*".to_string(),
    ];
    let mut dice = Dice(5);
    let mut engine = Engine::new();
    for k in 0..3000 {
        let mut bytes = good[k % 3].clone().into_bytes();
        for _ in 0..1 + dice.pick(6) {
            let at = dice.pick(bytes.len().max(1));
            if bytes.is_empty() {
                break;
            }
            match dice.pick(4) {
                0 => bytes[at] = b"%*0123456789XYIJDGM.-,;\n$"[dice.pick(25)],
                1 => drop(bytes.remove(at)),
                2 => bytes.truncate(at.max(1)),
                _ => bytes.insert(at, dice.pick(256) as u8),
            }
        }
        let _ = engine.call(1, &bytes, &mut |_| {});
        let _ = engine.call(6, &bytes, &mut |_| {});
        let _ = engine.call(3, &bytes, &mut |_| {});
    }
}

const JIG: Jig = Jig {
    turns: true,
    switched: true,
    safe: 12.0,
    speed: [6000.0, 600.0],
    accel: 800.0,
    waits: [150.0, 100.0],
    press: 0.1,
    shows: false,
    up: false,
    down: false,
    waste: None,
};

/// Follows the needle with a hand that knows only the G-code: what it takes from where, by how much
/// it turns, and where it puts it.
#[test]
fn every_part_gets_to_its_place() {
    for seed in 1..=200 {
        let mut dice = Dice(5000 + seed);
        let sorts: Vec<Sort> = (0..5)
            .map(|k| Sort {
                thick: dice.of(0.3, 2.5),
                even: k % 2 == 0,
            })
            .collect();
        let tapes: Vec<Tape> = (0..6)
            .map(|k| Tape {
                sort: if k == 5 { dice.pick(4) } else { k },
                at: [dice.of(100.0, 150.0), 10.0 * k as f64, dice.of(0.0, 5.0)],
                way: 90.0 * dice.pick(4) as f64,
                apart: 4.0,
                lies: 90.0 * dice.pick(4) as f64,
                count: dice.pick(12),
                hole: None,
            })
            // One kind is in no tape.
            .filter(|tape| tape.sort != 4)
            .collect();
        let bases: Vec<Base> = (0..1 + dice.pick(3))
            .map(|k| Base {
                at: [30.0 * k as f64, 5.0, 1.6],
                turn: [0.0, 90.0, 12.5][dice.pick(3)],
                marks: [None; 4],
            })
            .collect();
        let parts: Vec<Part> = (0..1 + dice.pick(14))
            .map(|_| Part {
                sort: dice.pick(5),
                at: [dice.of(1.0, 25.0), dice.of(1.0, 25.0)],
                turn: 45.0 * dice.pick(8) as f64,
            })
            .collect();
        let jig = Jig {
            turns: dice.pick(3) != 0,
            switched: dice.pick(4) != 0,
            shows: dice.pick(2) == 0,
            ..JIG
        };
        let names: Vec<String> = (0..5).map(|k| format!("kind {k}")).collect();
        let done = put("Blinky", &names, &sorts, &tapes, &bases, &parts, &jig).unwrap();
        assert!(done.seconds.is_finite());
        let mut at = [f64::NAN, f64::NAN, 0.0, 0.0];
        let (mut on, mut taken): (bool, Option<(usize, usize, f64)>) = (!jig.switched, None);
        let mut next = vec![0; tapes.len()];
        let mut there: Vec<(usize, usize)> = Vec::new();
        let mut looks = jig.shows && done.count > 0;
        let mut last = 0.0;
        for line in done.text.lines() {
            if line == "M0" {
                looks = false;
            }
            if let Some(v) = line.strip_prefix("SET_PIN PIN=vacuum VALUE=") {
                on = v == "1";
                if !on && let Some((k, n, turn)) = taken.take() {
                    // Which part of which board is this?
                    let sort = tapes[k].sort;
                    let mut it = None;
                    for (b, base) in bases.iter().enumerate() {
                        for (p, part) in parts
                            .iter()
                            .enumerate()
                            .filter(|(_, part)| part.sort == sort)
                        {
                            let (sin, cos) = base.turn.to_radians().sin_cos();
                            let to = [
                                base.at[0] + part.at[0] * cos - part.at[1] * sin,
                                base.at[1] + part.at[0] * sin + part.at[1] * cos,
                                base.at[2] + sorts[sort].thick - jig.press,
                            ];
                            if (0..3).all(|i| (to[i] - at[i]).abs() < 0.0011)
                                && !there.contains(&(b, p))
                            {
                                let off = (base.turn + part.turn - tapes[k].lies - (at[3] - turn))
                                    .rem_euclid(if sorts[sort].even { 180.0 } else { 360.0 });
                                let near = if jig.turns { 0.01 } else { 1.01 };
                                assert!(off < near || off > 180.0 - near, "{seed}: {off}");
                                it = Some((b, p));
                            }
                        }
                    }
                    let it = it.unwrap_or_else(|| {
                        panic!("{seed}: number {n} of tape {k} goes nowhere: {at:?}")
                    });
                    there.push(it);
                    // Nothing thicker was put on before.
                    assert!(sorts[sort].thick >= last);
                    last = sorts[sort].thick;
                }
            }
            let Some(moves) = line.strip_prefix("G1 ") else {
                continue;
            };
            let mut to = at;
            for word in moves.split(' ') {
                let v: f64 = word[1..].parse().unwrap();
                if let Some(axis) = "XYZE".find(&word[..1]) {
                    to[axis] = v;
                }
            }
            let across = (0..2).any(|i| (to[i] - at[i]).abs() > 0.0);
            assert!(
                !across || at[2].is_nan() || at[2] == jig.safe && to[2] == jig.safe,
                "{seed}: {line}"
            );
            assert!(to[3].abs() <= 180.0 && (jig.turns || to[3] == 0.0));
            at = to;
            // On a tape, with nothing on the needle.
            if on && !looks && taken.is_none() {
                for (k, tape) in tapes.iter().enumerate() {
                    let (sin, cos) = tape.way.to_radians().sin_cos();
                    let along = next[k] as f64 * tape.apart;
                    let from = [
                        tape.at[0] + along * cos,
                        tape.at[1] + along * sin,
                        tape.at[2],
                    ];
                    if (0..3).all(|i| (from[i] - at[i]).abs() < 0.0011) {
                        taken = Some((k, next[k], at[3]));
                        next[k] += 1;
                        assert!(next[k] <= tape.count);
                        break;
                    }
                }
            }
        }
        if jig.switched {
            assert_eq!(there.len(), done.count, "{seed}");
            assert_eq!(next, done.used);
        }
        assert_eq!(done.count + done.left.len(), bases.len() * parts.len());
        for left in &done.left {
            let sort = parts[left.part].sort;
            match left.why {
                Why::NoTape => assert!(tapes.iter().all(|tape| tape.sort != sort)),
                Why::Turned => assert!(!jig.turns),
                Why::Empty => assert!(tapes.iter().any(|tape| tape.sort == sort)),
            }
        }
    }
}

/// PopCAM's own example, `HeartSparkBar_V2p0.yml`: where its tapes and boards are, and to where it
/// takes the first part of a tape across Y.
#[test]
fn a_jig_as_popcam_has_it() {
    let jig = Jig {
        turns: false,
        switched: false,
        safe: 20.0,
        press: 0.0,
        ..JIG
    };
    let tape = Tape {
        sort: 0,
        at: [173.0, 15.0, 9.0],
        way: 90.0,
        apart: 4.0,
        lies: 90.0,
        count: 20,
        hole: None,
    };
    let base = Base {
        at: [43.0 + 40.0, 47.0 + 30.0, 7.4],
        turn: 90.0,
        marks: [None; 4],
    };
    let part = |x, y, turn| Part {
        sort: 0,
        at: [x, y],
        turn,
    };
    let parts = [
        part(5.0, 2.0, 0.0),
        part(6.0, 2.0, 180.0),
        part(7.0, 2.0, 90.0),
    ];
    let sort = |even| [Sort { thick: 0.0, even }];
    let done = put(
        "Heart",
        &["LED".into()],
        &sort(false),
        &[tape],
        &[base],
        &parts,
        &jig,
    )
    .unwrap();
    assert_eq!(done.count, 1);
    assert!(done.left.iter().all(|left| left.why == Why::Turned));
    assert!(done.text.contains("\nG1 X173 Y15 F6000\n"), "{}", done.text);
    assert!(done.text.contains("\nG1 X81 Y82 F6000\n"), "{}", done.text);
    assert!(!done.text.contains("vacuum") && !done.text.contains(" E1"));
    // A resistor may as well lie the other way round.
    let done = put(
        "Heart",
        &["R".into()],
        &sort(true),
        &[tape],
        &[base],
        &parts,
        &jig,
    )
    .unwrap();
    assert_eq!((done.count, &*done.used), (2, &[2][..]));
    assert!(done.text.contains("\nG1 X173 Y19 F6000\n"));
    // Too low to get over what is there.
    let low = Jig { safe: 9.0, ..jig };
    let tall = [Sort {
        thick: 2.0,
        even: true,
    }];
    assert!(put("", &[], &tall, &[tape], &[base], &parts, &low).is_err());
}
