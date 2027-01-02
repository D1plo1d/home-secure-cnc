// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2019 Eric Callahan <arksine.code@gmail.com>
//
// What is in between the places that were measured, and how far up a bed is followed, is as Klipper's
// klippy/extras/bed_mesh.py has it (https://www.klipper3d.org), rewritten in Rust.

/// The most places at which a bed is measured, and the most in a row.
pub const MEASURED: usize = 1600;
/// See [`MEASURED`].
pub const WIDEST: usize = 200;
/// The most of those that it is followed by.
pub const FOLLOWED: usize = 16_384;
/// Of more in a row than these no curve goes through all without going up and down between them.
const FEW: usize = 6;
/// How much a curve through four of them bends, if nobody says so.
const TENSION: f32 = 0.2;

/// What is in between the places of a [`Bed`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve {
    /// How many more there are between two along X, and along Y: `mesh_pps`.
    pub between: [u8; 2],
    /// By how much a curve bends that goes from one to the next by the four nearest, or nothing for
    /// one through all of a row: `algorithm`, `bicubic_tension`.
    pub tension: Option<f32>,
}

impl Curve {
    /// Klipper's, if nobody says otherwise.
    pub const USUAL: Self = Self {
        between: [2; 2],
        tension: None,
    };
    /// Straight lines from one to the next.
    pub const STRAIGHT: Self = Self {
        between: [0; 2],
        tension: None,
    };
}

/// Where a bed was measured, and how it is to be followed. How high it is there is kept elsewhere: by
/// Y, and then by X.
///
/// One with a single row is a belt's: Y goes away from that, at an angle, and Z along it. So it
/// is Y that follows it, all along the belt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bed {
    /// Where the first place is, X and Y, in millimetres.
    pub min: [f32; 2],
    /// And the last.
    pub max: [f32; 2],
    /// How many there are each way.
    pub count: [u16; 2],
    /// What is in between.
    pub curve: Curve,
    /// Up to where it is followed whole, and from where on not at all. The same twice for all the way up.
    pub fade: [f32; 2],
    /// What it is followed to from there on: how high it is on average if nobody says so.
    pub target: Option<f32>,
    /// How much further along it is looked up than the nozzle is, and higher: [`Mesh::shift`].
    pub shift: [f32; 3],
}

/// Why a bed cannot be followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Crooked {
    /// It was measured nowhere, or at too many places, or it is more than a centimetre off.
    Nonsense,
    /// It is too uneven to go from all of it to nothing between those heights.
    Fades,
    /// It is nowhere as high as what it is to be followed to.
    Target,
}

/// How high the bed is everywhere, for the head to follow.
///
/// The head follows it whole near the bed, and less and less further up, so that
/// what is on top comes out flat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mesh {
    bed: Bed,
    /// Places for each millimetre, with those in between, and how many there are.
    per_mm: [f32; 2],
    count: [u16; 2],
    target: f32,
    /// The lowest and the highest of them.
    range: [f32; 2],
    /// There is no room for all that are in between, so they are worked out when the head gets
    /// there, from those that were measured; and how high zero is then.
    sparse: Option<f32>,
}

/// The four places around the head of a [`Mesh`] that works out what is in between, for as long as
/// it stays there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Corners {
    at: [usize; 2],
    heights: [[f32; 2]; 2],
}

/// How the places in between come from the others of a row.
#[derive(Clone, Copy)]
enum Way {
    Through,
    Near(f32),
}

impl Bed {
    /// How many places there are.
    pub fn places(&self) -> usize {
        usize::from(self.count[0]) * usize::from(self.count[1])
    }

    /// Whether it is a belt's, which Y follows.
    pub fn is_belt(&self) -> bool {
        self.count[1] == 1
    }

