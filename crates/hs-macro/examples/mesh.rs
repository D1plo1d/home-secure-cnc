// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is made of a bed that was measured, for `tools/klipper/meshes.py`: it reads a line of `[bed_mesh]` settings with
//! `|` between them, the heights in the order in which they are felt, and places to look at, and writes what it felt
//! where, the mesh, and how much is added at those places.

use hs_cnc::{Config, bed_area, bed_spots};
use std::io::{BufRead, stdin};

fn main() {
    let mut lines = stdin().lock().lines().map(|line| line.expect("text"));
    while let Some(settings) = lines.next() {
        let text = settings.replace('|', "\n");
        let numbers = |line: Option<String>| -> Vec<f32> {
            let line = line.expect("a line");
            let all = line.split_whitespace();
            all.map(|n| n.parse().expect("a number")).collect()
        };
        let (felt, looks) = (numbers(lines.next()), numbers(lines.next()));
        let Some((area, faults)) = bed_area(&Config::new(&text)) else {
            println!("refused\n\n");
            continue;
        };
        let area = area.stepped();
        let spots: Vec<_> = bed_spots(&area, &faults).collect();
        let places: Vec<String> = spots
            .iter()
            .map(|(_, [x, y])| format!("{x:.4},{y:.4}"))
            .collect();
        println!("{}", places.join(" "));
        let bed = area.bed();
        let mut heights = vec![(0.0, 0); bed.places()];
        for ((at, _), height) in spots.iter().zip(&felt) {
            heights[*at] = (heights[*at].0 + height, heights[*at].1 + 1);
        }
        let mut heights: Vec<f32> = heights
            .iter()
            .map(|(sum, count)| sum / *count as f32)
            .collect();
        hs_cnc::fill(&mut heights, bed.count.map(usize::from));
        // It is felt by itself if it is not among the others.
        let is_in = |[x, y]: [f32; 2]| {
            let on = |i: usize, at: f32| {
                let more = 0.01 * area.count[i] as f32;
                (area.min[i] - more..=area.max[i] + more).contains(&at)
            };
            on(0, x) && on(1, y)
        };
        let zero = area.zero.filter(|at| is_in(*at));
        if area.zero.is_some() && zero.is_none() {
            let last = felt.last().copied().unwrap_or(0.0);
            heights.iter_mut().for_each(|height| *height -= last);
        }
        let mut all = vec![0.0; hs_cnc::FOLLOWED];
        match bed.mesh(zero, &mut heights, &mut all) {
            Err(why) => println!("{why:?}\n"),
            Ok(mesh) => {
                let [across, along] = mesh.count();
                let shown: Vec<String> = all[..across * along]
                    .iter()
                    .map(|h| format!("{h:.7}"))
                    .collect();
                println!("{}", shown.join(" "));
                let looks = looks.as_chunks::<3>().0.iter();
                let adds: Vec<String> = looks
                    .map(|[x, y, z]| format!("{:.7}", mesh.add(&all, *x, *y, *z)))
                    .collect();
                println!("{}", adds.join(" "));
            }
        }
    }
}
