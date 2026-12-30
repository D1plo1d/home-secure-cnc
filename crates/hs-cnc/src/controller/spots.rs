// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2019 Eric Callahan <arksine.code@gmail.com>
//
// Which places are felt, and what comes of them where the bed is not to be felt, is as Klipper's
// klippy/extras/bed_mesh.py has it (https://www.klipper3d.org), rewritten in Rust.

//! Where the bed is felt to find out how uneven it is, one place after the other.

use super::Leveling;
use crate::{BedArea, FAULTS};

/// The places that say how high one of a grid is: itself, up to four around a part of the bed that is
/// not to be felt, or none off a round bed's edge.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Spots {
    all: [[f32; 2]; 4],
    count: usize,
}

impl Spots {
    fn add(&mut self, at: [f32; 2]) {
        self.all[self.count] = at;
        self.count += 1;
    }
}

/// Which place of the grid it is, and which of its [`Spots`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Spot {
    pub cell: usize,
    pub which: usize,
}

/// What a grid of places is felt by.
#[derive(Clone, Copy)]
pub(super) struct Grid<'a> {
    pub bed: &'a BedArea,
    pub faults: &'a [Option<[[f32; 2]; 2]>; FAULTS],
}

impl Grid<'_> {
    /// Where a place is in what is known of the bed: by Y, and then by X. It goes to and fro, for the
    /// shortest way.
    pub fn index(&self, cell: usize) -> usize {
        let across = self.bed.count[0];
        let (k, i) = (cell / across, cell % across);
        k * across + if k % 2 == 0 { i } else { across - 1 - i }
    }

    fn cells(&self) -> usize {
        self.bed.count[0] * self.bed.count[1]
    }

    fn is_inside(&self, at: [f32; 2]) -> bool {
        let BedArea { min, max, .. } = self.bed;
        match self.bed.round {
            None => (0..2).all(|i| (min[i] - 1e-3..=max[i] + 1e-3).contains(&at[i])),
            Some(radius) => {
                let [x, y] = [0, 1].map(|i| at[i] - (min[i] + max[i]) / 2.0);
                let far = radius + 1e-3;
                x * x + y * y <= far * far
            }
        }
    }

    /// Where it counts as zero, if that is felt by itself, as it is not among the others.
    fn alone(&self) -> Option<[f32; 2]> {
        let BedArea {
            min,
            max,
            zero,
            count,
            ..
        } = self.bed;
        // By as much further as the last place is away from where the settings have it, for hundredths.
        let more = |i: usize| 0.01 * count[i] as f32;
        let is_on =
            |at: &[f32; 2]| (0..2).all(|i| (min[i] - more(i)..=max[i] + more(i)).contains(&at[i]));
        zero.filter(|at| !is_on(at))
    }

    fn spots(&self, cell: usize) -> Spots {
        let mut out = Spots::default();
        let BedArea {
            min, max, count, ..
        } = self.bed;
        if cell == self.cells() {
            if let Some(at) = self.alone() {
                out.add(at);
            }
            return out;
        }
        let index = self.index(cell);
        let at = [(index % count[0], 0), (index / count[0], 1)].map(|(i, axis)| {
            let share = i as f32 / (count[axis] - 1).max(1) as f32;
            min[axis] + share * (max[axis] - min[axis])
        });
        if !self.is_inside(at) {
            return out;
        }
        let is_in =
            |[a, b]: &&[[f32; 2]; 2]| (0..2).all(|i| (a[i] - 1e-3..=b[i] + 1e-3).contains(&at[i]));
        let Some([low, high]) = self.faults.iter().flatten().find(is_in) else {
            out.add(at);
            return out;
        };
        let [x, y] = at;
        let mut around = [[low[0], y], [x, low[1]], [x, high[1]], [high[0], y]];
        if cell / count[0] % 2 == 1 {
            around.swap(0, 3);
        }
        around
            .into_iter()
            .filter(|at| self.is_inside(*at))
            .for_each(|at| out.add(at));
        out
    }

    /// The first one from there on that there is.
    pub fn from(&self, mut spot: Spot) -> Option<(Spot, [f32; 2])> {
        while spot.cell <= self.cells() {
            let spots = self.spots(spot.cell);
            if spot.which < spots.count {
                return Some((spot, spots.all[spot.which]));
            }
            spot = Spot {
                cell: spot.cell + 1,
                which: 0,
            };
        }
        None
    }

    /// So many further on.
    pub fn after(&self, mut spot: Spot, count: usize) -> Option<(Spot, [f32; 2])> {
        for _ in 0..count {
            spot = self.from(spot)?.0;
            spot.which += 1;
        }
        self.from(spot)
    }
}

/// Where a bed is felt, one place after the other, and for which of a grid each is: by Y, and then by X.
pub fn bed_spots(
    bed: &BedArea,
    faults: &[Option<[[f32; 2]; 2]>; FAULTS],
) -> alloc::vec::Vec<(usize, [f32; 2])> {
    let grid = Grid { bed, faults };
    let mut out = alloc::vec::Vec::new();
    let mut spot = Spot::default();
    while let Some((at, place)) = grid.from(spot)
        && at.cell < grid.cells()
    {
        out.push((grid.index(at.cell), place));
        spot = Spot {
            which: at.which + 1,
            ..at
        };
    }
    out
}

