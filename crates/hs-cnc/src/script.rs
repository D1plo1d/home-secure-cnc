// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the controller has to do with macros: Klipper's `[gcode_macro]`.
//!
//! Working one out takes a language of its own, and memory (`crates/hs-macro`), which the core
//! with the motors does without. The controller knows their names only. When a job comes to
//! one it says so ([`Ask`]), and somebody else gives it the lines that this comes to
//! ([`Answer`]).

use crate::{
    ByCarriage, CARRIAGES, EXTRAS, EXTRUDERS, Ended, OUT, Object, Retraction, SCALES, State,
    Status, Thickness, Told, Turned, Weather, Weight,
};
use hs_motion::{AXES, Pace, Room};

/// The longest line read, comment aside.
pub(crate) const LINE: usize = 512;
/// The most bytes of lines in one [`Answer`].
pub const LINES: usize = 1024;
/// The most names of macros.
pub const NAMES: usize = 256;

/// The first word of a line, as Klipper takes it: letters, and what is behind them up to the
/// next letter. A line's number is not it.
pub fn command(line: &[u8]) -> &[u8] {
    let is_letter = |b: u8| b.is_ascii_alphabetic() || b == b'_';
    let end = line.iter().position(|b| *b == b';');
    let mut line = line[..end.unwrap_or(line.len())].trim_ascii();
    let split = |line: &[u8]| -> usize {
        let letters = line.iter().position(|b| !is_letter(*b));
        let letters = letters.unwrap_or(line.len());
        let rest = line[letters..].iter();
        letters + rest.take_while(|b| !is_letter(**b) && **b != b'*').count()
    };
    let end = split(line);
    if line.first().is_some_and(|b| b.eq_ignore_ascii_case(&b'N')) && !is_letter_at(line, 1) {
        line = &line[end..];
    }
    // What is behind a space belongs to it for Klipper, too, but is never part of a name.
    line[..split(line)].trim_ascii()
}

fn is_letter_at(line: &[u8], at: usize) -> bool {
    line.get(at)
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
}

/// The names that a job may call something by that is not the controller's: macros, and what
/// has to do with them. Only a number of each is kept (FNV-1a).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Names {
    marks: [u32; NAMES],
    len: usize,
    /// Those of a Palette 2 as well: `O0` to `O32`.
    omega: bool,
    /// `[homing_override]` sees to how it homes.
    pub(crate) overrides: bool,
}

impl Names {
    /// None.
    pub const NONE: Self = Self {
        marks: [0; NAMES],
        len: 0,
        omega: false,
        overrides: false,
    };

    fn mark(name: &[u8]) -> u32 {
        name.iter().fold(0x811c_9dc5, |mark, byte| {
            (mark ^ u32::from(byte.to_ascii_uppercase())).wrapping_mul(0x0100_0193)
        })
    }

    /// Adds one. `false` if there is no room for it.
    pub fn add(&mut self, name: &[u8]) -> bool {
        if self.has(name) {
            return true;
        }
        let Some(free) = self.marks.get_mut(self.len) else {
            return false;
        };
        (*free, self.len) = (Self::mark(name), self.len + 1);
        true
    }

    /// Whether this is one of them, in capitals or not.
    pub fn has(&self, name: &[u8]) -> bool {
        let is_omega = || match name {
            [b'O' | b'o', number @ ..] if (1..=2).contains(&number.len()) => {
                number.iter().all(u8::is_ascii_digit) && number <= b"32"
                    || matches!(number, [b'0'..=b'9'])
            }
            _ => false,
        };
        self.len > 0 && self.marks[..self.len].contains(&Self::mark(name))
            || self.omega && is_omega()
    }