    fn is_sound(&self) -> bool {
        let is_row = |i: usize| i == 1 && self.count[1] == 1;
        let way = |i: usize| {
            is_row(i)
                || self.max[i] - self.min[i] >= 1.0
                    && (2..=WIDEST).contains(&usize::from(self.count[i]))
        };
        let all = self.min.iter().chain(&self.fade).chain(&self.shift);
        (0..2).all(way)
            && all.chain(&self.target).all(|at| at.is_finite())
            && self.fade[1] >= self.fade[0]
            && (1..=MEASURED).contains(&self.places())
    }

    fn way(&self, count: usize) -> Way {
        match self.curve.tension {
            Some(tension) if count >= 4 => {
                // With three one way and few the other Klipper has it go through all of them.
                let [a, b] = self.count.map(usize::from);
                match a.min(b) < 4 && a.max(b) <= FEW && !self.is_belt() {
                    true => Way::Through,
                    false => Way::Near(tension),
                }
            }
            _ if count > FEW => Way::Near(TENSION),
            _ => Way::Through,
        }
    }

    /// Follows it from what was measured, with room for the places in between. If there is a place that counts as
    /// neither high nor low, that is taken off everywhere, of what was measured too.
    ///
    /// With less room than that, but enough for what was measured, `followed` gets only that, and
    /// what is in between is worked out as it is needed. It comes to the same.
    pub fn mesh(
        &self,
        zero: Option<[f32; 2]>,
        measured: &mut [f32],
        followed: &mut [f32],
    ) -> Result<Mesh, Crooked> {
        let sound = |h: &f32| libm::fabsf(*h) <= 10.0;
        if !self.is_sound() || measured.len() < self.places() {
            return Err(Crooked::Nonsense);
        }
        let measured = &mut measured[..self.places()];
        if !measured.iter().all(sound) {
            return Err(Crooked::Nonsense);
        }
        let had = self.count.map(usize::from);
        // As many in between as there is room for.
        let mut more = self.curve.between.map(|between| usize::from(between) + 1);
        let new = |more: [usize; 2]| [0, 1].map(|i| (had[i] - 1) * more[i] + 1);
        while new(more).iter().product::<usize>() > FOLLOWED {
            if more == [1; 2] {
                return Err(Crooked::Nonsense);
            }
            more = more.map(|more| (more - 1).max(1));
        }
        let [wide, high] = new(more);
        let places = wide * high;
        let is_sparse = followed.len() < places;
        if is_sparse {
            let known = followed.get_mut(..measured.len());
            known.ok_or(Crooked::Nonsense)?.copy_from_slice(measured);
        } else {
            let followed = &mut followed[..wide * high];
            for (k, row) in measured.chunks(had[0]).enumerate() {
                let to = &mut followed[k * more[1] * wide..][..wide];
                for (i, height) in row.iter().enumerate() {
                    to[i * more[0]] = *height;
                }
                between(to, [wide, 1], more[0], self.way(had[0]));
            }
            if had[1] > 1 {
                for i in 0..wide {
                    between(&mut followed[i..], [high, wide], more[1], self.way(had[1]));
                }
            }
        }
        let mut mesh = Mesh {
            bed: *self,
            per_mm: [0, 1].map(|i| match [wide, high][i] {
                1 => 0.0,
                count => (count - 1) as f32 / (self.max[i] - self.min[i]),
            }),
            count: [wide, high].map(|count| count as u16),
            target: 0.0,
            range: [0.0; 2],
            sparse: is_sparse.then_some(0.0),
        };
        if let Some([x, y]) = zero {
            let [dx, dy, _] = self.shift;
            let zero = mesh.at(followed, x - dx, y - dy);
            measured.iter_mut().for_each(|height| *height -= zero);
            match &mut mesh.sparse {
                Some(sparse) => *sparse = zero,
                None => followed[..wide * high]
                    .iter_mut()
                    .for_each(|height| *height -= zero),
            }
        }
        let all = (0..wide * high).map(|at| mesh.height(followed, [at % wide, at / wide]));
        let (range, sum) = all.fold(([f32::MAX, f32::MIN], 0.0_f32), |([low, high], sum), h| {
            ([low.min(h), high.max(h)], sum + h)
        });
        mesh.range = range;
        let [low, high] = mesh.range;
        let [whole, none] = self.fade;
        if none > whole {
            mesh.target = match self.target {
                Some(target) if target != 0.0 && !(low..=high).contains(&target) => {
                    return Err(Crooked::Target);
                }
                Some(target) => target,
                None => libm::rintf(sum / places as f32 * 100.0) / 100.0,
            };
            if none - whole <= low.abs().max(high.abs()) {
                return Err(Crooked::Fades);
            }
        }
        Ok(mesh)
    }
}

