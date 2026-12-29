// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is on the table of a machine that is not there: boards, tapes with parts in them, holes
//! and marks, and a needle that takes the parts and puts them down. And what cameras see of it,
//! one that looks up at the needle and one that looks down beside it.
//!
//! It knows where everything really is, which is never quite where a job has it.

type Spot = [f64; 2];

/// A camera. It looks straight, but its picture may be turned.
#[derive(Clone, Copy, Debug)]
pub struct Lens {
    /// Whether it looks up. Then `at` is where it stands. Otherwise it goes with the needle, and
    /// that is how far beside it.
    pub up: bool,
    /// See [`Self::up`].
    pub at: Spot,
    /// For one that looks up: at which height something is sharp. For the other: how much higher
    /// than that the needle is then.
    pub sharp: f64,
    /// Dots to a millimetre, and by how much the picture is turned, in degrees.
    pub scale: f64,
    /// See [`Self::scale`].
    pub turn: f64,
    /// How much further out than it should be something is at the edge, as a share.
    pub bent: f64,
    /// Dots across and down.
    pub size: [usize; 2],
    /// How much brightness changes from dot to dot for no reason.
    pub noise: f64,
}

/// Something flat with corners, or round: how bright it is.
#[derive(Clone, Copy, Debug)]
pub struct Flat {
    /// Its middle.
    pub at: Spot,
    /// If only one of these is there it is that wide and round.
    pub size: [f64; 2],
    /// Against the clock, in degrees.
    pub turn: f64,
    /// From 0 to 255.
    pub bright: f64,
}

/// Where a part is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Is {
    /// On something.
    Lying,
    /// On the needle: how far its middle is from that, and how it is turned, if the needle is
    /// turned by nothing.
    Hanging,
    /// Nothing holds it any more, and it is nowhere of use.
    Gone,
}

/// A part.
#[derive(Clone, Copy, Debug)]
pub struct Part {
    /// Where it is.
    pub is: Is,
    /// Its middle.
    pub at: Spot,
    /// Against the clock, in degrees.
    pub turn: f64,
    /// How high its top is while it lies.
    pub top: f64,
    /// How long and how wide.
    pub size: [f64; 2],
    /// How thick.
    pub thick: f64,
    /// If it is a piece of white paper with a dark round mark on it: how wide that is.
    pub mark: f64,
    /// How often it was put down.
    pub put: u32,
}

/// All of it. Heights are the machine's.
#[derive(Clone, Debug, Default)]
pub struct Jig {
    /// What lies there and is not taken, the uppermost first.
    pub flats: Vec<Flat>,
    /// What the needle can take.
    pub parts: Vec<Part>,
    /// How far the tip is from what it turns about.
    pub round: Spot,
    /// How high the table is. What is let go of far above that is gone.
    pub lowest: f64,
    /// For what is not the same every time.
    pub dice: u64,
}

fn turned([x, y]: Spot, angle: f64) -> Spot {
    let (sin, cos) = angle.to_radians().sin_cos();
    [x * cos - y * sin, x * sin + y * cos]
}

fn is_on([x, y]: Spot, at: Spot, size: [f64; 2], turn: f64) -> bool {
    let [x, y] = [x - at[0], y - at[1]];
    if size[1] == 0.0 {
        return x * x + y * y <= size[0] * size[0] / 4.0;
    }
    let [x, y] = turned([x, y], -turn);
    2.0 * x.abs() <= size[0] && 2.0 * y.abs() <= size[1]
}

impl Jig {
    /// Where the tip of the needle is.
    fn tip(&self, [x, y, _, e]: [f64; 4]) -> Spot {
        let [u, v] = turned(self.round, e);
        [x + u, y + v]
    }

    /// Which part hangs on the needle.
    pub fn hangs(&self) -> Option<usize> {
        self.parts.iter().position(|part| part.is == Is::Hanging)
    }

    /// The machine is there, and has its vacuum on or not.
    pub fn tick(&mut self, at: [f64; 4], vacuum: bool) {
        let tip = self.tip(at);
        let hangs = self.hangs();
        if let (Some(i), false) = (hangs, vacuum) {
            let part = &mut self.parts[i];
            let [x, y] = turned(part.at, at[3]);
            (part.at, part.turn) = ([at[0] + x, at[1] + y], part.turn + at[3]);
            // What is let go of high above everything falls somewhere.
            let bottom = at[2] - part.thick;
            (part.top, part.put, part.is) = (at[2], part.put + 1, Is::Lying);
            if bottom > self.lowest + 6.0 {
                part.is = Is::Gone;
            }
        }
        if vacuum && hangs.is_none() {
            let there = |part: &Part| {
                part.is == Is::Lying
                    && at[2] <= part.top + 0.03
                    && is_on(tip, part.at, part.size, part.turn)
            };
            if let Some(part) = self.parts.iter_mut().find(|part| there(part)) {
                assert!(at[2] > part.top - 0.5, "the needle is pushed into a part");
                let off = [part.at[0] - at[0], part.at[1] - at[1]];
                (part.at, part.turn) = (turned(off, -at[3]), part.turn - at[3]);
                part.is = Is::Hanging;
            }
        }
    }

