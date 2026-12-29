// SPDX-License-Identifier: AGPL-3.0-or-later

/// The most places in a row at which a bed is measured.
pub const MESH: usize = 9;

/// How high the bed is at each place of a grid, for the head to follow.
///
/// The head follows it whole near the bed, and less and less further up, so that
/// what is on top comes out flat.
///
/// One with a single row is a belt's: Y goes away from that, at an angle, and Z along it. So it
/// is Y that follows it, all along the belt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mesh {
    /// Where the first place is, X and Y, in millimetres.
    min: [f32; 2],
    /// Places for each millimetre.
    per_mm: [f32; 2],
    count: [usize; 2],
    /// By Y, then X.
    height: [[f32; MESH]; MESH],
    /// Up to where it is followed whole, and from where on not at all.
    fade: [f32; 2],
    /// How much further along it is looked up than the nozzle is, and higher:
    /// [`Self::shift`].
    shift: [f32; 3],
}

impl Mesh {
    /// A bed measured at `count` places from `min` to `max`. `None` if that makes
    /// no sense: it takes two places each way, and no more than [`MESH`], or a single row
    /// for a belt. `fade`:
    /// how high it is followed whole, and from where on not at all; the same twice
    /// for all the way up.
    pub fn new(
        min: [f32; 2],
        max: [f32; 2],
        count: [usize; 2],
        height: [[f32; MESH]; MESH],
        fade: [f32; 2],
    ) -> Option<Self> {
        let sound = (0..2).all(|i| {
            let is_row = i == 1 && count[1] == 1;
            is_row || max[i] - min[i] >= 1.0 && (2..=MESH).contains(&count[i])
        }) && min.iter().all(|at| at.is_finite())
            && height.iter().flatten().all(|h| libm::fabsf(*h) <= 10.0)
            && fade[1] >= fade[0];
        sound.then(|| Self {
            min,
            per_mm: [0, 1].map(|i| match count[i] {
                1 => 0.0,
                count => (count - 1) as f32 / (max[i] - min[i]),
            }),
            count,
            height,
            fade,
            shift: [0.0; 3],
        })
    }

    /// With more places in between, on the curve that goes through all of a row, as many as fit:
    /// of few places far apart straight lines would cut the corners. Klipper does the same.
    #[must_use]
    pub fn curved(mut self) -> Self {
        for axis in 0..2 {
            let count = self.count[axis];
            let more = match count {
                3 => 4,
                4 | 5 => 2,
                _ => 1,
            };
            let new = (count - 1) * more + 1;
            if more == 1 || self.is_belt() && axis == 1 {
                continue;
            }
            for across in 0..self.count[1 - axis] {
                let place = |k: usize| if axis == 0 { (across, k) } else { (k, across) };
                let mut was = [0.0; MESH];
                for (k, was) in was[..count].iter_mut().enumerate() {
                    let (row, column) = place(k);
                    *was = self.height[row][column];
                }
                for k in 0..new {
                    let (row, column) = place(k);
                    let at = k as f32 / more as f32;
                    self.height[row][column] = match k % more {
                        0 => was[k / more],
                        _ => through(&was[..count], at),
                    };
                }
            }
            self.count[axis] = new;
            self.per_mm[axis] *= more as f32;
        }
        self
    }

    /// Has it looked up for a nozzle that is somewhere else than the one that it was measured
    /// for: so much further along X and Y, and so much higher, which counts for how far
    /// up it is followed.
    pub fn shift(&mut self, by: [Option<f32>; 3]) {
        for (shift, by) in self.shift.iter_mut().zip(by) {
            *shift = by.unwrap_or(*shift);
        }
    }

    /// The first and the last place, how many there are each way, how high they are, and how
    /// far up it is followed: what [`Self::new`] takes.
    #[allow(clippy::type_complexity)]
    pub fn parts(&self) -> ([[f32; 2]; 2], [usize; 2], &[[f32; MESH]; MESH], [f32; 2]) {
        let max = [0, 1].map(|i| match self.count[i] {
            1 => self.min[i],
            count => self.min[i] + (count - 1) as f32 / self.per_mm[i],
        });
        ([self.min, max], self.count, &self.height, self.fade)
    }

    /// Whether it is a belt's, which Y follows.
    pub fn is_belt(&self) -> bool {
        self.count[1] == 1
    }

    /// How high the bed is at a place: worked out from the four around it, and
    /// beyond the edge as at the edge.
    pub fn at(&self, x: f32, y: f32) -> f32 {
        let place = |value: f32, i: usize| {
            let last = self.count[i] - 1;
            let along = ((value - self.min[i]) * self.per_mm[i]).clamp(0.0, last as f32);
            let cell = (along as usize).min(last - 1);
            (cell, along - cell as f32)
        };
        let (i, u) = place(x, 0);
        let row = |k: usize| self.height[k][i] * (1.0 - u) + self.height[k][i + 1] * u;
        if self.is_belt() {
            return row(0);
        }
        let (k, v) = place(y, 1);
        row(k) * (1.0 - v) + row(k + 1) * v
    }