/// Fills in what is between every `more`th of a row: `count` places that are `apart`.
fn between(row: &mut [f32], [count, apart]: [usize; 2], more: usize, way: Way) {
    if more == 1 {
        return;
    }
    for k in (0..count).filter(|k| k % more != 0) {
        row[k * apart] = one(|i| row[i * more * apart], count, k, more, way);
    }
}

/// How high the `k`th of a row of `count` places is, every `more`th of which is known.
fn one(known: impl Fn(usize) -> f32, count: usize, k: usize, more: usize, way: Way) -> f32 {
    if k.is_multiple_of(more) {
        return known(k / more);
    }
    let last = (count - 1) / more;
    match way {
        Way::Through => {
            let at = k as f32 / more as f32;
            let part = |i: usize| {
                let others = (0..=last).filter(|k| *k != i);
                others.fold(1.0, |all, k| all * (at - k as f32) / (i as f32 - k as f32))
            };
            (0..=last).map(|i| known(i) * part(i)).sum()
        }
        Way::Near(tension) => {
            let i = k / more;
            let t = (k % more) as f32 / more as f32;
            let [a, b, c, d] = [
                known(i.saturating_sub(1)),
                known(i),
                known(i + 1),
                known((i + 2).min(last)),
            ];
            let (t2, t3) = (t * t, t * t * t);
            b * (2.0 * t3 - 3.0 * t2 + 1.0)
                + c * (3.0 * t2 - 2.0 * t3)
                + tension * (c - a) * (t3 - 2.0 * t2 + t)
                + tension * (d - b) * (t3 - t2)
        }
    }
}

impl Mesh {
    /// Has it looked up for a nozzle that is somewhere else than the one that it was measured
    /// for: so much further along X and Y, and so much higher, which counts for how far
    /// up it is followed.
    pub fn shift(&mut self, by: [Option<f32>; 3]) {
        for (shift, by) in self.bed.shift.iter_mut().zip(by) {
            *shift = by.unwrap_or(*shift);
        }
    }

    /// Where it was measured, and how it is followed.
    pub fn bed(&self) -> &Bed {
        &self.bed
    }

    /// How many places there are each way with those in between.
    pub fn count(&self) -> [usize; 2] {
        self.count.map(usize::from)
    }

    /// Whether it is a belt's, which Y follows.
    pub fn is_belt(&self) -> bool {
        self.bed.is_belt()
    }

    /// What it is followed to from where on it is not followed.
    pub fn target(&self) -> f32 {
        self.target
    }

    /// How high one of the places is, by X and by Y.
    fn height(&self, heights: &[f32], [i, k]: [usize; 2]) -> f32 {
        let [wide, high] = self.count();
        let Some(zero) = self.sparse else {
            return heights[k * wide + i];
        };
        let [across, along] = self.bed.count.map(usize::from);
        let more = |all: usize, had: usize| (all - 1) / (had - 1).max(1);
        let row = |k: usize| {
            let known = |i: usize| heights[k * across + i];
            one(known, wide, i, more(wide, across), self.bed.way(across))
        };
        match self.is_belt() {
            true => row(0) - zero,
            false => one(row, high, k, more(high, along), self.bed.way(along)) - zero,
        }
    }