impl Leveling {
    /// It is so high at the spot where it is now, if that is known. Says how high the place that this is for is, once
    /// all are known that say so.
    pub(super) fn saw(&mut self, grid: Grid<'_>, height: f32) -> Option<(usize, f32)> {
        if height.is_finite() {
            self.sum = (self.sum.0 + height, self.sum.1 + 1);
        }
        let was = self.spot.cell;
        self.spot.which += 1;
        let next = grid.from(self.spot).map_or(
            Spot {
                cell: grid.cells() + 1,
                which: 0,
            },
            |(spot, _)| spot,
        );
        self.spot = next;
        if next.cell == was {
            return None;
        }
        let (sum, count) = core::mem::take(&mut self.sum);
        Some((
            was,
            if count > 0 {
                sum / count as f32
            } else {
                f32::NAN
            },
        ))
    }
}

/// What was measured, with places that could not be felt as high as those beside them: of a row the
/// first and the last count for what is beyond them, as for a round bed with Klipper, and of rows without any the
/// nearest that has some. `false` if nothing was felt at all.
pub fn fill(heights: &mut [f32], [across, along]: [usize; 2]) -> bool {
    let is_known = |row: &[f32]| row.iter().any(|height| height.is_finite());
    let mut known = [false; crate::WIDEST];
    for (row, known) in heights.chunks_mut(across).zip(&mut known) {
        *known = is_known(row);
        let mut last = row.iter().copied().find(|height| height.is_finite());
        for i in 0..across {
            match row[i].is_finite() {
                true => last = Some(row[i]),
                false => {
                    // Between two it is the nearer one.
                    let next = row[i..].iter().position(|height| height.is_finite());
                    let before = row[..i].iter().rposition(|height| height.is_finite());
                    if let (Some(next), Some(before)) = (next, before)
                        && next < i - before
                    {
                        last = Some(row[i + next]);
                    }
                    row[i] = last.unwrap_or(f32::NAN);
                }
            }
        }
    }
    for k in (0..along).filter(|k| !known[*k]) {
        let near = (0..along).filter(|other| known[*other]);
        let Some(from) = near.min_by_key(|other| other.abs_diff(k)) else {
            return false;
        };
        heights.copy_within(from * across..(from + 1) * across, k * across);
    }
    true
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use hs_motion::Curve;
    use std::vec::Vec;

    fn area(max: [f32; 2], count: [usize; 2]) -> BedArea {
        BedArea {
            min: [0.0; 2],
            max,
            count,
            fade: [0.0; 2],
            across: [5.0, 50.0],
            zero: None,
            curve: Curve::USUAL,
            target: None,
            round: None,
        }
    }

    fn all(grid: Grid<'_>) -> Vec<([f32; 2], usize)> {
        let mut out = Vec::new();
        let mut spot = Spot::default();
        while let Some((at, place)) = grid.from(spot) {
            out.push((place, grid.index(at.cell)));
            spot = Spot {
                which: at.which + 1,
                ..at
            };
        }
        out
    }

    #[test]
    fn it_goes_round_what_is_not_to_be_felt() {
        let mut bed = area([200.0, 100.0], [3, 2]);
        bed.zero = Some([210.0, 50.0]);
        let mut faults = [None; FAULTS];
        faults[0] = Some([[90.0, 80.0], [120.0, 130.0]]);
        let grid = Grid {
            bed: &bed,
            faults: &faults,
        };
        // The second row goes the other way, and so what is beside the magnet does. There is no bed above it.
        let wanted = [
            ([0.0, 0.0], 0),
            ([100.0, 0.0], 1),
            ([200.0, 0.0], 2),
            ([200.0, 100.0], 5),
            ([120.0, 100.0], 4),
            ([100.0, 80.0], 4),
            ([90.0, 100.0], 4),
            ([0.0, 100.0], 3),
        ];
        let places = all(grid);
        assert_eq!(places[..8], wanted);
        assert_eq!((places.len(), places[8].0), (9, [210.0, 50.0]));
        let (spot, at) = grid.after(Spot { cell: 3, which: 0 }, 2).unwrap();
        assert_eq!((spot, at), (Spot { cell: 4, which: 1 }, [100.0, 80.0]));
        assert!(grid.after(Spot::default(), 9).is_none());
    }

    #[test]
    fn a_round_bed_has_no_corners() {
        let mut bed = area([100.0; 2], [5; 2]);
        bed.round = Some(50.0);
        let grid = Grid {
            bed: &bed,
            faults: &[None; FAULTS],
        };
        let places = all(grid);
        assert_eq!(places.len(), 13);
        assert_eq!(places[0], ([50.0, 0.0], 2));
        let mut heights = [f32::NAN; 25];
        for (at, index) in places {
            heights[index] = at[0];
        }
        assert!(fill(&mut heights, [5, 5]));
        assert_eq!(heights[..5], [50.0; 5]);
        assert_eq!(heights[5..10], [25.0, 25.0, 50.0, 75.0, 75.0]);
        // A row without any is as the one beside it.
        heights[5..10].fill(f32::NAN);
        assert!(fill(&mut heights, [5, 5]));
        assert_eq!(heights[5..10], [50.0; 5]);
        assert!(!fill(&mut [f32::NAN; 4], [2, 2]));
    }
}