    /// Those of a `printer.cfg`. `None` if there are too many.
    pub fn read(text: &str) -> Option<Self> {
        let mut names = Self::NONE;
        let mut inside = false;
        for line in text.lines() {
            if let Some(head) = line.strip_prefix('[') {
                let name = head.split(']').next().unwrap_or("").trim();
                inside = false;
                if let Some(name) = name.strip_prefix("gcode_macro ") {
                    inside = true;
                    if !names.add(name.trim().as_bytes()) {
                        return None;
                    }
                }
            } else if inside
                && let Some((key, name)) = line.split_once([':', '='])
                && key.trim_end().eq_ignore_ascii_case("rename_existing")
                && !names.add(
                    name.split(['#', ';'])
                        .next()
                        .unwrap_or("")
                        .trim()
                        .as_bytes(),
                )
            {
                return None;
            }
        }
        let has = |wanted: &str| {
            let mut heads = text.lines().filter_map(|line| line.strip_prefix('['));
            heads.any(|head| head.trim_start().starts_with(wanted))
        };
        names.omega = has("palette2]");
        names.overrides = has("homing_override]");
        let own: [(bool, &[&str]); 35] = [
            // What people are to see.
            (
                true,
                &[
                    "M117",
                    "M118",
                    "RESPOND",
                    "SET_DISPLAY_TEXT",
                    "SET_PRINT_STATS_INFO",
                ],
            ),
            // What asks how something stands.
            (
                true,
                &["QUERY_ENDSTOPS", "M119", "QUERY_PROBE", "QUERY_BUTTON"],
            ),
            (
                has("filament_switch_sensor ")
                    || has("filament_motion_sensor ")
                    || has("hx71x_filament_sensor ")
                    || has("hall_filament_width_sensor]"),
                &["QUERY_FILAMENT_SENSOR", "SET_FILAMENT_SENSOR"],
            ),
            (
                has("hall_filament_width_sensor]") || has("tsl1401cl_filament_width_sensor]"),
                &[
                    "QUERY_FILAMENT_WIDTH",
                    "QUERY_RAW_FILAMENT_WIDTH",
                    "RESET_FILAMENT_WIDTH_SENSOR",
                    "ENABLE_FILAMENT_WIDTH_SENSOR",
                    "DISABLE_FILAMENT_WIDTH_SENSOR",
                    "ENABLE_FILAMENT_WIDTH_LOG",
                    "DISABLE_FILAMENT_WIDTH_LOG",
                ],
            ),
            (
                has("hx71x_filament_sensor "),
                &["FSENSOR_READ", "FSENSOR_CALIBRATE"],
            ),
            (has("firmware_retraction]"), &["GET_RETRACTION"]),
            (
                has("palette2]"),
                &[
                    "PALETTE_CONNECT",
                    "PALETTE_DISCONNECT",
                    "PALETTE_CLEAR",
                    "PALETTE_CUT",
                    "PALETTE_SMART_LOAD",
                    "PALETTE_WAIT",
                ],
            ),
            // What its carriages are called.
            (has("carriage "), &["SET_STEPPER_CARRIAGES"]),
            // The other core counts how often it was where. It has to see all of them.
            (has("endstop_phase"), &["ENDSTOP_PHASE_CALIBRATE"]),
            // What looks into it.
            (true, &["QUERY_ADC"]),
            (has("tmc"), &["DUMP_TMC"]),
            (
                has("stock_tool_offset_sensor]"),
                &["TOOL_OFFSET_SENSOR_START", "TOOL_OFFSET_SENSOR_FIND"],
            ),
            (
                has("angle "),
                &[
                    "ANGLE_CALIBRATE",
                    "ANGLE_MEASURE",
                    "ANGLE_CHIP_CALIBRATE",
                    "ANGLE_DEBUG_READ",
                    "ANGLE_DEBUG_WRITE",
                ],
            ),
            (has("mcp4018 "), &["SET_DIGIPOT"]),
            (has("bltouch]"), &["BLTOUCH_DEBUG", "BLTOUCH_STORE"]),
            (
                has("smart_effector]"),
                &["SET_SMART_EFFECTOR", "RESET_SMART_EFFECTOR"],
            ),
            (has("probe_eddy_current "), &["LDC_CALIBRATE_DRIVE_CURRENT"]),
            (
                crate::shake::ACCELEROMETERS.into_iter().any(has),
                &[
                    "ACCELEROMETER_QUERY",
                    "ACCELEROMETER_MEASURE",
                    "ACCELEROMETER_DEBUG_READ",
                    "ACCELEROMETER_DEBUG_WRITE",
                    "MEASURE_AXES_NOISE",
                    "TEST_RESONANCES",
                    "SHAPER_CALIBRATE",
                ],
            ),
            // Whether it is used belongs to the settings.
            (has("phase_stepping]"), &["PHASE_STEPPING"]),
            // What somebody has a hand in.
            (
                true,
                &[
                    "MANUAL_PROBE",
                    "TESTZ",
                    "ACCEPT",
                    "NEXT",
                    "ABORT",
                    "Z_ENDSTOP_CALIBRATE",
                    "PROBE_CALIBRATE",
                ],
            ),
            (
                has("probe_eddy_current "),
                &[
                    "PROBE_EDDY_CURRENT_CALIBRATE",
                    "PROBE_EDDY_CURRENT_TAP_CALIBRATE",
                    "TEMPERATURE_PROBE_CALIBRATE",
                    "TEMPERATURE_PROBE_NEXT",
                    "TEMPERATURE_PROBE_COMPLETE",
                ],
            ),
            (
                has("load_cell"),
                &[
                    "LOAD_CELL_TARE",
                    "LOAD_CELL_READ",
                    "LOAD_CELL_CALIBRATE",
                    "LOAD_CELL_DIAGNOSTIC",
                    "LOAD_CELL_TEST_TAP",
                    "TARE",
                    "CALIBRATE",
                ],
            ),
            (has("bed_screws]"), &["BED_SCREWS_ADJUST", "ADJUSTED"]),
            (
                has("axis_twist_compensation]"),
                &["AXIS_TWIST_COMPENSATION_CALIBRATE"],
            ),
            (names.len > 0, &["SET_GCODE_VARIABLE", "SAVE_VARIABLE"]),
            (has("delayed_gcode "), &["UPDATE_DELAYED_GCODE"]),
            (
                has("homing_override]") || has("endstop_phase") || has("corexy_home_refine]"),
                &["G28"],
            ),
            (
                has("corexy_home_refine]"),
                &[
                    "COREXY_HOME",
                    "COREXY_HOME_CALIBRATE",
                    "COREXY_HOME_MEASURE",
                ],
            ),
            // What is to be written down.
            (
                true,
                &[
                    "SAVE_CONFIG",
                    "Z_OFFSET_APPLY_PROBE",
                    "Z_OFFSET_APPLY_ENDSTOP",
                    "SKEW_PROFILE",
                ],
            ),
            // Something of it is among what macros keep.
            (has("z_offset_calibration]"), &["Z_OFFSET_CALIBRATION"]),
            (has("display_template "), &["SET_LED_TEMPLATE", "SET_PIN"]),
            // Of what is on the bed the other core knows.
            (
                has("bed_mesh]"),
                &[
                    "BED_MESH_CALIBRATE",
                    "BED_MESH_PROFILE",
                    "BED_MESH_OUTPUT",
                    "BED_MESH_MAP",
                ],
            ),
            (
                has("delta_calibrate]"),
                &["DELTA_CALIBRATE", "DELTA_ANALYZE"],
            ),
            // What cameras look at.
            (
                has("needle]"),
                &["SEE_BEGIN", "SEE_BOARD", "SEE_TAPE", "SEE_PART"],
            ),
            (has("spindle]"), &["SEE_STOCK"]),
        ];
        let mut own = own.iter().filter(|(is, _)| *is).flat_map(|(_, all)| *all);
        own.all(|name| names.add(name.as_bytes())).then_some(names)
    }
}