    /// The same of the four places from `at` on, which are known if the head has not gone elsewhere.
    fn around(
        &self,
        heights: &[f32],
        [i, k]: [usize; 2],
        known: &mut Option<Corners>,
    ) -> [[f32; 2]; 2] {
        if let Some(known) = known.filter(|known| known.at == [i, k] && self.sparse.is_some()) {
            return known.heights;
        }
        // A belt has one row.
        let rows = if self.is_belt() { [k; 2] } else { [k, k + 1] };
        let all = rows.map(|k| [i, i + 1].map(|i| self.height(heights, [i, k])));
        *known = Some(Corners {
            at: [i, k],
            heights: all,
        });
        all
    }

    /// How high the bed is at a place: worked out from the four around it, and
    /// beyond the edge as at the edge. `heights` are those of [`Bed::mesh`].
    pub fn at(&self, heights: &[f32], x: f32, y: f32) -> f32 {
        self.at_near(heights, x, y, &mut None)
    }

    fn at_near(&self, heights: &[f32], x: f32, y: f32, known: &mut Option<Corners>) -> f32 {
        let place = |value: f32, i: usize| {
            let last = usize::from(self.count[i]) - 1;
            let value = value + self.bed.shift[i];
            let along = ((value - self.bed.min[i]) * self.per_mm[i]).clamp(0.0, last as f32);
            let cell = (along as usize).min(last - 1);
            (cell, along - cell as f32)
        };
        let (i, u) = place(x, 0);
        let row = |[a, b]: [f32; 2]| a * (1.0 - u) + b * u;
        if self.is_belt() {
            return row(self.around(heights, [i, 0], known)[0]);
        }
        let (k, v) = place(y, 1);
        let [near, far] = self.around(heights, [i, k], known);
        row(near) * (1.0 - v) + row(far) * v
    }

    /// How much to add there to the height, which is Z, or Y over a belt.
    pub fn add(&self, heights: &[f32], x: f32, y: f32, z: f32) -> f32 {
        self.add_near(heights, [x, y, z], &mut None)
    }

    /// The same, where the four places around the head may be known from the last time. They must not
    /// be of another mesh.
    pub(crate) fn add_near(
        &self,
        heights: &[f32],
        [x, y, z]: [f32; 3],
        known: &mut Option<Corners>,
    ) -> f32 {
        let [whole, none] = self.bed.fade;
        let z = if self.is_belt() { y } else { z } + self.bed.shift[2];
        let share = if whole == none || z < whole {
            1.0
        } else if z >= none {
            return self.target;
        } else {
            (none - z) / (none - whole)
        };
        share * (self.at_near(heights, x, y, known) - self.target) + self.target
    }

