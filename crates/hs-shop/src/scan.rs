// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{Material, Needs, Strand};
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{Kind, Line};

/// The longest line looked at. What slicers have to say is shorter.
const LINE: usize = 200;

/// The room that something takes.
#[derive(Clone, Copy, Debug)]
struct Room {
    min: [f32; 3],
    max: [f32; 3],
    reach: f32,
}

impl Room {
    const NONE: Self = Self {
        min: [f32::MAX; 3],
        max: [f32::MIN; 3],
        reach: 0.0,
    };

    /// It takes an arc too, whose ends it has: as far as that bulges out in between.
    /// `centre`: as seen from `from`.
    fn take_arc(&mut self, from: [f64; 4], to: [f64; 4], centre: [f64; 2], clockwise: bool) {
        let middle = [from[0] + centre[0], from[1] + centre[1]];
        let radius = root(centre[0] * centre[0] + centre[1] * centre[1]);
        let a = [-centre[0], -centre[1]];
        let b = [to[0] - middle[0], to[1] - middle[1]];
        // Against the clock from now on.
        let (a, b) = if clockwise { (b, a) } else { (a, b) };
        let left = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
        let same = (0..2).all(|i| (a[i] - b[i]).abs() < 1e-3);
        for out in [[radius, 0.0], [0.0, radius], [-radius, 0.0], [0.0, -radius]] {
            let on = match left(a, b) >= 0.0 {
                true => left(a, out) >= 0.0 && left(out, b) >= 0.0,
                false => !(left(b, out) > 0.0 && left(out, a) > 0.0),
            };
            if on || same {
                self.take([middle[0] + out[0], middle[1] + out[1], f64::NAN, f64::NAN]);
            }
        }
    }

    /// It takes this place too. An axis that is not a number does not count.
    fn take(&mut self, at: [f64; 4]) {
        for i in 0..3 {
            self.min[i] = self.min[i].min(at[i] as f32);
            self.max[i] = self.max[i].max(at[i] as f32);
        }
        self.reach = self.reach.max(root(at[0] * at[0] + at[1] * at[1]) as f32);
    }
}

/// Reads a G-code file as it arrives and finds out what it needs: from what the
/// slicer wrote in its comments (PrusaSlicer, OrcaSlicer, Bambu Studio,
/// SuperSlicer and Cura), and from where the moves go.
#[derive(Clone, Debug)]
pub struct Scanner {
    line: [u8; LINE],
    len: usize,
    needs: Needs,
    said_seconds: Option<u32>,
    said_filament: Option<f32>,
    at: [f64; 4],
    e_high: f64,
    travelled: f64,
    feed: f64,
    /// The last of `G0` to `G3`.
    motion: Option<u8>,
    relative: bool,
    relative_e: bool,
    inches: bool,
    laid: Room,
    all: Room,
    /// Where a laser would have its beam on.
    lit: Room,
    spins: bool,
    /// Whether a spindle turns, or a laser may light, at this place of the file.
    on: bool,
    /// Whether the file says that it is for a laser.
    is_laser: bool,
    /// Whether it says that it is from the app's own slicer for mills.
    is_mill: bool,
    /// Whether it says that it is for a needle.
    is_needle: bool,
    speed: f32,
    tools: [u16; 16],
    /// The filaments that a print changes to, by their number in the slicer's list, and what
    /// is said about each in there.
    fed: u16,
    /// The one in use, once it has said so, and the one that something was laid down with last.
    /// Those that anything was, in that order, how often it changed, and how much each took.
    tool: Option<u8>,
    laying: Option<u8>,
    order: Vec<u8>,
    changes: u32,
    pushed: [f32; 16],
    kinds: String,
    colours: String,
}

impl Default for Scanner {
    fn default() -> Self {
        Self::new()
    }
}