/// A job has come to a macro, or to the end of what it was given of one.
#[derive(Clone, Copy, Debug)]
pub struct Ask {
    /// For [`Controller::answer`](crate::Controller::answer): each has another.
    pub id: u32,
    /// The line of the job that calls it. Nothing for the lines that follow.
    call: Option<([u8; LINE], usize)>,
    /// How the machine stands now.
    pub stands: Stands,
}

impl Ask {
    pub(crate) fn new(id: u32, call: Option<&[u8]>, stands: Stands) -> Self {
        let call = call.map(|line| {
            let mut all = [0; LINE];
            let len = line.len().min(LINE);
            all[..len].copy_from_slice(&line[..len]);
            (all, len)
        });
        Self { id, call, stands }
    }

    /// The line of the job that calls it, or nothing if more of the same is wanted.
    pub fn call(&self) -> Option<&[u8]> {
        self.call.as_ref().map(|(line, len)| &line[..*len])
    }
}

/// What a macro comes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer<'a> {
    /// So many lines, [`LINES`] bytes at most, and whether these are the last. They are the
    /// controller's to obey: there is no macro among them.
    Lines(&'a [u8], bool),
    /// It cannot be worked out.
    Wrong,
}

/// How the machine stands where a job has got to, for its macros to see. It may still be on
/// its way there.
#[derive(Clone, Copy, Debug)]
pub struct Stands {
    /// Another number for each job: a macro's variables last for one.
    pub job: u32,
    /// Where the head goes, and how much filament has gone in.
    pub at: [f64; AXES],
    /// The same as the job counts.
    pub said: [f64; AXES],
    /// Where the head really is, with all that a bed that is not flat has it go up or down.
    pub bare: [f64; 3],
    /// What `SET_GCODE_OFFSET` said.
    pub offset: [f32; AXES],
    /// The last `F`, in mm/s, and by what that is multiplied.
    pub feed: f32,
    /// See [`Self::feed`].
    pub speed: f32,
    /// By what filament is multiplied.
    pub flow: f64,
    /// Whether places are said from where it is, and filament.
    pub relative: [bool; 2],
    /// How hot the nozzle and the bed are, how hot they should be, and the share of their
    /// power that they get, if they are there.
    pub heat: [Option<[f32; 3]>; 2],
    /// What the machine's other things are at: [`Status::extras`](crate::Status).
    pub extras: [[f32; 3]; EXTRAS],
    /// See [`Controller::set_turns`](crate::Controller::set_turns).
    pub turns: [u16; crate::FANS],
    /// Filament is not pushed through a nozzle colder than this, °C.
    pub coldest: f32,
    /// What the filament's sensor in the print head says, if that is on the chip of a load cell.
    pub hall: Option<i32>,
    /// The part's fan, from 0 to 1.
    pub fan: f32,
    /// The axes that know where they are.
    pub homed: [bool; 3],
    /// How far X, Y and Z go.
    pub reach: [[f32; 3]; 2],
    /// How moves are planned, and the window of pressure advance.
    pub pace: Pace,
    /// See [`Self::pace`].
    pub smooth: f32,
    /// What `G10` and `G11` do, if anything.
    pub retraction: Option<Retraction>,
    /// Where in the job it is, and how long that is, in bytes.
    pub byte: u32,
    /// See [`Self::byte`].
    pub len: u32,
    /// Seconds since the job began, and millimetres of filament.
    pub seconds: f32,
    /// See [`Self::seconds`].
    pub used: f32,
    /// Whether there is filament, if anything says so.
    pub filament: Option<bool>,
    /// See [`Status::feels`](crate::Status).
    pub feels: u8,
    /// See [`Status::feels`](crate::Status).
    pub unwatched: u8,
    /// How thick filament is, if anything measures that.
    pub thick: Thickness,
    /// Whether the job has said to pause.
    pub paused: bool,
    /// Whether the head goes by how uneven the bed is.
    pub follows: bool,
    /// See [`Status::meshed`](crate::Status).
    pub meshed: u16,
    /// See [`Controller::last_turns`](crate::Controller::last_turns).
    pub turned: [Option<Turned>; 3],
    /// See [`Controller::has_stopped`](crate::Controller::has_stopped).
    pub stopped: Option<bool>,
    /// How far the filament in the print head is back from the nozzle, if that is known.
    pub pulled: Option<f32>,
    /// How hot the nozzle was to be when something came out of it last in this job, or zero.
    pub hot: f32,
    /// What an MMU3 has said last.
    pub mmu: crate::Mmu,
    /// Whether its motors have put the gantry straight, and hold it since.
    pub straight: bool,
    /// The print head in use by its number, and of each the pressure advance and the window to
    /// smooth it over.
    pub extruder: u8,
    /// See [`Self::extruder`].
    pub press: [[f32; 2]; EXTRUDERS],
    /// What the carriages of axes with several do, in the order of [`Carriages::order`](crate::Carriages): places in
    /// [`RIDES`](crate::RIDES).
    pub rides: ByCarriage<Option<u8>>,
    /// Whether the switches of X, Y and Z are pressed, those of [`Profile::motors`] as bits, and
    /// whether the probe feels something.
    ///
    /// [`Profile::motors`]: crate::Profile
    pub pressed: [bool; 3],
    /// See [`Self::pressed`].
    pub pressed_too: u16,
    /// See [`Self::pressed`].
    pub felt: bool,
    /// Motors that somebody has switched off by themselves: [`Controller::limp`](crate::Controller::limp).
    pub limp: u16,
    /// Whether `[phase_stepping]` is used. Nothing if there is no such thing, or no board can do it.
    pub phased: Option<bool>,
    /// `[z_thermal_adjust]`: how warm the frame is, and was when Z homed, by how much the head
    /// goes higher for that, and whether it does so.
    pub swells: ([f32; 3], bool),
    /// The object that the job is at, and those that are left out.
    pub object: Option<Object>,
    /// See [`Self::object`].
    pub left_out: [Option<Object>; OUT],
    /// What the last command came to that asks something.
    pub told: Told,
    /// See [`crate::Skew`].
    pub skew: [f64; 3],
    /// Whether there is a job, how the last one ended, and whether nobody has used the machine for
    /// long.
    pub makes: bool,
    /// See [`Self::makes`].
    pub ended: Option<Ended>,
    /// The job is only read again, to know where it was: nothing of it is done.
    pub reads: bool,
    /// See [`Self::makes`].
    pub tired: bool,
    /// Motors that are axes of G-code besides: their letters, the marks of their sections as
    /// [`Motor::marks`](crate::Motor), and where they are to go.
    pub axes: [Option<(u8, u64, f64)>; hs_motion::LINES],
    /// What some sensors know of the air besides how warm it is, by which of
    /// [`Extras::all`](crate::Extras) they are.
    pub airs: [(u8, Weather); 4],
    /// What load cells have said of late, by which of [`scales`](crate::scales) they are.
    pub weights: [Weight; SCALES],
}

