// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::spots::fits;
use crate::{Ons, Strand, Which};
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{Kind, Tools};

/// Filament, as it is on a spool.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Material {
    /// What it is made of: `PLA`, `PETG` and so on, in capitals.
    pub kind: String,
    /// Its colour, `#rrggbb`, or nothing if nobody said.
    pub colour: String,
    /// What is special about how it looks: `silk`, `matte` and so on, or nothing.
    pub finish: String,
}

/// How far apart two colours look, from 0 to 765, or `None` if one is none. Red, green and
/// blue count for as much as they do to the eye, about.
fn apart(a: &str, b: &str) -> Option<u32> {
    let read = |colour: &str| {
        let digits = colour.strip_prefix('#').filter(|d| d.len() == 6)?;
        i64::from_str_radix(digits, 16).ok()
    };
    let (a, b) = (read(a)?, read(b)?);
    let of = |colour: i64, i: i64| (colour >> (16 - 8 * i)) & 255;
    let square = |i| (of(a, i) - of(b, i)).pow(2);
    let red = i64::midpoint(of(a, 0), of(b, 0));
    let far = (((512 + red) * square(0)) >> 8) + 4 * square(1) + (((767 - red) * square(2)) >> 8);
    Some(far.isqrt() as u32)
}

impl Material {
    /// Whether this will do where `wanted` is asked for: what that does not say does not
    /// matter. `near`: how far the colour may be from it.
    pub fn serves(&self, wanted: &Self, near: u16) -> bool {
        let same = |a: &str, b: &str| b.is_empty() || a.eq_ignore_ascii_case(b);
        same(&self.kind, &wanted.kind)
            && same(&self.finish, &wanted.finish)
            && (same(&self.colour, &wanted.colour)
                || apart(&self.colour, &wanted.colour).is_some_and(|far| far <= near.into()))
    }

    /// How far off its colour is from one that it serves for: 0 for the very same, or for any.
    pub(crate) fn apart(&self, wanted: &Self) -> u32 {
        apart(&self.colour, &wanted.colour).unwrap_or(0)
    }

    /// How hot the nozzle and the bed should be for it, °C.
    pub fn heat(&self) -> [f32; 2] {
        // By the start of the name, so that `PLA+` and `PA-CF` are known too.
        const KNOWN: [(&str, [f32; 2]); 16] = [
            ("PCTG", [260.0, 80.0]),
            ("PETG", [240.0, 80.0]),
            ("PET", [240.0, 80.0]),
            ("PLA", [210.0, 60.0]),
            ("ABS", [250.0, 100.0]),
            ("ASA", [255.0, 100.0]),
            ("TPU", [225.0, 45.0]),
            ("PC", [280.0, 110.0]),
            ("PA", [265.0, 90.0]),
            ("PVA", [210.0, 60.0]),
            ("PVB", [215.0, 75.0]),
            ("PP", [230.0, 90.0]),
            ("CPE", [255.0, 80.0]),
            ("HIPS", [240.0, 100.0]),
            ("TP", [230.0, 45.0]),
            ("PEBA", [235.0, 45.0]),
        ];
        KNOWN
            .iter()
            .find(|(name, _)| self.kind.starts_with(name))
            .map_or([215.0, 60.0], |(_, heat)| *heat)
    }
}

/// What a file asks of a machine, as [`Scanner`](crate::Scanner) finds it.
/// Zero, or nothing, where the file does not say.
#[derive(Clone, Debug, PartialEq)]
pub struct Needs {
    /// The oldest version of what devices say to each other whose machines know enough to
    /// make it: `proto/shop.proto`.
    pub version: u32,
    /// What it is made with: a print head, a spindle, a laser or a needle.
    pub kind: Kind,
    /// The model it was made for, in the slicer's words.
    pub model: String,
    /// The lowest X, Y and Z it goes to, in the job's coordinates.
    pub min: [f32; 3],
    /// The highest.
    pub max: [f32; 3],
    /// How far from X0 Y0 it goes, which is the middle of a round bed.
    pub reach: f32,
    /// Thickness of a layer, in micrometres.
    pub layer: u16,
    /// Width of the nozzle, in micrometres.
    pub nozzle: u16,
    /// What to print with.
    pub material: Material,
    /// How hot the nozzle and the bed get, °C.
    pub heat: [f32; 2],
    /// Filament it takes, in millimetres.
    pub filament: f32,
    /// Every filament that it prints with, if it says which.
    pub filaments: Vec<Strand>,
    /// How often it goes from one to another.
    pub changes: u32,
    /// It hands the number of a filament to a macro, which nobody can tell from other numbers. So
    /// each has to be where the file has it.
    pub tied: bool,
    /// How long it takes, in seconds.
    pub seconds: u32,
    /// Fastest the spindle turns, turns a minute. Of a laser's job, the highest number behind
    /// an `S`.
    pub spindle: f32,
    /// How many different tools a mill is told to use.
    pub tools: u8,
    /// Where a laser has its beam on: the lowest and the highest X and Y. The head may go
    /// further than that.
    pub lit: Option<[[f32; 2]; 2]>,
    /// What a laser's sheet is, for whoever lays it in.
    pub sheet: String,
    /// What a mill's tools are called, in their order, each on a line.
    pub bits: String,
    /// Which cameras it looks through: 1 for one that looks up at the needle, 2 for one that looks
    /// down, or both added up.
    pub eyes: u8,
}