    /// How much to add there to the height, which is Z, or Y over a belt.
    pub(crate) fn add(&self, x: f32, y: f32, z: f32) -> f32 {
        let [whole, none] = self.fade;
        let z = if self.is_belt() { y } else { z } + self.shift[2];
        let [x, y] = [x + self.shift[0], y + self.shift[1]];
        let share = if whole == none || z <= whole {
            1.0
        } else if z >= none {
            return 0.0;
        } else {
            (none - z) / (none - whole)
        };
        self.at(x, y) * share
    }

    /// The lowest and the highest place.
    pub fn range(&self) -> [f32; 2] {
        let all = self.height[..self.count[1]]
            .iter()
            .flat_map(|row| &row[..self.count[0]]);
        all.fold([f32::MAX, f32::MIN], |[low, high], h| {
            [low.min(*h), high.max(*h)]
        })
    }
}

/// The curve through these, which are one apart, as Lagrange has it.
fn through(places: &[f32], at: f32) -> f32 {
    let part = |i: usize| {
        let others = (0..places.len()).filter(|k| *k != i);
        others.fold(1.0, |all, k| all * (at - k as f32) / (i as f32 - k as f32))
    };
    let all = places.iter().enumerate();
    all.map(|(i, height)| height * part(i)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn between_places_it_is_in_between() {
        let mut height = [[0.0; MESH]; MESH];
        for (k, row) in height.iter_mut().enumerate() {
            for (i, h) in row.iter_mut().enumerate() {
                *h = 0.1 * i as f32 - 0.05 * k as f32;
            }
        }
        let mesh = Mesh::new([10.0, 20.0], [90.0, 100.0], [5, 3], height, [1.0, 11.0]).unwrap();
        // 20 mm apart one way and 40 the other.
        assert!((mesh.at(30.0, 60.0) - 0.05).abs() < 1e-5);
        assert!((mesh.at(40.0, 40.0) - (0.15 - 0.025)).abs() < 1e-5);
        assert_eq!(mesh.at(-50.0, 0.0), 0.0);
        assert!((mesh.at(200.0, 200.0) - 0.3).abs() < 1e-5);
        assert_eq!(mesh.add(30.0, 20.0, 0.2), mesh.at(30.0, 20.0));
        assert!((mesh.add(30.0, 20.0, 6.0) - 0.05).abs() < 1e-5);
        assert_eq!(mesh.add(30.0, 20.0, 12.0), 0.0);
        let [low, high] = mesh.range();
        assert!((low + 0.1).abs() < 1e-6 && (high - 0.4).abs() < 1e-6);
        assert!(Mesh::new([0.0; 2], [0.0; 2], [5, 5], height, [1.0; 2]).is_none());
        assert!(Mesh::new([0.0; 2], [9.0; 2], [1, 5], height, [1.0; 2]).is_none());
        let belt = Mesh::new([10.0, 3.0], [90.0, 3.0], [5, 1], height, [1.0; 2]).unwrap();
        assert!(belt.is_belt() && !mesh.is_belt());
        assert_eq!(belt.parts().0, [[10.0, 3.0], [90.0, 3.0]]);
        assert_eq!(belt.add(40.0, 200.0, 9000.0), mesh.at(40.0, 20.0));
        assert_eq!(belt.range(), [height[0][0], height[0][4]]);
    }

    #[test]
    fn a_bowl_is_round_with_few_places() {
        let bowl = |x: f32, y: f32| 0.3 * ((x - 0.5) * (x - 0.5) + (y - 0.4) * (y - 0.4));
        for count in [[3, 3], [4, 5], [5, 3], [7, 4], [9, 9]] {
            let mut height = [[0.0; MESH]; MESH];
            for (k, row) in height[..count[1]].iter_mut().enumerate() {
                for (i, h) in row[..count[0]].iter_mut().enumerate() {
                    let share = |i: usize, n: usize| i as f32 / (n - 1) as f32;
                    *h = bowl(share(i, count[0]), share(k, count[1]));
                }
            }
            let mesh = Mesh::new([0.0; 2], [200.0; 2], count, height, [1.0; 2]).unwrap();
            let off = |mesh: &Mesh| {
                let all = (0..=400).map(|k| (k % 20) as f32 * 10.0);
                all.zip((0..=400).map(|k| (k / 20) as f32 * 10.0))
                    .map(|(x, y)| (mesh.at(x, y) - bowl(x / 200.0, y / 200.0)).abs())
                    .fold(0.0, f32::max)
            };
            let curved = mesh.curved();
            // What is left are the straight pieces between the more places that there are now.
            let left: f32 = curved
                .count
                .iter()
                .map(|n| 0.075 / ((n - 1) * (n - 1)) as f32)
                .sum();
            assert!(curved.count.iter().all(|n| *n >= 7), "{count:?}");
            assert!(off(&curved) < left + 1e-6, "{count:?} {}", off(&curved));
            assert_eq!(mesh.curved().parts().0, mesh.parts().0);
        }
        let row = [[0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]; MESH];
        let belt = Mesh::new([0.0; 2], [90.0, 0.0], [3, 1], row, [1.0; 2]).unwrap();
        assert!(belt.curved().is_belt());
        assert!((belt.curved().at(22.5, 0.0) - 0.75).abs() < 1e-5);
    }
}