impl Stands {
    /// How it stood before a job has asked for anything.
    pub fn at_first() -> Self {
        Self {
            job: 0,
            at: [0.0; AXES],
            said: [0.0; AXES],
            bare: [0.0; 3],
            offset: [0.0; AXES],
            feed: 25.0,
            speed: 1.0,
            flow: 1.0,
            relative: [false; 2],
            heat: [None; 2],
            extras: [[0.0; 3]; EXTRAS],
            turns: [crate::UNKNOWN; crate::FANS],
            coldest: 170.0,
            hall: None,
            fan: 0.0,
            homed: [false; 3],
            reach: [[0.0; 3]; 2],
            pace: Pace {
                speed: 0.0,
                accel: 0.0,
                corner_speed: 0.0,
                cruise_ratio: 0.0,
                advance: 0.0,
            },
            smooth: 0.0,
            retraction: None,
            byte: 0,
            len: 0,
            seconds: 0.0,
            used: 0.0,
            filament: None,
            paused: false,
            follows: false,
            meshed: 0,
            turned: [None; 3],
            stopped: None,
            pulled: None,
            hot: 0.0,
            mmu: crate::Mmu::default(),
            straight: false,
            extruder: 0,
            press: [[0.0; 2]; EXTRUDERS],
            rides: [None; CARRIAGES],
            axes: [None; hs_motion::LINES],
            airs: [(0, Weather::default()); 4],
            weights: [Weight::NONE; SCALES],
            pressed: [false; 3],
            pressed_too: 0,
            felt: false,
            limp: 0,
            phased: None,
            feels: u8::MAX,
            unwatched: 0,
            thick: Thickness::default(),
            swells: ([0.0; 3], false),
            object: None,
            left_out: [None; OUT],
            told: Told::Nothing,
            skew: [0.0; 3],
            makes: false,
            ended: None,
            reads: false,
            tired: false,
        }
    }

