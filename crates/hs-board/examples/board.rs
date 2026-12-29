// SPDX-License-Identifier: AGPL-3.0-or-later

//! Mills a board out of its files, to look at what comes out.
//!
//!     cargo run --release -p hs-board --example board -- <front> <back> <edge> <holes>,<holes> <G-code> <picture>
//!
//! `-` for a file that there is none of. The picture is a PPM for each side.

use hs_board::{Board, Bridges, Copper, Cutter, Drill, How, Layer, Pins, holes, mill};
use hs_mill::Kind;

fn main() {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let text = |name: &String| {
        (name != "-")
            .then(|| String::from_utf8_lossy(&std::fs::read(name).expect(name)).into_owned())
    };
    let layer = |k: usize| text(&all[k]).map(|text| Layer::read(&text).expect("a Gerber file"));
    let mut board = Board {
        copper: [0, 1].map(|k| layer(k).map(|layer| layer.things)),
        edge: layer(2).map(|layer| layer.lines()).unwrap_or_default(),
        ..Board::default()
    };
    for name in all[3].split(',').map(String::from) {
        if let Some(text) = text(&name) {
            board.holes.extend(holes(&text).expect("a drill file").0);
        }
    }
    let wide =
        |name: &str, or: f64| std::env::var(name).map_or(or, |v| v.parse().expect("a number"));
    let tool = Cutter {
        kind: Kind::Vee,
        width: 0.1,
        angle: 30.0,
        depth: wide("DEPTH", 0.1),
        feed: 300.0,
        plunge: 100.0,
        turns: 10_000.0,
        reach: 5.0,
    };
    let cutter = Cutter {
        kind: Kind::Flat,
        width: 1.0,
        angle: 60.0,
        depth: 0.5,
        feed: 200.0,
        plunge: 60.0,
        turns: 10_000.0,
        reach: 6.0,
    };
    let drills = [0.6, 0.8, 1.0].map(|width| Drill {
        width,
        depth: 0.8,
        plunge: 60.0,
        turns: 10_000.0,
        reach: 8.0,
    });
    let how = How {
        thick: 1.6,
        under: 0.2,
        safe: 3.0,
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
    let copper = Copper {
        tool,
        wide: wide("WIDE", 0.4),
        over: 0.6,
    };
    let start = std::time::Instant::now();
    let made = mill(
        &board,
        Some(&copper),
        &drills,
        Some(&cutter),
        &how,
        &mut |_| {},
    );
    let made = made.expect("a board");
    println!("{:.1} s to work out", start.elapsed().as_secs_f64());
    for work in &made.work {
        println!(
            "{} {} {} moves, {:?}",
            work.name,
            work.turned,
            work.moves.len(),
            work.deep
        );
    }
    println!(
        "stock {:?}, board {:?}, joined {:?}, left {:?}, narrow {}",
        made.stock,
        made.board,
        made.joined.len(),
        made.left,
        made.narrow
    );
    for (n, picture) in made.pictures.iter().enumerate() {
        let Some(picture) = picture else { continue };
        const COLOURS: [[u8; 3]; 6] = [
            [255; 3],
            [184, 115, 51],
            [226, 190, 150],
            [40, 90, 60],
            [20; 3],
            [255, 0, 0],
        ];
        let [nx, ny] = picture.size;
        let mut out = format!("P6 {nx} {ny} 255\n").into_bytes();
        for j in (0..ny).rev() {
            for i in 0..nx {
                out.extend(COLOURS[usize::from(picture.dots[j * nx + i])]);
            }
        }
        std::fs::write(format!("{}{n}.ppm", all[5]), out).expect("a file");
    }
}