impl Scanner {
    /// A scanner at the start of a file.
    pub fn new() -> Self {
        Self {
            line: [0; LINE],
            len: 0,
            needs: Needs {
                version: 0,
                kind: Kind::Printer,
                model: String::new(),
                min: [0.0; 3],
                max: [0.0; 3],
                reach: 0.0,
                layer: 0,
                nozzle: 0,
                material: Material::default(),
                heat: [0.0; 2],
                filament: 0.0,
                seconds: 0,
                spindle: 0.0,
                tools: 0,
                lit: None,
                sheet: String::new(),
                bits: String::new(),
                filaments: Vec::new(),
                changes: 0,
                tied: false,
                eyes: 0,
            },
            said_seconds: None,
            said_filament: None,
            at: [0.0; 4],
            e_high: 0.0,
            travelled: 0.0,
            feed: 25.0,
            motion: None,
            relative: false,
            relative_e: false,
            inches: false,
            laid: Room::NONE,
            all: Room::NONE,
            lit: Room::NONE,
            spins: false,
            on: false,
            is_laser: false,
            is_mill: false,
            is_needle: false,
            speed: 0.0,
            tools: [0; 16],
            fed: 0,
            tool: None,
            laying: None,
            order: Vec::new(),
            changes: 0,
            pushed: [0.0; 16],
            kinds: String::new(),
            colours: String::new(),
        }
    }

