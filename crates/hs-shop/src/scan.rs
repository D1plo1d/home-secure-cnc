// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{Material, Needs};
use alloc::string::String;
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
    motion: bool,
    relative: bool,
    relative_e: bool,
    inches: bool,
    laid: Room,
    all: Room,
    spins: bool,
    speed: f32,
    tools: [u16; 16],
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
            },
            said_seconds: None,
            said_filament: None,
            at: [0.0; 4],
            e_high: 0.0,
            travelled: 0.0,
            feed: 25.0,
            motion: false,
            relative: false,
            relative_e: false,
            inches: false,
            laid: Room::NONE,
            all: Room::NONE,
            spins: false,
            speed: 0.0,
            tools: [0; 16],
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
        let mut room = self.laid;
        if self.spins || room.min[0] > room.max[0] {
            room = self.all;
            needs.kind = Kind::Mill;
            needs.material = Material::default();
            needs.heat = [0.0; 2];
        }
        for i in 0..3 {
            if room.min[i] <= room.max[i] {
                (needs.min[i], needs.max[i]) = (room.min[i], room.max[i]);
            }
        }
        needs.reach = room.reach;
        needs.seconds = self.said_seconds.unwrap_or(self.travelled as u32);
        needs.filament = self.said_filament.unwrap_or(self.e_high as f32);
        needs.tools = self.tools.iter().map(|t| t.count_ones() as u8).sum();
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
        } else if let Ok(line) = Line::read(text) {
            self.command(&line);
        }
    }

    fn comment(&mut self, text: &str) {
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
            "filament_type" => needs.material.kind = first.to_ascii_uppercase(),
            "filament_colour" | "extruder_colour" if first.len() == 7 && first.starts_with('#') => {
                needs.material.colour = first.to_ascii_lowercase();
            }
            "printer_model" | "TARGET_MACHINE.NAME" => needs.model = first.into(),
            "filament used [mm]" | "total filament used [mm]" => {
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
        if let Some(speed) = line.number(b'S') {
            self.speed = speed as f32;
        }
        for &(letter, value) in line.words() {
            let heat = line.number(b'S').or(line.number(b'R')).unwrap_or(0.0) as f32;
            match (letter, (value * 10.0) as i32) {
                (b'G', 0 | 10 | 20 | 30) => self.motion = true,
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
                    self.spins = true;
                    self.needs.spindle = self.needs.spindle.max(self.speed);
                }
                (b'M', 60) => {
                    let tool = line.number(b'T').unwrap_or(0.0).clamp(0.0, 255.0) as usize;
                    self.tools[tool / 16] |= 1 << (tool % 16);
                }
                (b'M', _) => return,
                _ => {}
            }
        }
        if !self.motion {
            return;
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
        if far > 0.0 {
            // Where material is laid matters for a printer: it goes no further than
            // it can on its way there. For a mill, everywhere.
            if pushed > 0.0 {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