    /// The same machine as it is now, as far as its status says.
    pub fn follow(&mut self, now: &Status) {
        for i in 0..3 {
            self.at[i] = now.position[i].into();
            self.said[i] = f64::from(now.position[i]) - f64::from(now.zero[i]);
        }
        for (which, heat) in self.heat.iter_mut().enumerate() {
            let power = heat.map_or(0.0, |[.., power]| power);
            *heat = Some([now.heat[which], now.heat_target[which], power]);
        }
        (self.speed, self.extras, self.fan) = (now.speed, now.extras, now.fan);
        (self.homed, self.byte, self.len) = (now.homed, now.at, now.len);
        (self.used, self.filament) = (now.used, now.filament);
        (self.feels, self.unwatched, self.thick) = (now.feels, now.unwatched, now.thick);
        self.paused = now.job
            && matches!(
                now.state,
                State::Waiting(_) | State::Pausing | State::Resuming
            );
        self.follows = now.bed.is_some();
        (self.object, self.left_out, self.told) = (now.object, now.left_out, now.told);
        (self.makes, self.ended, self.tired) = (now.job, now.ended, now.tired);
    }
}

/// The lines of a macro that are being obeyed.
#[derive(Debug)]
#[cfg_attr(not(feature = "lent"), derive(Clone))]
pub(crate) struct Script {
    /// Whether there is one.
    pub(crate) is_on: bool,
    /// What is wanted, if anything: `true` for what the job's line calls, and `false` for more.
    pub(crate) asks: Option<bool>,
    pub(crate) id: u32,
    /// Whether what is here is all.
    is_last: bool,
    /// Room for [`LINES`] bytes.
    text: Room<u8>,
    len: usize,
    at: usize,
}