    /// Takes the next bytes of the file.
    pub fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            if byte == b'\n' {
                self.end_line();
            } else if self.len < LINE {
                self.line[self.len] = byte;
                self.len += 1;
            }
        }
    }

    /// What the file needs, now that all of it has been seen.
    pub fn finish(mut self) -> Needs {
        self.end_line();
        let mut needs = self.needs;
        let material = |which: u8, mut material: Material| {
            let of = |list: &str| -> String {
                let one = list.split([';', ',']).nth(which.into()).unwrap_or("");
                one.trim().trim_matches('"').into()
            };
            let (kind, colour) = (of(&self.kinds), of(&self.colours));
            if !kind.is_empty() {
                material.kind = kind.to_ascii_uppercase();
            }
            if colour.len() == 7 && colour.starts_with('#') {
                material.colour = colour.to_ascii_lowercase();
            }
            material
        };
        if self.order.is_empty() && self.fed != 0 {
            self.order.push(self.fed.trailing_zeros() as u8);
        }
        // Without a word about it, that is the first in the list.
        let first = self.order.first().copied().unwrap_or(0);
        needs.material = material(first, needs.material);
        let mut room = self.laid;
        if self.spins || room.min[0] > room.max[0] {
            room = self.all;
            // A mill has to go down to cut anything. What never does is a laser's job.
            let flat = self.spins && room.min[2] > room.max[2];
            needs.kind = match self.is_laser || flat {
                true => Kind::Laser,
                false => Kind::Mill,
            };
            needs.material = Material::default();
            needs.heat = [0.0; 2];
            self.fed = 0;
        }
        if self.is_needle {
            self.fed = 0;
            // Where it turns its needle it lays nothing down.
            room = self.all;
            (needs.kind, needs.version) = (Kind::Needle, 3);
            (needs.material, needs.heat, self.e_high) = (Material::default(), [0.0; 2], 0.0);
        }
        if needs.eyes != 0 {
            needs.version = 4;
        }
        if needs.kind == Kind::Laser && self.lit.min[0] <= self.lit.max[0] {
            needs.lit = Some([self.lit.min, self.lit.max].map(|[x, y, _]| [x, y]));
        }
        for i in 0..3 {
            if room.min[i] <= room.max[i] {
                (needs.min[i], needs.max[i]) = (room.min[i], room.max[i]);
            }
        }
        needs.reach = room.reach;
        needs.seconds = self.said_seconds.unwrap_or(self.travelled as u32);
        needs.filament = self.said_filament.unwrap_or(self.e_high as f32);
        if self.fed != 0 {
            // The slicer may count what is only wasted in a macro, or in its own way.
            let all: f32 = self
                .order
                .iter()
                .map(|no| self.pushed[usize::from(*no)])
                .sum();
            let share = |no: u8| match all > 0.0 {
                true => self.pushed[usize::from(no)].max(0.0) / all,
                false => 1.0,
            };
            let strand = |no: &u8| Strand {
                no: *no,
                material: material(*no, Material::default()),
                length: share(*no) * needs.filament,
            };
            needs.filaments = self.order.iter().map(strand).collect();
            if needs.has_several() {
                needs.changes = self.changes;
                needs.version = needs.version.max(5);
            }
        }
        needs.tools = self.tools.iter().map(|t| t.count_ones() as u8).sum();
        // The first is in the machine already when the file begins.
        needs.tools = needs.tools.max(needs.bits.lines().count() as u8);
        needs
    }

    fn end_line(&mut self) {
        let line = self.line;
        let text = line[..self.len].trim_ascii();
        self.len = 0;
        if let Some(comment) = text.strip_prefix(b";") {
            if let Ok(comment) = core::str::from_utf8(comment) {
                self.comment(comment.trim());
            }
        } else if text.starts_with(b"SEE_") {
            let has = |what: &[u8]| text.windows(what.len()).any(|all| all == what);
            self.needs.eyes |= u8::from(has(b" UP=1"));
            self.needs.eyes |= 2 * u8::from(has(b" MARK1=") || has(b" HOLE="));
        } else if ties(text) {
            self.needs.tied = true;
        } else if let Ok(line) = Line::read(text) {
            self.command(&line);
        }
    }

    fn comment(&mut self, text: &str) {
        // LightBurn's first line, and that of the app's own.
        self.is_laser |= text.starts_with("LightBurn ") || text == "for a laser cutter";
        self.is_mill |= text == "for a mill";
        self.is_needle |= text == "for a needle";
        let is_ours = self.is_mill || self.is_needle;
        // `key = value` or `key: value`.
        let Some((key, value)) = text.split_once(['=', ':']) else {
            return;
        };
        let (key, value) = (key.trim(), value.trim());
        // Settings for several extruders: the first.
        let first = value.split([';', ',']).next().unwrap_or("").trim();
        let first = first.trim_matches('"');
        let number = |text: &str| -> Option<f32> {
            let end = text
                .find(|c: char| !c.is_ascii_digit() && c != '.')
                .unwrap_or(text.len());
            text[..end].parse().ok()
        };
        let micrometres = |text| number(text).map(|mm| (mm * 1000.0 + 0.5) as u16);
        let needs = &mut self.needs;
        match key {
            "layer_height" | "Layer height" => {
                needs.layer = micrometres(first).unwrap_or(needs.layer);
            }
            "nozzle_diameter" => needs.nozzle = micrometres(first).unwrap_or(needs.nozzle),
            "filament_type" if value.len() < 400 => self.kinds = value.into(),
            "filament_colour" | "extruder_colour"
                // Whichever colour will do has none: `;#c8372d`.
                if value.trim_start_matches(';').starts_with('#') && value.len() < 400 =>
            {
                self.colours = value.into();
            }
            "printer_model" | "TARGET_MACHINE.NAME" => needs.model = first.into(),
            // Where a machine goes that finds its way by cameras: the lowest X, Y and Z, and the
            // highest.
            "room" if is_ours => {
                let mut all = value.split(' ').map_while(|v| v.parse::<f64>().ok());
                while let [Some(x), Some(y), Some(z)] = [all.next(), all.next(), all.next()] {
                    self.all.take([x, y, z, f64::NAN]);
                }
            }
            "sheet" if self.is_laser || is_ours => needs.sheet = value.into(),
            // `tool 2 = ball nose, 3 mm`, of the app's own mill, or what is in which tape of a
            // needle's job. One after the other.
            _ if is_ours && key.starts_with("tool ") => {
                if needs.bits.len() + value.len() < 200 {
                    if !needs.bits.is_empty() {
                        needs.bits.push('\n');
                    }
                    needs.bits += value;
                }
            }
            "filament used [mm]" | "total filament used [mm]" | "total filament length [mm]" => {
                // One number for each extruder.
                self.said_filament = Some(value.split(',').filter_map(|v| number(v.trim())).sum());
            }
            "Filament used" => {
                self.said_filament = number(first).map(|metres| metres * 1000.0);
            }
            "TIME" => self.said_seconds = number(first).map(|s| s as u32),
            "estimated printing time (normal mode)" | "total estimated time" => {
                self.said_seconds = time(value);
            }
            // `; model printing time: 1h 2m; total estimated time: 1h 9m`
            "model printing time" => {
                if let Some((_, rest)) = value.split_once("total estimated time:") {
                    self.said_seconds = time(rest);
                }
            }
            _ => {}
        }
    }

    fn command(&mut self, line: &Line) {
        let scale = if self.inches { 25.4 } else { 1.0 };
        if let Some(feed) = line.number(b'F').filter(|f| *f > 0.0) {
            self.feed = feed * scale / 60.0;
        }
        // Not how fast a fan turns, how hot something gets, or how long to wait.
        let is_about = |&(letter, value): &(u8, f64)| match letter {
            b'M' => (3.0..=5.0).contains(&value),
            b'G' => value != 4.0,
            _ => true,
        };
        if let Some(speed) = line.number(b'S')
            && line.words().iter().all(is_about)
        {
            self.speed = speed as f32;
        }
        for &(letter, value) in line.words() {
            let heat = line.number(b'S').or(line.number(b'R')).unwrap_or(0.0) as f32;
            match (letter, (value * 10.0) as i32) {
                (b'G', 0 | 10 | 20 | 30) => self.motion = Some(value as u8),
                (b'G', 200) => self.inches = true,
                (b'G', 210) => self.inches = false,
                (b'G', 280) => {
                    for i in 0..3 {
                        if line.has(b'X' + i as u8) || line.words().len() == 1 {
                            self.at[i] = 0.0;
                        }
                    }
                    return;
                }
                (b'G', 900) => (self.relative, self.relative_e) = (false, false),
                (b'G', 910) => (self.relative, self.relative_e) = (true, true),
                (b'G', 920) => {
                    if let Some(e) = line.number(b'E') {
                        self.at[3] = e;
                    }
                    return;
                }
                (b'G', 100 | 530 | 382) => return,
                (b'M', 820) => self.relative_e = false,
                (b'M', 830) => self.relative_e = true,
                (b'M', 1040 | 1090) => {
                    self.needs.heat[0] = self.needs.heat[0].max(heat);
                    return;
                }
                (b'M', 1400 | 1900) => {
                    self.needs.heat[1] = self.needs.heat[1].max(heat);
                    return;
                }
                (b'M', 30 | 40) => {
                    (self.spins, self.on) = (true, true);
                    self.needs.spindle = self.needs.spindle.max(self.speed);
                }
                (b'M', 50) => self.on = false,
                (b'M', 60) => {
                    let tool = line.number(b'T').unwrap_or(0.0).clamp(0.0, 255.0) as usize;
                    self.tools[tool / 16] |= 1 << (tool % 16);
                }
                (b'M', _) => return,
                // Bambu Lab's use higher ones for something else.
                (b'T', 0..160) if line.words().len() == 1 => {
                    let tool = value as u8;
                    self.fed |= 1 << tool;
                    if self.tool.replace(tool).is_none() {
                        // What came before was with this one, too.
                        self.pushed[usize::from(tool)] = core::mem::take(&mut self.pushed[0]);
                        self.laying = self.laying.map(|_| tool);
                        self.order.iter_mut().for_each(|no| *no = tool);
                    }
                }
                _ => {}
            }
        }
        let Some(motion) = self.motion else {
            return;
        };
        if self.on {
            self.needs.spindle = self.needs.spindle.max(self.speed);
        }
        let before = self.at;
        for i in 0..4 {
            let letter = b"XYZE"[i];
            if let Some(value) = line.number(letter) {
                let value = value * scale;
                let relative = if i == 3 {
                    self.relative_e
                } else {
                    self.relative
                };
                self.at[i] = if relative { self.at[i] + value } else { value };
            }
        }
        let pushed = self.at[3] - before[3];
        let gone = |i: usize| self.at[i] - before[i];
        let far = {
            let square = gone(0) * gone(0) + gone(1) * gone(1) + gone(2) * gone(2);
            root(square)
        };
        self.travelled += far.max(if far == 0.0 { pushed.abs() } else { 0.0 }) / self.feed;
        self.e_high += pushed;
        let tool = self.tool.unwrap_or(0);
        self.pushed[usize::from(tool)] += pushed as f32;
        let offset = |letter| line.number(letter).unwrap_or(0.0) * scale;
        let centre = [offset(b'I'), offset(b'J')];
        let arc = (motion >= 2 && centre != [0.0; 2]).then_some(centre);
        if let Some(centre) = arc {
            self.all.take_arc(before, self.at, centre, motion == 2);
        }
        if self.on && self.speed > 0.0 && motion > 0 && (far > 0.0 || arc.is_some()) {
            self.lit.take(before);
            self.lit.take(self.at);
            if let Some(centre) = arc {
                self.lit.take_arc(before, self.at, centre, motion == 2);
            }
        }
        if far > 0.0 {
            // Where material is laid matters for a printer: it goes no further than
            // it can on its way there. For a mill, everywhere.
            if pushed > 0.0 {
                if self.laying != Some(tool) {
                    self.changes += u32::from(self.laying.replace(tool).is_some());
                    if !self.order.contains(&tool) {
                        self.order.push(tool);
                    }
                }
                self.laid.take(before);
                self.laid.take(self.at);
            }
            self.all.take([0, 1, 2, 3].map(|i| {
                if i == 3 || gone(i) != 0.0 {
                    self.at[i]
                } else {
                    f64::NAN
                }
            }));
        }
    }
}