/// What a person asks for on top of what the file says, for one part.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wish {
    /// This material in place of the file's; nothing for the file's own.
    pub kind: String,
    /// This colour; nothing for any.
    pub colour: String,
    /// Only on this machine.
    pub station: Option<Which>,
    /// Any of these will do, the first one best, in place of `kind` and `colour`. Those of
    /// another kind than a file was sliced for are not for that file.
    pub any: Vec<Material>,
    /// How far a colour may be from the one asked for.
    pub near: u16,
    /// Only on a machine that has it on: nobody is asked to change what is on one.
    pub as_loaded: bool,
    /// For a file with several filaments: these in place of its own, in the order of
    /// [`Needs::filaments`]. One without a kind stands for the file's.
    pub each: Vec<Material>,
    /// A machine with one place for filament may make such a file as well: a person changes it
    /// each time.
    pub by_hand: bool,
}

impl Wish {
    /// How many bytes of words there are in it.
    pub(crate) fn words(&self) -> usize {
        let any = self.any.iter().chain(&self.each);
        let any = any.map(|m| m.kind.len() + m.colour.len() + m.finish.len() + 8);
        self.kind.len() + self.colour.len() + any.sum::<usize>()
    }

    /// Whether it says something that devices of before the end of December 2026 pass over.
    pub(crate) fn is_newer(&self) -> bool {
        !self.any.is_empty() || self.near > 0 || self.as_loaded
    }

    /// What will do for a file of `kind`, the best first.
    pub(crate) fn options(&self, kind: &str) -> Vec<Material> {
        let or = |mine: &str| String::from(if mine.is_empty() { kind } else { mine });
        if self.any.is_empty() {
            return [Material {
                kind: or(&self.kind),
                // The file's own colour is only what the slicer drew it in.
                colour: self.colour.clone(),
                finish: String::new(),
            }]
            .into();
        }
        let suits = |m: &&Material| {
            m.kind.is_empty() || kind.is_empty() || m.kind.eq_ignore_ascii_case(kind)
        };
        let any = self.any.iter().filter(suits);
        any.map(|m| Material {
            kind: or(&m.kind),
            ..m.clone()
        })
        .collect()
    }
}

/// What a machine makes things on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Shape {
    /// A bed or a table with corners.
    #[default]
    Square,
    /// A round bed, with X0 Y0 in the middle: how far it gets from there, in
    /// millimetres.
    Round(f32),
    /// A belt that Z moves: how far it goes on for what was made to fall off, in
    /// millimetres.
    Belt(f32),
}

/// What a machine can do.
#[derive(Clone, Debug, PartialEq)]
pub struct Can {
    /// What it makes things with: a print head, a spindle, a laser, or several of them.
    pub tools: Tools,
    /// Its model, as slicers call it.
    pub model: String,
    /// The lowest X, Y and Z it gets to.
    pub min: [f32; 3],
    /// The highest.
    pub max: [f32; 3],
    /// What it makes things on.
    pub shape: Shape,
    /// Thinnest layer it does well, in micrometres.
    pub finest: u16,
    /// Width of the nozzle on it, in micrometres.
    pub nozzle: u16,
    /// How hot the nozzle and the bed may get, °C.
    pub heat: [f32; 2],
    /// Fastest its spindle turns, turns a minute.
    pub spindle: f32,
    /// Which `S` is its laser's full power.
    pub scale: f32,
    /// Which cameras know how they see it, as in [`Needs::eyes`].
    pub eyes: u8,
}

impl Can {
    /// How hot a printer gets that keeps its own firmware: that sees to it.
    pub const ITS_OWN: [f32; 2] = [f32::INFINITY; 2];

    /// Whether it keeps its own firmware, which knows what it can do and where its ends are.
    pub fn sees_to_itself(&self) -> bool {
        self.heat == Self::ITS_OWN
    }