impl Script {
    pub(crate) const fn new(text: Room<u8>) -> Self {
        Self {
            is_on: false,
            asks: None,
            id: 0,
            is_last: false,
            text,
            len: 0,
            at: 0,
        }
    }

    /// Lets go of its room. It is of no use after that.
    pub(crate) fn take_room(&mut self) -> Room<u8> {
        core::mem::take(&mut self.text)
    }

    /// The job's line calls one.
    pub(crate) fn call(&mut self) {
        (self.is_on, self.asks) = (true, Some(true));
        (self.len, self.at) = (0, 0);
        self.id = self.id.wrapping_add(1);
    }

    /// How many bytes are here that nobody has read yet, if there is one.
    pub(crate) fn left(&self) -> Option<usize> {
        self.is_on.then_some(self.len - self.at)
    }

    pub(crate) fn forget(&mut self) {
        (self.is_on, self.asks) = (false, None);
    }

    /// `false` if that is too long.
    pub(crate) fn give(&mut self, lines: &[u8], is_last: bool) -> bool {
        let Some(room) = self.text.get_mut(..lines.len()) else {
            return false;
        };
        room.copy_from_slice(lines);
        (self.len, self.at, self.is_last) = (lines.len(), 0, is_last);
        self.asks = None;
        true
    }

    /// The next line. Without one, more is asked for, or it is over.
    pub(crate) fn next(&mut self, line: &mut [u8; LINE]) -> Option<usize> {
        let rest = &self.text[self.at..self.len];
        if rest.is_empty() {
            match self.is_last {
                true => self.is_on = false,
                false => {
                    self.asks = Some(false);
                    self.id = self.id.wrapping_add(1);
                }
            }
            return None;
        }
        let end = rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
        let len = end.min(LINE);
        line[..len].copy_from_slice(&rest[..len]);
        self.at = (self.at + end + 1).min(self.len);
        Some(len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_names_of_macros() {
        for (line, name) in [
            ("START_PRINT BED=60", "START_PRINT"),
            ("  load2 X=1 ; T", "load2"),
            ("G28.1 X", "G28.1"),
            ("N12 M600 X5*33", "M600"),
            ("G1X10", "G1"),
            ("NEXT", "NEXT"),
            ("; START", ""),
        ] {
            assert_eq!(command(line.as_bytes()), name.as_bytes(), "{line}");
        }
        let names = Names::read(
            "[printer]\nrename_existing: no\n[gcode_macro Start_Print]\ngcode:\n  G28\n\
             [gcode_macro G28]\nRename_Existing: G28.1 # as it was\ngcode:\n  rename_existing: x\n",
        )
        .unwrap();
        let has = ["start_print", "g28", "G28.1", "SET_GCODE_VARIABLE"];
        assert!(has.iter().all(|name| names.has(name.as_bytes())));
        assert!(
            ["no", "x", "G1", ""]
                .iter()
                .all(|name| !names.has(name.as_bytes()))
        );
        assert!(!Names::read("[printer]\n").unwrap().has(b"G28"));
        assert!(Names::read("[homing_override]\n").unwrap().has(b"G28"));
    }
}