/// A square root, good to a part in a million.
pub(crate) fn root(square: f64) -> f64 {
    if square <= 0.0 {
        return 0.0;
    }
    let mut root = f64::from_bits((square.to_bits() >> 1) + (1023 << 51));
    for _ in 0..3 {
        root = 0.5 * (root + square / root);
    }
    root
}

/// Reads `1d 2h 3m 4s`.
fn time(text: &str) -> Option<u32> {
    let mut seconds = 0u32;
    let mut any = false;
    for word in text.split_whitespace() {
        let word = word.trim_end_matches(';');
        let (number, unit) = word.split_at(word.len().checked_sub(1)?);
        let scale = match unit {
            "d" => 86_400,
            "h" => 3_600,
            "m" => 60,
            "s" => 1,
            _ => break,
        };
        seconds = seconds.checked_add(number.parse::<u32>().ok()?.checked_mul(scale)?)?;
        any = true;
    }
    any.then_some(seconds)
}

/// Whether a line hands the number of a filament to a macro: `START_PRINT TOOL=1`, or
/// `PRINT_START T0_TEMP=215 T1_TEMP=0`.
fn ties(text: &[u8]) -> bool {
    let Ok(text) = core::str::from_utf8(text) else {
        return false;
    };
    let text = text.split(';').next().unwrap_or("");
    let mut words = text.split_ascii_whitespace();
    let name = words.next().unwrap_or("").as_bytes();
    let is_word = |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_');
    if !is_word(name.first()) || !is_word(name.get(1)) {
        return false;
    }
    words.any(|word| {
        let Some((key, value)) = word.split_once('=') else {
            return false;
        };
        let key = key.to_ascii_uppercase();
        let has_number = |rest: &str| rest.starts_with(|c: char| c.is_ascii_digit());
        if key.strip_prefix('T').is_some_and(has_number) {
            return true;
        }
        // Higher numbers are how hot one is to be.
        let is_number = value
            .trim_matches('"')
            .parse::<u8>()
            .is_ok_and(|no| no < 16);
        let is_one = key == "T" || key.ends_with("EXTRUDER") || key.contains("TOOL");
        is_number && is_one && !key.contains("CHANGE") && !key.contains("TEMP")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    fn scan(text: &str) -> Needs {
        // In odd pieces, as it arrives.
        let mut scanner = Scanner::new();
        for piece in text.as_bytes().chunks(7) {
            scanner.feed(piece);
        }
        scanner.finish()
    }

    #[test]
    fn reads_what_prusa_and_orca_write() {
        let needs = scan(
            "; generated by PrusaSlicer 2.8\nM140 S60\nG28 ; home all\nM83\nG1 Z0.2 F600\n\
             M109 S215\nG1 X50 Y60 F9000\nG1 X90 Y100 E2.5 F1800\nG1 Z0.4\nG1 X50 E1.5\n\
             ; filament used [mm] = 1234.56\n\
             ; estimated printing time (normal mode) = 1h 2m 5s\n\
             ; filament_colour = #FF8000\n; filament_type = PETG\n; layer_height = 0.15\n\
             ; nozzle_diameter = 0.4,0.4\n; printer_model = MK4\n",
        );
        assert_eq!(needs.kind, Kind::Printer);
        assert_eq!((needs.layer, needs.nozzle), (150, 400));
        assert_eq!(needs.material.kind, "PETG");
        assert_eq!(needs.material.colour, "#ff8000");
        assert_eq!(needs.model, "MK4");
        assert_eq!(needs.seconds, 3725);
        assert_eq!(needs.filament, 1234.56);
        assert_eq!(needs.heat, [215.0, 60.0]);
        assert_eq!(
            (needs.min, needs.max),
            ([50.0, 60.0, 0.2], [90.0, 100.0, 0.4])
        );
        let bambu = scan("; model printing time: 40m; total estimated time: 1h 9m 12s\nG1 X1 E1");
        assert_eq!(bambu.seconds, 4152);
    }

    #[test]
    fn reads_what_cura_writes() {
        let needs = scan(
            ";FLAVOR:Marlin\n;TIME:930\n;Filament used: 1.5m\n;Layer height: 0.2\n\
             ;TARGET_MACHINE.NAME:Creality Ender-3\nM82\nG92 E0\nG1 X10 Y10 E1 F1500\n",
        );
        assert_eq!(needs.seconds, 930);
        assert_eq!(needs.filament, 1500.0);
        assert_eq!(needs.layer, 200);
        assert_eq!(needs.model, "Creality Ender-3");
    }

    #[test]
    fn works_the_rest_out_from_the_moves() {
        let needs = scan("G91\nG1 X30 Y40 E2 F600\nG1 X-30 E1\n");
        // 50 mm and 30 mm at 10 mm/s.
        assert_eq!(needs.seconds, 8);
        assert!((needs.filament - 3.0).abs() < 1e-6);
        assert_eq!(needs.max, [30.0, 40.0, 0.0]);
    }

    #[test]
    fn only_what_is_laid_has_to_fit() {
        // As Cura has it for a Sovol SV06, 220 mm deep.
        let needs = scan(
            "G28\nM83\nG1 X10 Y20 Z0.28 F5000\nG1 X10 Y200 E15 F1500\nG0 X60 Y30 Z0.4\n\
             G1 X90 E1\nG91\nG1 E-2 F2700\nG1 E-2 Z0.2\nG1 X0 Y240 F3000\nG1 Z10\nG90\nG1 X0 Y220\n",
        );
        assert_eq!(
            (needs.min, needs.max),
            ([10.0, 20.0, 0.28], [90.0, 200.0, 0.4])
        );
        assert!((needs.reach - 200.25).abs() < 0.01, "{}", needs.reach);
    }

    #[test]
    fn knows_a_lasers_job() {
        // As LightBurn has it, whose circle goes round by itself.
        let needs = scan(
            "; LightBurn 1.7.03\n; GRBL device profile, absolute coords\n; Bounds: X20 Y20 to X40 Y40\n\
             G00 G17 G40 G21 G54\nG90\nM4\nM8\nG0 X40Y30\nG91\nG3X0Y0I-10S700F1200\nM9\nG1S0\nM5\n\
             G90\nG0 X0Y0\nM106 S900\nM2\n",
        );
        assert_eq!((needs.kind, needs.spindle), (Kind::Laser, 700.0));
        assert_eq!(needs.lit, Some([[20.0, 20.0], [40.0, 40.0]]));
        assert_eq!((needs.min[0], needs.max[1]), (0.0, 40.0));
        // By what it does: it never goes down.
        let needs = scan("M3 S0\nG0 X5 Y5\nG1 X25 S255 F600\nG2 X35 Y15 I10 J0\nG0 X90\nM5\n");
        assert_eq!((needs.kind, needs.spindle), (Kind::Laser, 255.0));
        assert_eq!(needs.lit, Some([[5.0, 5.0], [35.0, 15.0]]));
        assert_eq!(needs.max[0], 90.0);
    }

    #[test]
    fn arcs_bulge() {
        let lit = |arc: &str| scan(&format!("M4 S9\nG0 X10 Y0\n{arc}\n")).lit.unwrap();
        // A quarter, against the clock and with it, round the middle.
        assert_eq!(lit("G3 X0 Y10 I-10 J0"), [[0.0, 0.0], [10.0, 10.0]]);
        assert_eq!(lit("G2 X0 Y10 I-10 J0"), [[-10.0, -10.0], [10.0, 10.0]]);
        assert_eq!(lit("G2 X-10 Y0 I-10 J0"), [[-10.0, -10.0], [10.0, 0.0]]);
        assert_eq!(lit("G3 X-10 Y0 I-10 J0"), [[-10.0, 0.0], [10.0, 10.0]]);
    }

    #[test]
    fn a_mills_tools_have_names() {
        let needs = scan(
            "; for a mill\n;TIME:90\n; sheet = Birch plywood, 9 mm\n; tool 1 = end mill, 6 mm\n\
             ; tool 2 = ball nose, 3 mm\nG21\nG90\nG0 Z5\nM3 S9000\nG1 X5 Z-3 F300\nM5\nM6 T2\nM2",
        );
        assert_eq!((needs.kind, needs.tools), (Kind::Mill, 2));
        assert_eq!(needs.bits, "end mill, 6 mm\nball nose, 3 mm");
        assert_eq!(needs.sheet, "Birch plywood, 9 mm");
    }

    #[test]
    fn knows_what_is_for_a_needle() {
        let needs = scan(
            "; for a needle\n;TIME:42\n; sheet = 2 boards and 1 tape\n; tool 3 = 8 × 10k 0603\nG21\nG90\nM82\n\
             G92 E0\nSET_PIN PIN=vacuum VALUE=1\nG1 Z12 F6000\nG1 X100 Y20 E90 F6000\nG4 P150\nG1 Z1.5 E0\nM2",
        );
        assert_eq!((needs.kind, needs.version), (Kind::Needle, 3));
        assert_eq!((needs.max, needs.min[2]), ([100.0, 20.0, 12.0], 1.5));
        assert_eq!((needs.filament, needs.seconds), (0.0, 42));
        assert_eq!(
            (&*needs.sheet, &*needs.bits),
            ("2 boards and 1 tape", "8 × 10k 0603")
        );
    }

    #[test]
    fn knows_what_is_done_by_sight() {
        let needs = scan(
            "; for a needle\n; room = 20 15 1.6 160 65 25\nG21\nG90\nG1 Z25 F9000\n\
             SEE_BEGIN UP=1 PUMP=1 SAFE=25\nSEE_BOARD BOARD=1 X=10 Y=10 Z=1.6 TURN=0\n\
             SEE_PART TAPE=2 PART=0 BOARD=1 X=30 Y=8\nM2",
        );
        assert_eq!(
            (needs.kind, needs.version, needs.eyes),
            (Kind::Needle, 4, 1)
        );
        assert_eq!(
            (needs.min, needs.max),
            ([20.0, 15.0, 1.6], [160.0, 65.0, 25.0])
        );
        let needs = scan("; for a needle\nG1 Z25\nSEE_TAPE TAPE=1 HOLE=2,3.5,1.5 X=1 Y=1\nM2");
        assert_eq!((needs.version, needs.eyes), (4, 2));
        let needs = scan("; for a mill\nSEE_STOCK MARK1=40,3.5,1 MARK2=40,46,1\nM3 S9\nG1 X9 Z-1");
        assert_eq!((needs.kind, needs.version, needs.eyes), (Kind::Mill, 4, 2));
    }

    #[test]
    fn knows_a_mills_job() {
        let needs = scan(
            "G21 G90\nT1 M6\nM3 S18000\nG0 Z5\nG0 X-10 Y0\nG1 Z-3 F300\nX40 Y25\nT2 M6\nS9000 M3\nG1 X0 Z-6\nM30",
        );
        assert_eq!(needs.kind, Kind::Mill);
        assert_eq!((needs.tools, needs.spindle), (2, 18_000.0));
        assert_eq!(
            (needs.min, needs.max),
            ([-10.0, 25.0, -6.0], [40.0, 25.0, 5.0])
        );
    }

    #[test]
    fn a_number_for_a_macro_ties_a_file() {
        for (line, tied) in [
            ("START_PRINT BED=60 TOOL=1", true),
            ("PRINT_START T0_TEMP=215 T1_TEMP=0", true),
            ("print_start initial_tool=\"0\" bed=60", true),
            ("START_PRINT BED_TEMP=60 EXTRUDER=215", false),
            ("START_PRINT EXTRUDER_TEMP=0 TOOL_TEMP=15", false),
            ("MMU_START TOTAL_TOOLCHANGES=14", false),
            ("ACTIVATE_EXTRUDER EXTRUDER=extruder1", false),
            ("LAYER N=1 ; TOOL=1", false),
            ("M104 T1 S200", false),
            ("T1", false),
        ] {
            assert_eq!(ties(line.as_bytes()), tied, "{line}");
        }
    }

    #[test]
    fn a_print_with_one_of_several_filaments_needs_that_one() {
        let needs = scan(
            "; total filament length [mm] : 2270.05\n; filament_type = PLA;PETG;ABS\n\
             ; filament_colour = #112233;#FF8000;#000000\n; printer_model = Bambu Lab P1S\n\
             T1000\nT1\nG28\nG1 X10 Y10 Z0.2 E1\nT255\n",
        );
        assert_eq!(needs.material.kind, "PETG");
        assert_eq!(needs.material.colour, "#ff8000");
        assert_eq!(
            (needs.filament, needs.model.as_str()),
            (2270.05, "Bambu Lab P1S")
        );
    }

    #[test]
    fn a_filament_may_be_of_any_colour() {
        let needs = scan(
            ";filament_type = PLA;PLA\n;filament_colour = #ffc924;#ffc924\nT0\nG28\nM83\n\
             G1 X10 Y10 Z0.2 E9\nT1\nG1 X20 E9\n;filament_type = PLA;PETG\n\
             ;filament_colour = ;#C8372D\n",
        );
        let said: Vec<_> = needs.filaments.iter().map(|f| &f.material).collect();
        assert_eq!(
            (said[0].kind.as_str(), said[0].colour.as_str()),
            ("PLA", "")
        );
        let second = (said[1].kind.as_str(), said[1].colour.as_str());
        assert_eq!(second, ("PETG", "#c8372d"));
    }
}