    /// Whether filament can go into it, if it prints at all.
    pub fn has_head(&self) -> bool {
        self.nozzle > 0 || self.sees_to_itself()
    }

    /// What it would make that with. A file that lays nothing down looks like a mill's, and a machine without a print
    /// head goes by it as a printer does.
    pub fn uses(&self, needs: &Needs) -> Kind {
        let only_moves = needs.kind == Kind::Mill && needs.spindle == 0.0;
        match only_moves && !self.has_head() && self.tools.has(Kind::Printer) {
            true => Kind::Printer,
            false => needs.kind,
        }
    }

    /// Whether what was sliced for this machine can go on another: it is of the same model, and
    /// nothing about it is different.
    pub(crate) fn is_same(&self, other: &Self) -> bool {
        // What it sees with is asked for by the file.
        let eyes = self.eyes;
        !self.model.is_empty()
            && *self
                == Self {
                    eyes,
                    ..other.clone()
                }
    }
}

/// Why a machine will never make something as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Never {
    /// It has not got the tool.
    Kind,
    /// The file is for another model.
    Model,
    /// Asked for on another machine.
    Elsewhere,
    /// It does not fit.
    Size,
    /// It has another nozzle on.
    Nozzle,
    /// It does not do layers that thin.
    Layer,
    /// It does not get that hot.
    Heat,
    /// Its spindle does not turn that fast. A laser's file was written for one whose full power
    /// is another number, and would be too strong.
    Spindle,
    /// It was sliced for other machines.
    Sliced,
    /// It needs something that this machine's software does not know.
    Version,
    /// It prints with more filaments than this machine has room for.
    Filaments,
    /// It has not got the cameras that the file looks through, or they have not learned yet how
    /// they see it.
    Eyes,
}

/// Whether a machine can make something.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Now.
    Ready,
    /// Once this is loaded.
    Load(Material),
    /// Once somebody has loaded this, and nobody is asked to.
    Wait(Material),
    /// Not as it is.
    Never(Never),
}

/// Whether the machine `station` can make what a file needs, with this in it. `goes_on`: also if
/// there is too little of it.
pub fn fit(
    needs: &Needs,
    wish: &Wish,
    station: Which,
    can: &Can,
    on: &Ons<'_>,
    goes_on: bool,
) -> Fit {
    if let Some(why) = never(needs, wish, station, can) {
        return Fit::Never(why);
    }
    if needs.kind != Kind::Printer || !can.has_head() {
        return Fit::Ready;
    }
    fits(needs, wish, can, on, goes_on)
}

fn never(needs: &Needs, wish: &Wish, station: Which, can: &Can) -> Option<Never> {
    let kind = can.uses(needs);
    if needs.version > crate::group::VERSION {
        return Some(Never::Version);
    }
    if !can.tools.has(kind) {
        return Some(Never::Kind);
    }
    if wish.station.is_some_and(|wanted| wanted != station) {
        return Some(Never::Elsewhere);
    }
    if !needs.model.is_empty() && !needs.model.eq_ignore_ascii_case(&can.model) {
        return Some(Never::Model);
    }
    // Whoever sliced it for exactly this one knew where it may go: some of them wipe their
    // nozzle beside the bed. If not, the printer stops it.
    let trusted = can.sees_to_itself() && !needs.model.is_empty();
    let fits = |i: usize| match kind {
        // Slicers write down places on the bed.
        Kind::Printer => needs.min[i] >= can.min[i] - 0.01 && needs.max[i] <= can.max[i] + 0.01,
        // Any other job has a zero of its own: only its size matters.
        Kind::Mill | Kind::Laser | Kind::Needle => {
            needs.max[i] - needs.min[i] <= can.max[i] - can.min[i]
        }
    };
    let round = match can.shape {
        // The corners of a round bed are not there.
        Shape::Round(reach) => needs.reach <= reach + 0.01,
        _ => true,
    };
    if !trusted && (!(0..3).all(fits) || !round) {
        return Some(Never::Size);
    }
    let pushes = kind == Kind::Printer && needs.filament > 0.0;
    if needs.nozzle > 0 && needs.nozzle.abs_diff(can.nozzle) > 20 || pushes && !can.has_head() {
        return Some(Never::Nozzle);
    }
    if needs.layer > 0 && needs.layer < can.finest {
        return Some(Never::Layer);
    }
    if (0..2).any(|i| needs.heat[i] > can.heat[i]) {
        return Some(Never::Heat);
    }
    let most = match kind {
        Kind::Laser => can.scale,
        _ => can.spindle,
    };
    if needs.spindle > most {
        return Some(Never::Spindle);
    }
    if needs.eyes & !can.eyes != 0 {
        return Some(Never::Eyes);
    }
    None
}