    fn noise(&mut self) -> f64 {
        self.dice = self
            .dice
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.dice >> 40) as f64 / f64::from(1 << 23)) - 1.0
    }

    /// How far what a camera looks at is from where it is sharp. `height`: of what a camera that
    /// looks down has below it.
    pub fn unsharp(&self, lens: &Lens, at: [f64; 4], height: f64) -> f64 {
        match lens.up {
            true => {
                let thick = self.hangs().map_or(0.0, |i| self.parts[i].thick);
                at[2] - thick - lens.sharp
            }
            false => at[2] - height - lens.sharp,
        }
    }

    /// What a camera sees while the machine is there: how bright each dot is, row by row.
    pub fn look(&mut self, lens: &Lens, at: [f64; 4]) -> Vec<u8> {
        let [w, h] = lens.size;
        let middle = match lens.up {
            true => lens.at,
            false => [at[0] + lens.at[0], at[1] + lens.at[1]],
        };
        let half = [(w - 1) as f64 / 2.0, (h - 1) as f64 / 2.0];
        let wide = half[0].hypot(half[1]);
        let near = |spot: Spot, size: [f64; 2]| {
            let far = (spot[0] - middle[0]).hypot(spot[1] - middle[1]);
            far < wide / lens.scale * 1.1 + size[0].hypot(size[1]) / 2.0
        };
        // What there is to be seen, the uppermost first: where, how large, how turned, how bright,
        // and how bright its ends are.
        let mut all: Vec<(Spot, [f64; 2], f64, f64, f64)> = Vec::new();
        let mut part = |part: &Part, at: Spot, turn: f64| {
            if part.mark > 0.0 {
                all.push((at, [part.mark, 0.0], 0.0, 25.0, 25.0));
                all.push((at, part.size, turn, 225.0, 225.0));
            } else {
                all.push((at, part.size, turn, 95.0, 220.0));
            }
        };
        if lens.up {
            let tip = self.tip(at);
            if let Some(i) = self.hangs() {
                let hangs = &self.parts[i];
                let [x, y] = turned(hangs.at, at[3]);
                part(hangs, [at[0] + x, at[1] + y], hangs.turn + at[3]);
            }
            let axis = [at[0], at[1]];
            all.push((tip, [0.35, 0.0], 0.0, 30.0, 30.0));
            all.push((tip, [0.9, 0.0], 0.0, 165.0, 165.0));
            all.push((axis, [5.0, 0.0], 0.0, 105.0, 105.0));
            all.push((axis, [9.0, 0.0], 0.0, 50.0, 50.0));
        } else {
            let lies = self.parts.iter().filter(|part| part.is == Is::Lying);
            lies.for_each(|lies| part(lies, lies.at, lies.turn));
            let flats = self.flats.iter();
            all.extend(flats.map(|f| (f.at, f.size, f.turn, f.bright, f.bright)));
        }
        all.retain(|(at, size, ..)| near(*at, *size));
        let bright = |spot: Spot| {
            for (at, size, turn, bright, ends) in &all {
                if is_on(spot, *at, *size, *turn) {
                    let [x, _] = turned([spot[0] - at[0], spot[1] - at[1]], -turn);
                    let is_end = size[1] > 0.0 && x.abs() > 0.32 * size[0];
                    return if is_end { *ends } else { *bright };
                }
            }
            // The table, or the ceiling, which is not as bright everywhere.
            60.0 + 1.5 * (spot[0] - middle[0]) - (spot[1] - middle[1])
        };
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let mut sum = 0.0;
                for (dx, dy) in [(-0.25, -0.25), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)] {
                    let dot = [x as f64 + dx - half[0], y as f64 + dy - half[1]];
                    let out = dot[0].hypot(dot[1]) / wide;
                    let share = (1.0 - lens.bent * out * out) / lens.scale;
                    let [u, v] = turned([dot[0] * share, dot[1] * share], -lens.turn);
                    let v = if lens.up { v } else { -v };
                    sum += bright([middle[0] + u, middle[1] + v]);
                }
                let noise = lens.noise * self.noise();
                out.push((sum / 4.0 + noise).clamp(0.0, 255.0) as u8);
            }
        }
        out
    }
}