    /// The lowest and the highest place.
    pub fn range(&self) -> [f32; 2] {
        self.range
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;

    fn bed(max: [f32; 2], count: [u16; 2]) -> Bed {
        Bed {
            min: [0.0; 2],
            max,
            count,
            curve: Curve::STRAIGHT,
            fade: [1.0; 2],
            target: None,
            shift: [0.0; 3],
        }
    }

    fn made(bed: &Bed, height: impl Fn(usize, usize) -> f32) -> (Mesh, Vec<f32>) {
        let wide = usize::from(bed.count[0]);
        let mut measured: Vec<f32> = (0..bed.places())
            .map(|i| height(i % wide, i / wide))
            .collect();
        let mut followed = vec![0.0; FOLLOWED];
        let mesh = bed.mesh(None, &mut measured, &mut followed).unwrap();
        (mesh, followed)
    }

    #[test]
    fn between_places_it_is_in_between() {
        let height = |i: usize, k: usize| 0.1 * i as f32 - 0.05 * k as f32;
        let area = Bed {
            min: [10.0, 20.0],
            fade: [1.0, 11.0],
            target: Some(0.0),
            ..bed([90.0, 100.0], [5, 3])
        };
        let (mesh, all) = made(&area, height);
        // 20 mm apart one way and 40 the other.
        assert!((mesh.at(&all, 30.0, 60.0) - 0.05).abs() < 1e-5);
        assert!((mesh.at(&all, 40.0, 40.0) - (0.15 - 0.025)).abs() < 1e-5);
        assert_eq!(mesh.at(&all, -50.0, 0.0), 0.0);
        assert!((mesh.at(&all, 200.0, 200.0) - 0.3).abs() < 1e-5);
        assert_eq!(mesh.add(&all, 30.0, 20.0, 0.2), mesh.at(&all, 30.0, 20.0));
        assert!((mesh.add(&all, 30.0, 20.0, 6.0) - 0.05).abs() < 1e-5);
        assert_eq!(mesh.add(&all, 30.0, 20.0, 12.0), 0.0);
        let [low, high] = mesh.range();
        assert!((low + 0.1).abs() < 1e-6 && (high - 0.4).abs() < 1e-6);
        // Further up it is as high as on average, if nobody says otherwise.
        let usual = Bed {
            target: None,
            ..area
        };
        let (mesh, all) = made(&usual, height);
        assert_eq!(mesh.target(), 0.15);
        assert_eq!(mesh.add(&all, 30.0, 20.0, 12.0), 0.15);
        assert!((mesh.add(&all, 30.0, 20.0, 6.0) - 0.125).abs() < 1e-5);

        let row = [0.0, 0.1, 0.2, 0.3, 0.4];
        let wrong = |bed: Bed, heights: &[f32]| {
            let mut measured = heights.to_vec();
            bed.mesh(None, &mut measured, &mut vec![0.0; FOLLOWED])
                .unwrap_err()
        };
        assert_eq!(wrong(bed([0.0; 2], [5, 5]), &[0.0; 25]), Crooked::Nonsense);
        assert_eq!(wrong(bed([9.0; 2], [1, 5]), &row), Crooked::Nonsense);
        assert_eq!(wrong(bed([90.0; 2], [2, 3]), &row), Crooked::Nonsense);
        assert_eq!(
            wrong(bed([90.0; 2], [2, 2]), &[f32::NAN; 4]),
            Crooked::Nonsense
        );
        let fades = |fade, target| Bed {
            fade,
            target,
            ..bed([90.0, 0.0], [5, 1])
        };
        assert_eq!(wrong(fades([1.0, 1.3], None), &row), Crooked::Fades);
        assert_eq!(wrong(fades([1.0, 9.0], Some(0.5)), &row), Crooked::Target);

        let mut belt = bed([90.0, 3.0], [5, 1]);
        belt.min = [10.0, 3.0];
        let (belt, all) = made(&belt, |i, _| row[i]);
        assert!(belt.is_belt() && !mesh.is_belt());
        assert_eq!(belt.add(&all, 40.0, 200.0, 9000.0), 0.15);
        assert_eq!(belt.range(), [0.0, 0.4]);
    }

    /// What Klipper's own code comes to with these is in `tools/klipper/meshes.py`.
    #[test]
    fn a_bowl_is_round_with_few_places() {
        let bowl = |x: f32, y: f32| 0.3 * ((x - 0.5) * (x - 0.5) + (y - 0.4) * (y - 0.4));
        for count in [[3, 3], [4, 5], [5, 3], [6, 4]] {
            let mut area = bed([200.0; 2], count);
            area.curve = Curve::USUAL;
            let share = |i: usize, n: u16| i as f32 / f32::from(n - 1);
            let (mesh, all) = made(&area, |i, k| bowl(share(i, count[0]), share(k, count[1])));
            let off = (0..=400).map(|k| {
                let [x, y] = [k % 20, k / 20].map(|i| i as f32 * 10.0);
                (mesh.at(&all, x, y) - bowl(x / 200.0, y / 200.0)).abs()
            });
            // What is left are the straight pieces between the places that there are now.
            let left: f32 = mesh
                .count()
                .iter()
                .map(|n| 0.075 / ((n - 1) * (n - 1)) as f32)
                .sum();
            let most = off.fold(0.0, f32::max);
            assert!(most < left + 1e-6, "{count:?} {most}");
        }
        let belt = Bed {
            curve: Curve::USUAL,
            ..bed([90.0, 0.0], [3, 1])
        };
        let (belt, all) = made(&belt, |i, _| [0.0, 1.0, 0.0][i]);
        assert!(belt.is_belt() && belt.count() == [7, 1]);
        assert!((belt.at(&all, 15.0, 0.0) - 5.0 / 9.0).abs() < 1e-5);
    }

    #[test]
    fn as_many_places_as_there_is_room_for() {
        let mut area = bed([300.0; 2], [40, 40]);
        area.curve.between = [9, 9];
        let (mesh, all) = made(&area, |i, k| 0.01 * (i as f32 - k as f32));
        // Three between two, instead of nine.
        assert_eq!(mesh.count(), [118; 2]);
        for [x, y] in [[0.0, 0.0], [150.0, 31.0], [299.0, 12.0]] {
            let is = mesh.at(&all, x, y);
            assert!((is - 0.01 * (x - y) * 39.0 / 300.0).abs() < 2e-3, "{is}");
        }
        // Where it counts as zero.
        let mut measured = vec![0.3; 9];
        let nine = bed([200.0; 2], [3, 3]);
        let mut all = vec![0.0; 100];
        let mesh = nine
            .mesh(Some([20.0, 30.0]), &mut measured, &mut all)
            .unwrap();
        assert_eq!((measured[4], mesh.range()), (0.0, [0.0; 2]));
    }

    /// With room for only what was measured it comes to exactly the same everywhere.
    #[test]
    fn without_room_for_what_is_in_between_it_is_the_same() {
        let mut seed = 5u32;
        let mut random = |below: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % below
        };
        for round in 0..300 {
            let mut count = [3 + random(20) as u16, 3 + random(20) as u16];
            if round % 10 == 0 {
                count[1] = 1;
            }
            let area = Bed {
                curve: Curve {
                    between: [1 + random(4) as u8, 1 + random(4) as u8],
                    tension: (random(2) == 0).then_some(0.2),
                },
                fade: if random(2) == 0 {
                    [1.0, 10.0]
                } else {
                    [1.0; 2]
                },
                shift: [random(9) as f32, 0.0, 0.1],
                ..bed([200.0, if count[1] == 1 { 0.0 } else { 180.0 }], count)
            };
            let heights: Vec<f32> = (0..area.places())
                .map(|_| random(2000) as f32 * 2e-4 - 0.2)
                .collect();
            let zero = (random(2) == 0).then_some([31.0, 47.0]);
            let (mut one, mut two) = (heights.clone(), heights);
            let (mut all, mut few) = (vec![0.0; FOLLOWED], vec![0.0; area.places()]);
            let whole = area.mesh(zero, &mut one, &mut all).unwrap();
            let sparse = area.mesh(zero, &mut two, &mut few).unwrap();
            assert!(whole.sparse.is_none() && sparse.sparse.is_some());
            assert_eq!(one, two);
            assert_eq!(whole.range(), sparse.range());
            assert_eq!(whole.target(), sparse.target());
            let mut known = None;
            for _ in 0..200 {
                let [x, y] = [random(230) as f32 - 10.0, random(200) as f32 - 10.0];
                let z = random(120) as f32 * 0.1;
                let is = sparse.add_near(&few, [x, y, z], &mut known);
                assert_eq!(whole.add(&all, x, y, z), is, "{area:?} at {x}, {y}, {z}");
            }
        }
    }
}
