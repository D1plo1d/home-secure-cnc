// SPDX-License-Identifier: AGPL-3.0-or-later

//! A whole machine that is not there: a frame with switches, a nozzle and bed
//! that heat up, and a [`Controller`] that knows of them only what a real one
//! would.

use crate::board::Sim;
use crate::one_wire::Sensor;
use crate::rings::{RINGS_US, Rings};
use crate::{Printer, printer_config};
use hs_boards::Moves;
use hs_cnc::{
    Answer, Block, CARRIAGES, Colour, Command, Controller, Driven, Extras, FanConfig,
    FilamentSensor, HEATERS, HeaterConfig, HomeConfig, Inputs, Kind, Names, NozzleFan, OneWire,
    Outputs, PinSays, Place, Probe, Profile, Pull, Reason, Refusal, Role, SENSORS, Settings,
    Shaken, State, TICK_MS, Taped, Tools, Verify, WIRED, What, Wires,
};
use hs_macro::{Macros, While};
use hs_motion::{Kinematics, Limits, SLOTS_PER_SAMPLE};
use hs_shake::Finder;
use std::collections::VecDeque;

/// Milliseconds the pins are behind the controller, as with a DMA buffer.
const BEHIND: usize = 8;
/// Output words in a millisecond.
const MS: usize = 10 * SLOTS_PER_SAMPLE;

/// The settings of a printer with two print heads on one carriage.
pub const HEADS: &str = "
[printer]
kinematics: cartesian
max_velocity: 300
max_accel: 3000
max_z_velocity: 15
max_z_accel: 350
[stepper_x]
rotation_distance: 40
microsteps: 16
endstop_pin: ^PA0
position_endstop: 0
position_max: 300
homing_speed: 50
[stepper_y]
rotation_distance: 40
microsteps: 16
position_endstop: 0
position_max: 300
homing_speed: 50
[stepper_z]
rotation_distance: 8
microsteps: 16
position_endstop: 0
position_max: 250
homing_speed: 10
[extruder]
rotation_distance: 23.0
microsteps: 16
nozzle_diameter: 0.4
sensor_type: EPCOS 100K B57560G104F
control: pid
pid_kp: 21.5
pid_ki: 1.06
pid_kd: 109
max_temp: 280
[home_secure]
filament_path: 40
[extruder1]
step_pin: gpio55
dir_pin: !gpio56
rotation_distance: 23.0
microsteps: 16
nozzle_diameter: 0.4
heater_pin: gpio57
sensor_pin: gpio54
sensor_type: EPCOS 100K B57560G104F
control: pid
pid_kp: 21.5
pid_ki: 1.06
pid_kd: 109
max_temp: 280
";

/// A quick bed-slinger.
pub fn printer_profile() -> Profile {
    let home = |at, fast, slow| HomeConfig {
        by_hand: false,
        stalls: false,
        at_max: false,
        at,
        fast,
        slow,
        back_off: 4.0,
        back_speed: 20.0,
    };
    let mut engine = printer_config();
    engine.machine.shapers = [
        hs_motion::Shaper::mzv(45.0, 0.1),
        hs_motion::Shaper::mzv(38.0, 0.1),
        hs_motion::Shaper::NONE,
    ];
    engine.machine.pressure_advance = 0.04;
    engine.machine.pressure_smooth = 0.04;
    Profile {
        tools: Tools::only(Kind::Printer),
        offset: [[0.0; 2]; 4],
        engine,
        firsts: hs_cnc::usual_firsts(),
        rows: None,
        home_order: [0, 1, 2],
        home: [
            home(-2.0, 60.0, 8.0),
            home(-3.0, 60.0, 8.0),
            home(0.0, 8.0, 2.0),
        ],
        home_z_over: Some([125.0, 125.0]),
        hop: [0.0, 15.0, 50.0],
        probe: None,
        bed: None,
        belt: None,
        heaters: [
            Some(HeaterConfig {
                min_temp: 0.0,
                max_temp: 290.0,
                max_power: 1.0,
                pid_kp: 21.5,
                pid_ki: 1.06,
                pid_kd: 109.0,
                max_delta: None,
                is_told: false,
                every: 0.0,
                smooth_time: hs_cnc::SMOOTH_TIME,
                verify: Verify::NOZZLE,
            }),
            Some(HeaterConfig {
                min_temp: 0.0,
                max_temp: 110.0,
                max_power: 1.0,
                pid_kp: 54.0,
                pid_ki: 0.77,
                pid_kd: 948.0,
                max_delta: None,
                is_told: false,
                every: 0.0,
                smooth_time: hs_cnc::SMOOTH_TIME,
                verify: Verify::BED,
            }),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ],
        extras: Extras::NONE,
        fan: FanConfig::USUAL,
        nozzle_fan: NozzleFan::USUAL,
        idle: 600.0,
        coldest: 170.0,
        lift: 10.0,
        retract: 2.0,
        spindle: 0.0,
        laser: None,
        turns: false,
        sensor: FilamentSensor::Switch,
        pauses: true,
        feelers: [None; hs_cnc::FEELERS],
        shaping: None,
        retraction: None,
        filament_turn: 0.0,
        unmeasured: [None; 4],
        more: hs_cnc::More::NONE,
        motors: [None; hs_cnc::MORE_MOTORS],
        buttons: [None; hs_cnc::BUTTONS],
        feeders: [None; hs_cnc::EXTRUDERS],
        carriages: None,
    }
}

/// A small router with its Z switch at the top.
pub fn mill_profile() -> Profile {
    let mut profile = printer_profile();
    profile.tools = Tools::only(Kind::Mill);
    profile.sensor = FilamentSensor::None;
    profile.heaters = [None; HEATERS];
    profile.home_order = [2, 0, 1];
    profile.home_z_over = None;
    profile.home[2] = HomeConfig {
        stalls: false,
        by_hand: false,
        at_max: true,
        at: 0.0,
        fast: 15.0,
        slow: 2.0,
        back_off: 3.0,
        back_speed: 20.0,
    };
    profile.spindle = 24_000.0;
    profile.engine.machine.pressure_advance = 0.0;
    profile.engine.limits = Limits {
        speed: 80.0,
        accel: 500.0,
        axis_speed: [80.0, 80.0, 20.0, 1.0],
        axis_accel: [500.0, 500.0, 200.0, 100.0],
        feed: 1.0,
        corner_speed: 2.0,
        cruise_ratio: 0.0,
        extruder_jump: 1.0,
        min: [0.0, 0.0, -80.0],
        max: [300.0, 200.0, 0.0],
        round: None,
        swing: None,
    };
    profile
}

/// A laser cutter with a CO₂ tube, a lid and a chiller, and nothing that goes up or down, as
/// somebody would set it up.
pub const LASER: &str = "\
[printer]
kinematics: corexy
max_velocity: 400
max_accel: 3000
square_corner_velocity: 5
minimum_cruise_ratio: 0
[stepper_x]
rotation_distance: 40
microsteps: 16
endstop_pin: ^!PA0
position_endstop: 0
position_max: 400
homing_speed: 60
[stepper_y]
rotation_distance: 40
microsteps: 16
endstop_pin: ^!PA1
position_endstop: 0
position_max: 300
homing_speed: 60
[laser]
type: co2
cycle_time: 0.0001
max_power: 0.8
lid_pin: ^!PA2
cooling_pin: ^!PA3
[input_shaper]
shaper_freq_x: 60
shaper_freq_y: 45
[home_secure]
";

/// What [`LASER`] is.
pub fn laser_profile() -> Profile {
    Settings::read(LASER)
        .expect("the settings make sense")
        .profile
}

/// The same frame with a table that goes up and down, a print head and a diode laser next to
/// it. Its nozzle is where the settings are measured from.
pub const MIXED: &str = "\
[printer]
kinematics: corexy
max_velocity: 300
max_accel: 3000
max_z_velocity: 10
max_z_accel: 100
minimum_cruise_ratio: 0
[stepper_x]
rotation_distance: 40
microsteps: 16
endstop_pin: ^!PA0
position_endstop: 0
position_max: 400
homing_speed: 60
[stepper_y]
rotation_distance: 40
microsteps: 16
endstop_pin: ^!PA1
position_endstop: 0
position_max: 300
homing_speed: 60
[stepper_z]
rotation_distance: 8
microsteps: 16
endstop_pin: ^!PA5
position_endstop: 0
position_max: 200
homing_speed: 8
[extruder]
rotation_distance: 33.5
microsteps: 16
nozzle_diameter: 0.4
sensor_type: EPCOS 100K B57560G104F
control: pid
pid_kp: 21.5
pid_ki: 1.06
pid_kd: 109
min_temp: 0
max_temp: 290
pressure_advance: 0.04
[heater_bed]
sensor_type: EPCOS 100K B57560G104F
control: pid
pid_kp: 54
pid_ki: 0.77
pid_kd: 948
min_temp: 0
max_temp: 110
[filament_switch_sensor out]
switch_pin: PA6
[laser]
type: diode
x_offset: 32
y_offset: -8
cycle_time: 0.001
max_power: 1
min_power: 0.02
lid_pin: ^!PA2
cooling_pin: none
[home_secure]
filament_path: 60
";

/// What [`MIXED`] is.
pub fn mixed_profile() -> Profile {
    Settings::read(MIXED)
        .expect("the settings make sense")
        .profile
}

/// What a laser did to one place, for 100 µs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Burn {
    /// Where, X and Y, in the machine.
    pub at: [f64; 2],
    /// How much, from 0 to 1.
    pub light: f64,
}

/// How far the side of a nozzle is from its middle where it touches something as high as itself, in millimetres.
pub const NOZZLE_RADIUS: f64 = 1.55;

/// How the motors of a CoreXY find the ends of X and Y, as those of real ones do.
#[derive(Clone, Copy, Debug, Default)]
pub struct Rough {
    /// How far apart the places are at which a motor feels the same end, in millimetres, and how much
    /// further the ends seem to be for one motor alone.
    pub apart: f64,
    /// See `apart`.
    pub alone: [f64; 2],
    /// How far the head goes for a round of a motor's magnets. A motor that runs against an end beside
    /// the other one may lose a few of those.
    pub round: f64,
    seed: u32,
    scatter: [f64; 2],
    off: [f64; 2],
    pushed: bool,
}

impl Rough {
    /// With all that anybody can say of it.
    pub fn new(apart: f64, alone: [f64; 2], round: f64) -> Self {
        Self {
            apart,
            alone,
            round,
            ..Self::default()
        }
    }

    /// Something from 0 to 1.
    fn next(&mut self) -> f64 {
        self.seed = self
            .seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        f64::from(self.seed >> 8) / f64::from(1 << 24)
    }
}

/// A machine that is not there, running as fast as the computer can. `N` is how many moves it
/// keeps, which is 128 on the chip.
pub struct Machine<const N: usize = 128> {
    /// Its brain.
    pub controller: Controller<N>,
    profile: Profile,
    /// Its motors.
    pub motors: Printer,
    /// Where the head really was when it was switched on.
    start: [f64; 3],
    /// Where the switches of X, Y and Z, or of a delta's carriages, really are.
    pub ends: [f64; 3],
    /// Its nozzle and bed, and what else has a sensor.
    pub blocks: [Block; HEATERS],
    /// The sensors that say it over one wire, and what asks them: see [`Self::wire`].
    pub wired: Vec<(u8, Sensor)>,
    wires: Wires,
    /// What the lights in a chain have been told, and when, in milliseconds.
    pub colours: Vec<(u32, Colour)>,
    /// How many times [`TICK_MS`] it takes until they get the power that they are to have.
    /// None on a real one.
    pub heat_late: usize,
    powers: VecDeque<[f32; HEATERS]>,
    /// What everything but the motors does.
    pub outputs: Outputs,
    /// How high what the probe touches is, in the machine.
    pub plate: f64,
    /// How high the top of what is milled is at each place, in the machine, if the tool touches
    /// it off by itself.
    pub stock: Option<fn(f64, f64) -> f64>,
    /// For so many more milliseconds the head is held up.
    pub held_up: u32,
    /// How well it finds the ends of X and Y.
    pub rough: Rough,
    /// Where the head was a millisecond ago.
    was: [f64; 2],
    /// Things that stand beside the bed, as high as a nozzle: from there, to there.
    pub walls: Vec<[[f64; 2]; 2]>,
    /// Where the head is stopped as it goes towards the front: that far to either side of there, in millimetres.
    pub docks: Vec<[f64; 3]>,
    /// Where X and Y end on the side where they are not home, if they do.
    pub far_ends: [Option<f64>; 2],
    /// How many grams it takes to push the nozzle a millimetre into the bed, for a load cell, and
    /// the most that it was pushed.
    pub stiff: f64,
    /// Where the nozzle in it really is, from where it should be: one of several.
    pub nozzle: [f64; 3],
    /// And how hard it is pushed besides, by filament that does not go.
    pub leans: f64,
    /// See `stiff`.
    pub pushed: f64,
    /// How much soft plastic hangs on the nozzle, in millimetres, how many grams it pulls with once the nozzle has
    /// left the bed, and how much of it each touch leaves behind. And whether it touches.
    pub ooze: ([f64; 3], bool),
    /// How high the bed is at each place, for a probe to feel.
    pub bed: fn(f64, f64) -> f64,
    /// How much higher the nozzle is when its probe feels something than the settings say.
    pub probe_off: f64,
    /// How much higher a coil that feels the bed is than the nozzle, in millimetres.
    pub coil_high: f64,
    /// Where something feels the nozzle pressing on it, and how high that is.
    pub pad: Option<([f64; 2], f64)>,
    /// Whether the probe's pin is out, when it was told to be last, and how long the
    /// touch it felt still shows.
    pin: (bool, bool, u32),
    /// Milliseconds in which the pin was out while the head went across.
    pub dragged: u32,
    before: [f64; 2],
    /// Whether the switches work.
    pub switches: bool,
    /// Whether somebody presses all of the switches by hand, and a probe without a
    /// pin.
    pub hand: bool,
    /// Whether the filament has run out, or does not move.
    pub no_filament: bool,
    /// What the others of that kind feel: `hs_cnc::Profile::feelers`. And what measures how thick
    /// it is has of the supply.
    pub feels: [bool; hs_cnc::FEELERS],
    /// See `feels`.
    pub thick: [f32; 2],
    was_out: bool,
    /// The probe's pin does not go in any more, or its wire is off.
    pub pin_hangs: bool,
    /// See `pin_hangs`.
    pub pin_is_off: bool,
    /// It comes out again by itself once it has touched, as some do.
    pub pin_stays: bool,
    /// How much filament has gone by, for a wheel that it turns, in millimetres.
    pub went_by: f64,
    fed_before: f64,
    /// Whether the nozzle's sensor is plugged in.
    pub sensor: bool,
    /// Its plug is loose: so many of its next readings are nonsense. The heater is looked at
    /// after every third.
    pub glitches: u32,
    /// Whether a laser's lid is open.
    pub open: bool,
    /// Whether its chiller has stopped.
    pub uncooled: bool,
    /// Whether its beam was on at all in the last millisecond.
    pub lit: bool,
    /// What it has burnt since [`Self::watch`], every 100 µs.
    pub burns: Option<Vec<Burn>>,
    /// Slots in which the pulses had light and the other pin did not let it through.
    pub kept_in: u32,
    /// Milliseconds in which that pin let light through although the pulses go to the
    /// extruder.
    pub let_out: u32,
    /// Whether somebody else gives it the bytes of its job.
    pub fed: bool,
    /// The job being run.
    job: Vec<u8>,
    /// How high its bed was where it was measured, before the power went.
    pub heights: Vec<f32>,
    /// The macros it has, and what was wrong with one last.
    pub macros: Macros,
    has_macros: bool,
    /// See [`Self::set_macros`].
    pub said: Option<String>,
    /// Pulses, and whether they go to the laser and not to the extruder.
    buffer: VecDeque<([u16; MS], bool, Driven)>,
    /// Where the motors that lift its bed or gantry really are, X and Y, and how much too high each
    /// was when it was switched on, in the order of their names: two, three, or the four of a gantry
    /// that twists. Without any it is always straight.
    pub lifts: Vec<([f64; 2], f64)>,
    /// Which of its buttons somebody presses.
    pub buttons: [bool; hs_cnc::BUTTONS],
    /// Where the other carriages of an axis with several were then.
    pub others: [f64; CARRIAGES - 3],
    /// Whether the switches of `[manual_stepper]`s are pressed, by how far their motors have gone.
    pub ends_of: fn(f64) -> bool,
    /// The boards that it has of its own, if it has any. What is wired to those this chip knows
    /// only from them.
    pub boards: Option<Sim>,
    /// How its head rings, if it does, for an accelerometer on it.
    pub rings: Option<Rings>,
    /// What that has measured, if somebody else makes something of it: with `is_shown_shaken`.
    pub shaken: Vec<Shaken>,
    /// See `shaken`.
    pub is_shown_shaken: bool,
    /// What was recorded, without that.
    pub taped: Vec<(u8, Taped)>,
    finder: Finder,
    /// Milliseconds since it was switched on.
    pub ms: u32,
    /// Where the head was at every millisecond since [`Self::watch`]: X, Y, Z
    /// and the filament, in the machine.
    pub path: Option<Vec<[f64; 4]>>,
}

/// How warm the chip says that it is itself, °C.
pub const CHIP_TEMP: f32 = 45.0;

impl Machine {
    /// A machine whose head was left at `start`.
    pub fn new(profile: Profile, start: [f64; 3]) -> Self {
        Self::with_room(profile, start)
    }
}

impl<const N: usize> Machine<N> {
    /// Has these sensors on its wires.
    pub fn wire(&mut self, wires: [Option<OneWire>; WIRED]) {
        let all = wires.iter().flatten();
        self.wired = all.map(|one| (one.at, Sensor::new(one))).collect();
        self.wires = Wires::new(wires);
    }

    /// The same with room for any number of moves.
    pub fn with_room(profile: Profile, start: [f64; 3]) -> Self {
        Self {
            controller: Controller::new(&profile, BEHIND as f32 / 1000.0)
                .expect("the profile makes sense"),
            motors: {
                let mut motors = Printer::new(profile.engine.machine);
                motors.more = profile.motors.iter().flatten().copied().collect();
                motors.rows = profile.rows;
                motors.hang(start);
                motors
            },
            ends: profile.home.map(|home| f64::from(home.at)),
            profile,
            start,
            blocks: core::array::from_fn(|i| match i {
                0 => Block::new(5.0, 0.012),
                1 => Block::new(1.2, 0.006),
                // A chamber, something that the bed warms, and what boards of its own have a sensor for.
                _ => Block::new(0.6, 0.008),
            }),
            wired: Vec::new(),
            wires: Wires::default(),
            colours: Vec::new(),
            heat_late: 0,
            powers: VecDeque::new(),
            outputs: Outputs::default(),
            plate: f64::NEG_INFINITY,
            stock: None,
            held_up: 0,
            rough: Rough::default(),
            was: [0.0; 2],
            walls: Vec::new(),
            docks: Vec::new(),
            far_ends: [None; 2],
            stiff: 2000.0,
            nozzle: [0.0; 3],
            leans: 0.0,
            pushed: 0.0,
            ooze: ([0.0; 3], false),
            bed: |_, _| 0.0,
            probe_off: 0.0,
            coil_high: 0.0,
            pad: None,
            pin: (false, false, 0),
            dragged: 0,
            before: [start[0], start[1]],
            switches: true,
            hand: false,
            no_filament: false,
            feels: [true; hs_cnc::FEELERS],
            thick: [0.5; 2],
            was_out: false,
            pin_hangs: false,
            pin_is_off: false,
            pin_stays: false,
            went_by: 0.0,
            fed_before: 0.0,
            sensor: true,
            glitches: 0,
            open: false,
            uncooled: false,
            lit: false,
            burns: None,
            kept_in: 0,
            let_out: 0,
            fed: false,
            job: Vec::new(),
            macros: Macros::default(),
            heights: Vec::new(),
            has_macros: false,
            said: None,
            buffer: VecDeque::from([([0; MS], false, Driven::FIRST); BEHIND]),
            lifts: Vec::new(),
            // The door is shut.
            buttons: core::array::from_fn(|i| i == hs_cnc::DOOR),
            others: [0.0; CARRIAGES - 3],
            ends_of: |_| false,
            boards: None,
            rings: None,
            shaken: Vec::new(),
            is_shown_shaken: false,
            taped: Vec::new(),
            finder: Finder::new(),
            ms: 0,
            path: None,
        }
    }

    /// Gives it boards of its own.
    pub fn with_boards(mut self, boards: Sim) -> Self {
        self.boards = Some(boards);
        self
    }

    /// Has its motors really make so many steps a millimetre, whatever its profile says;
    /// the other way round if that is less than nothing.
    pub fn really(&mut self, steps_per_mm: [f32; 4]) {
        let mut machine = self.profile.engine.machine;
        for (motor, steps) in machine.steppers.iter_mut().zip(steps_per_mm) {
            motor.steps_per_mm = steps.abs();
            motor.reversed = steps < 0.0;
        }
        self.motors = Printer::new(machine);
        self.motors.more = self.profile.motors.iter().flatten().copied().collect();
        self.motors.rows = self.profile.rows;
        self.motors.hang(self.start);
    }

    /// Somebody pushes the head, or tries to: it only goes while the motors are off. Whether
    /// it did.
    pub fn push(&mut self, to: [f64; 3]) -> bool {
        // Those of X and Y may be off by themselves.
        let still = !self.controller.status().holds || self.controller.limp() & 3 == 3;
        if still {
            let at = self.position();
            for i in 0..3 {
                self.start[i] += to[i] - at[i];
            }
        }
        still
    }

    /// It has gone against its end, and the motor that lifts it has slipped until it was there.
    pub fn slips(&mut self, height: f64) {
        self.start[2] += height - self.position()[2];
    }

    /// Where the head really is, and how much filament has gone in.
    pub fn position(&self) -> [f64; 4] {
        let mut at = self.motors.position();
        for i in 0..3 {
            at[i] += self.start[i];
        }
        at[2] += self.askew([at[0], at[1]]);
        at
    }

    /// How high each of the motors that lift it is, in the order of their names.
    fn lifted(&self) -> impl Iterator<Item = ([f64; 2], f64)> + '_ {
        let up = core::iter::once(self.motors.height(2)).chain(
            self.motors
                .more
                .iter()
                .enumerate()
                .filter(|(_, motor)| motor.line == 2)
                .map(|(i, _)| self.motors.height(i + 4)),
        );
        self.lifts
            .iter()
            .zip(up)
            .map(|((at, off), up)| (*at, off + up))
    }

    /// How much higher the nozzle is there than as if all of them were where the first is.
    pub fn askew(&self, [x, y]: [f64; 2]) -> f64 {
        let first = self.motors.height(2);
        let all: Vec<([f64; 2], f64)> = self.lifted().map(|(at, up)| (at, up - first)).collect();
        match all[..] {
            [(a, za), (b, zb)] => {
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let along = ((x - a[0]) * dx + (y - a[1]) * dy) / (dx * dx + dy * dy);
                za + along * (zb - za)
            }
            [(a, za), (b, zb), (c, zc)] => {
                let [[ux, uy], [vx, vy], [px, py]] =
                    [b, c, [x, y]].map(|p| [p[0] - a[0], p[1] - a[1]]);
                let all = ux * vy - uy * vx;
                let (s, t) = ((px * vy - py * vx) / all, (ux * py - uy * px) / all);
                za + s * (zb - za) + t * (zc - za)
            }
            // At the corners of a rectangle.
            [_, _, _, _] => {
                let far = |i: usize, pick: fn(f64, f64) -> f64| {
                    all.iter()
                        .map(|(at, _)| at[i])
                        .reduce(pick)
                        .unwrap_or_default()
                };
                let share = |i: usize, at: f64, own: f64| {
                    let (low, high) = (far(i, f64::min), far(i, f64::max));
                    let share = (at - low) / (high - low);
                    if own == high { share } else { 1.0 - share }
                };
                let of = |(at, z): &([f64; 2], f64)| share(0, x, at[0]) * share(1, y, at[1]) * z;
                all.iter().map(of).sum()
            }
            _ => 0.0,
        }
    }

    /// How much filament has gone in at all of its print heads.
    pub fn pushed(&self) -> f64 {
        let more = self.profile.feeders[1..].iter().flatten();
        let more = more.filter_map(|feeder| feeder.motor);
        more.fold(self.motors.position()[3], |all, motor| {
            all + self.motors.height(motor.into())
        })
    }

    /// The axes that have no switch.
    pub fn by_hand(&self) -> [bool; 3] {
        self.profile.by_hand()
    }

    /// Whether it cuts.
    pub fn is_mill(&self) -> bool {
        self.profile.tools.has(Kind::Mill)
    }

    /// How high its job's zero is, in the machine.
    pub fn zero(&self) -> f64 {
        f64::from(self.controller.status().zero[2])
    }

    /// Whether it is a laser.
    pub fn is_laser(&self) -> bool {
        self.profile.tools.has(Kind::Laser)
    }

    /// Starts keeping [`Self::path`] and [`Self::burns`].
    pub fn watch(&mut self) {
        self.path = Some(Vec::new());
        self.burns = Some(Vec::new());
    }

    /// Has it know the macros of a `printer.cfg`.
    pub fn set_macros(&mut self, config: &str) -> Result<(), String> {
        self.macros = Macros::read(config).map_err(|why| why.0)?;
        let names = Names::read(config).ok_or("too many macros")?;
        self.controller.set_names(&names);
        self.has_macros = true;
        Ok(())
    }

    /// Does for the controller what the other core does: works macros out. Whether there was
    /// anything to do.
    fn see_to_macros(&mut self) -> bool {
        // Without any, somebody else sees to it.
        if let Some((no, bed, heights)) = self.controller.bed_measured()
            && self.macros.knows_measured() != Some(no)
        {
            self.macros.measured(no, &bed, heights);
        }
        let asks = self.controller.asks().filter(|_| self.has_macros);
        let Some(ask) = asks else {
            return false;
        };
        let mut lines = Vec::new();
        match self.macros.go_on(ask.call(), &ask.stands, &mut lines) {
            Ok(is_last) => {
                let answer = Answer::Lines(&lines, is_last);
                self.controller.answer(ask.id, answer);
            }
            Err(why) => {
                self.said = Some(why.0);
                self.controller.answer(ask.id, Answer::Wrong);
            }
        }
        true
    }

    /// Has it obey these lines, which are of no job, and goes on until that is done. `false` if
    /// it cannot.
    pub fn errand(&mut self, lines: &str) -> bool {
        let before = self.controller.status().state;
        if !self.macros.tell(lines) || self.controller.command(Command::Errand).is_err() {
            return false;
        }
        self.step();
        self.until(600, |m| {
            m.controller.status().state == before && !m.macros.wants()
        })
    }

    /// Starts a job.
    pub fn start(&mut self, job: &str) {
        self.job = job.as_bytes().to_vec();
        self.controller
            .command(Command::Start(self.job.len() as u32))
            .expect("the machine is free");
    }

    /// Goes back to where a job was when the power went.
    /// What a bed was like that `place` has is taken from [`Self::heights`].
    pub fn return_to(&mut self, job: &str, place: &Place) {
        self.has_heights();
        self.job = job.as_bytes().to_vec();
        self.controller
            .return_to(place)
            .expect("the machine is free");
    }

    /// What whoever has it go on after the power was gone has to know besides: how uneven its bed is.
    pub fn measured(&self) -> Vec<f32> {
        let known = self.controller.bed_measured();
        known.map_or(Vec::new(), |(_, _, heights)| heights.to_vec())
    }

    /// Takes the nozzle off a print, if it is this hot.
    pub fn put_aside(&mut self, place: &Place, warm: f32) -> Result<(), Refusal> {
        self.has_heights();
        self.controller.put_aside(place, warm)
    }

    fn has_heights(&mut self) {
        let to = self.controller.bed_heights();
        to[..self.heights.len()].copy_from_slice(&self.heights);
    }

    /// The axis that the head goes away from the bed along.
    fn up(&self) -> usize {
        if self.profile.belt.is_some() { 1 } else { 2 }
    }

    /// Whether the probe feels the bed, with the head at `at`.
    fn feel(&mut self, probe: Probe, at: [f64; 4]) -> bool {
        let there = [0, 1].map(|i| at[i] + f64::from(probe.offset[i]));
        let up = match self.up() {
            // How far the nozzle is from a belt.
            1 => at[1],
            // Where the probe is a gantry may be higher than where the nozzle is.
            _ => at[2] + self.askew(there) - self.askew([at[0], at[1]]),
        };
        let touches =
            up - f64::from(probe.height) - self.probe_off <= (self.bed)(there[0], there[1]);
        if !probe.pin {
            return touches;
        }
        let (mut out, told, mut shows) = self.pin;
        let tell = self.outputs.pin_says == Some(PinSays::Out);
        // Told once, it comes out once.
        if tell && !told {
            out = true;
        }
        if self.outputs.pin_says == Some(PinSays::In) && !self.pin_hangs {
            out = false;
        }
        // It is told to touch while its pin is in.
        let says = self.outputs.pin_says == Some(PinSays::Touch) && !out;
        let across = (0..2).any(|i| (at[i] - self.before[i]).abs() > 0.002);
        self.before = [at[0], at[1]];
        self.dragged += u32::from(out && across);
        shows = shows.saturating_sub(1);
        if out && touches {
            // It snaps in, and says so for a moment.
            (out, shows) = (self.pin_stays, 10);
        }
        self.pin = (out, tell, shows);
        (shows > 0 || says || self.pin_hangs) && !self.pin_is_off
    }

    /// Lets so much time go by at once in which nothing changes, in hours.
    pub fn sleep(&mut self, hours: u32) {
        self.ms = self.ms.wrapping_add(hours * 3_600_000);
    }

    /// Goes on by a millisecond.
    pub fn step(&mut self) {
        let at = self.position();
        if !self.no_filament {
            self.went_by += (at[3] - self.fed_before).abs();
        }
        self.fed_before = at[3];
        let mut inputs = Inputs {
            buttons: self.buttons,
            probe: at[2] <= self.plate || self.stock.is_some_and(|top| at[2] <= top(at[0], at[1])),
            no_filament: self.no_filament,
            // The pin changes every 3 mm, as those that can be bought do.
            wheel: self.went_by % 6.0 >= 3.0,
            feels: core::array::from_fn(|i| {
                let kind = self.profile.feelers[i].map(|feeler| feeler.kind);
                match kind {
                    Some(FilamentSensor::Wheel(_)) if self.feels[i] => at[3].rem_euclid(6.0) >= 3.0,
                    Some(FilamentSensor::Wheel(_)) => false,
                    _ => self.feels[i],
                }
            }),
            open: self.open,
            uncooled: self.uncooled,
            ..Inputs::default()
        };
        let kinematics = self.profile.engine.machine.kinematics;
        let hangs = kinematics.hangs().unwrap_or_default();
        let carriages = self.motors.carriages();
        for i in 0..3 {
            let home = self.profile.home[i];
            let at = match i {
                _ if hangs[i] => carriages[i],
                0 if matches!(kinematics, Kinematics::Polar(_)) => at[0].hypot(at[1]),
                // Next to its motor.
                2 if !self.lifts.is_empty() => {
                    self.start[2] + self.motors.height(2) + self.lifts[0].1
                }
                _ => at[i],
            };
            let end = self.ends[i] + self.rough.off.get(i).unwrap_or(&0.0);
            let there = if home.at_max { at >= end } else { at <= end };
            inputs.home[i] = self.switches && there && !home.by_hand;
        }
        // Those of the other motors are as high as the first's, or as far along.
        for (i, motor) in self.motors.more.iter().enumerate() {
            if motor.switch.is_none() {
                continue;
            }
            let line = usize::from(motor.line);
            if matches!(motor.role, Role::Manual(..)) || line == 3 {
                inputs.more[i] = (self.ends_of)(self.motors.height(i + 4));
                continue;
            }
            if line > 3 && motor.role != Role::Carriage {
                // Another carriage beside the first one of its axis.
                let rows = self.profile.rows.expect("it has lines of its own");
                let by = rows.more[line - 4].expect("it goes by something");
                let axis = (0..3).find(|i| by[*i] != 0.0).expect("it goes by an axis");
                let home = self.profile.home[axis];
                let end = self.ends[axis];
                let there = if home.at_max {
                    at[axis] >= end
                } else {
                    at[axis] <= end
                };
                inputs.more[i] = self.switches && there;
                continue;
            }
            if motor.role == Role::Carriage {
                let shared = self.profile.carriages.expect("it has one");
                let mut all = shared.in_order().map(|(at, _)| at);
                let its = all.find(|at| shared.all[*at].unwrap().motor == Some(i as u8 + 4));
                // Or it has a switch of its own, where that of the other motors is that move the same.
                let moves = || {
                    let by = self.profile.rows.unwrap().more[line - 4].unwrap();
                    (3..CARRIAGES).find(|at| by[*at] != 0.0).unwrap()
                };
                let gone = match (self.motors.rows, its) {
                    (Some(_), Some(its)) => self.motors.gone()[its],
                    _ => self.motors.height(i + 4),
                };
                let its = its.unwrap_or_else(moves);
                let home = shared.all[its].unwrap().home;
                let (at, end) = (self.others[its - 3] + gone, f64::from(home.at));
                inputs.more[i] = if home.at_max { at >= end } else { at <= end };
                continue;
            }
            let home = self.profile.home[line];
            let same = self.motors.more[..i]
                .iter()
                .filter(|m| m.line == motor.line);
            let off = self
                .lifts
                .get(1 + same.count())
                .map_or(0.0, |(_, off)| *off);
            let at = self.start[line] + self.motors.height(i + 4) + off;
            let end = self.ends[line];
            inputs.more[i] = self.switches && if home.at_max { at >= end } else { at <= end };
        }
        if let Some((place, height)) = self.pad {
            let near = (0..2).all(|i| (at[i] - place[i]).abs() < 4.0);
            inputs.presses.0 = near && at[2] <= height;
        }
        if let Some(probe) = self.profile.probe {
            let felt = self.switches && self.feel(probe, at);
            if probe.eddy.is_some() {
                // Only its board knows.
            } else if probe.homes {
                inputs.home[self.up()] = felt;
            } else {
                inputs.probe |= felt;
            }
        }
        if self.hand {
            let pin = self.profile.probe.is_some_and(|probe| probe.pin);
            let homes = self.profile.probe.is_some_and(|probe| probe.homes);
            (inputs.home[0], inputs.home[1]) = (true, true);
            inputs.home[2] |= !(pin && homes);
            inputs.probe |= !pin;
        }
        if !self.is_shown_shaken {
            for shaken in self.shaken.drain(..) {
                match shaken {
                    Shaken::Tape(which, taped) => self.taped.push((which, taped)),
                    shaken => self.finder.hear(&shaken),
                }
            }
        }
        // On the chip that is the other core's, which takes a few seconds.
        for _ in 0..4 {
            if let Some((what, found)) = self.finder.work() {
                let done = self.controller.command(Command::Shaped(what.axis, found));
                if let (Ok(()), Some(found)) = (done, found) {
                    self.macros.keep_found(&what, &found);
                }
            }
        }
        let near = self.controller.is_seeking();
        if let Some(boards) = &mut self.boards {
            let mut at_end = [0, 1, 2].map(|i| self.profile.home[i].stalls && inputs.home[i]);
            let went = [0, 1].map(|i| at[i] - self.was[i]);
            self.was = [at[0], at[1]];
            if matches!(kinematics, Kinematics::CoreXy) {
                // Either motor feels whatever the head runs into, if it does run.
                let pushes = |i: usize| {
                    let out = if self.profile.home[i].at_max {
                        1.0
                    } else {
                        -1.0
                    };
                    // Only what goes fast enough is felt.
                    at_end[i] && went[i] * out > 0.02
                };
                let in_dock = |dock: &[f64; 3]| {
                    (at[0] - dock[0]).abs() < dock[2] && at[1] <= dock[1] && went[1] < -0.02
                };
                let ends = |i: usize| {
                    let out = if self.profile.home[i].at_max {
                        -1.0
                    } else {
                        1.0
                    };
                    let is_there = |end: f64| (at[i] - end) * out >= 0.0 && went[i] * out > 0.02;
                    self.far_ends[i].is_some_and(is_there)
                };
                let in_dock = ends(0) || ends(1) || self.docks.iter().any(in_dock);
                let pushes = in_dock || pushes(0) || pushes(1);
                (at_end[0], at_end[1]) = (pushes, pushes);
                let rough = &mut self.rough;
                let alone = (went[0].abs() - went[1].abs()).abs() < 1e-4 && went[0] != 0.0;
                if rough.round > 0.0 && pushes && !in_dock && !rough.pushed && !alone {
                    // Its motors slip by some rounds: the head goes along the end, and may be pushed back by it.
                    let i = usize::from(went[1].abs() > went[0].abs());
                    let along = (rough.next() * 5.0).floor() - 2.0;
                    let out = if self.profile.home[i].at_max {
                        1.0
                    } else {
                        -1.0
                    };
                    self.start[i] -= out * (along % 2.0).abs() * rough.round / 2.0;
                    self.start[1 - i] += along * rough.round / 2.0;
                }
                if rough.pushed && !pushes {
                    rough.scatter =
                        [0, 1].map(|_| (rough.next() * 4.0).floor() / 3.0 * rough.apart);
                }
                rough.off = [0, 1].map(|i| {
                    let out = if self.profile.home[i].at_max {
                        1.0
                    } else {
                        -1.0
                    };
                    let more = if alone { rough.alone[i] } else { 0.0 };
                    out * (rough.scatter[i] + more)
                });
                rough.pushed = pushes;
            }
            if self.held_up > 0 {
                // Its motors slip meanwhile, and nobody knows by how much.
                self.held_up -= 1;
                at_end[0] = true;
                self.start[0] += 0.4;
                self.start[1] -= 0.25;
            }
            let temps = core::array::from_fn(|i| self.blocks[i].now);
            boards.look(self.ms, &mut inputs, temps, at_end);
            // The nozzle goes into the bed, and the harder it does the further it bends.
            let [x, y, z] = [0, 1, 2].map(|i| at[i] + self.nozzle[i]);
            let below = (self.bed)(x, y) + self.probe_off - z;
            let mut filament = None;
            if let Some(prusa) = boards.prusa() {
                if let Some(mmu) = &mut prusa.mmu {
                    mmu.run(at[3]);
                    filament = Some(mmu.is_in_head());
                }
                prusa.over = [x, y, z];
            }
            if let Some(is_there) = filament {
                boards.second = if is_there { 60_000 } else { 10_000 };
            }
            let ([hangs, pulls, leaves], touches) = &mut self.ooze;
            if *touches && below < -*hangs - 0.2 {
                *hangs = (*hangs - *leaves).max(0.0);
            }
            *touches = below > 0.0 || *touches && below >= -*hangs - 0.2;
            let pull = match *touches && below < 0.0 && *hangs > 0.0 {
                true => *pulls * (1.0 + below / *hangs).max(0.0),
                false => 0.0,
            };
            // Beside a wall it is as wide as where that touches it.
            let deep = |[from, to]: &[[f64; 2]; 2]| {
                let in_it = [0, 1].map(|i| {
                    let at = [x, y][i];
                    (at - from[i] + NOZZLE_RADIUS).min(to[i] + NOZZLE_RADIUS - at)
                });
                in_it[0].min(in_it[1]).max(0.0)
            };
            let beside = self.walls.iter().map(deep).fold(0.0, f64::max);
            // A coil is beside it, and the bed gives way below that as well.
            let probe = self.profile.probe;
            let [x, y] = probe.map_or([0.0; 2], |probe| probe.offset.map(f64::from));
            let gives = 0.9 * below.max(0.0);
            let high = at[2] + self.coil_high - (self.bed)(at[0] + x, at[1] + y) + gives;
            let pushed = self.stiff * (below.max(0.0) + beside);
            boards.pushed(pushed - pull + self.leans, high);
            self.pushed = self.pushed.max(self.stiff * below);
            let now = u64::from(self.ms) * 1000;
            inputs.weighs = boards.boards.weighs(now);
            inputs.jumped = boards.boards.jumped(now);
            inputs.rounds = boards.boards.rounds(self.controller.rounds());
            inputs.crash = boards.boards.crash(now);
            inputs.phased = boards.boards.is_phased();
            if let Some(got) = boards.boards.want(self.controller.question()) {
                self.controller.gets(got);
            }
            if let Some(samples) = boards.boards.coil() {
                self.macros.hears_coil(samples);
            }
            let shakes = self.controller.shakes();
            let now = u64::from(self.ms) * 1000;
            inputs.shakes = boards.boards.shake(now, shakes, |shaken| {
                self.shaken.push(shaken);
            });
            let tapes = self.controller.tapes();
            let shaken = &mut self.shaken;
            boards.boards.record(tapes, |taped| shaken.push(taped));
            self.controller.set_boards(boards.boards.stands());
            self.controller.set_far(boards.boards.far());
            if let Some((board, fault)) = boards.boards.fault() {
                self.controller.board_fails(board, fault);
            }
        }
        if self.controller.is_cut()
            && self.outputs != Outputs::default()
            && let Some(boards) = &mut self.boards
        {
            self.outputs = Outputs::default();
            boards.set(self.ms, &self.outputs, true);
        }
        for (at, sensor) in &mut self.wired {
            sensor.warm = self.blocks[usize::from(*at)].now;
            sensor.waits();
        }
        self.wires.tend(1000, |pin, pull| {
            let on = self
                .wired
                .iter_mut()
                .filter(|(_, sensor)| sensor.pin == pin);
            // All of them feel it, whoever says something.
            let low = on.fold(false, |low, (_, sensor)| sensor.feels(pull) | low);
            low == (pull == Pull::Listen)
        });
        if self.ms.is_multiple_of(TICK_MS) {
            let [nozzle, bed] = self.outputs.heat;
            // What nothing heats the bed warms.
            let mut heat = [0.0; HEATERS];
            heat[..4].copy_from_slice(&[nozzle, bed, bed, bed]);
            for extra in self.profile.extras.all.iter().flatten() {
                if let What::Heater(at, slot) = extra.what {
                    heat[at as usize] = self.outputs.slots[slot as usize].share;
                }
            }
            self.powers.push_back(heat);
            let late = self.powers.len() > self.heat_late;
            let mut powers = match late {
                true => self.powers.pop_front().unwrap_or_default(),
                false => [0.0; HEATERS],
            };
            if let Some(boards) = &mut self.boards {
                for (power, heated) in powers.iter_mut().zip(boards.heated()) {
                    *power = heated.unwrap_or(*power);
                }
            }
            let mut readings = [Some(CHIP_TEMP); SENSORS];
            for (i, reading) in readings.iter_mut().enumerate().take(HEATERS) {
                let seen = self.blocks[i].step(powers[i], TICK_MS as f32 / 1000.0);
                *reading = (i != 0 || self.sensor && self.glitches == 0).then_some(seen);
            }
            self.glitches = self.glitches.saturating_sub(1);
            if let Some(boards) = &self.boards {
                boards.read(self.ms, &mut readings);
                for (sensor, air) in boards.boards.airs() {
                    self.controller.hear_air(sensor, air);
                }
                for (scale, weight) in boards.boards.weights() {
                    self.controller.hear_scale(scale, weight);
                }
                let turns = boards.boards.turns(u64::from(self.ms) * 1000);
                self.controller.set_turns(&turns);
            }
            self.wires.read(&mut readings);
            let gauges = match &mut self.boards {
                Some(boards) => {
                    boards.thick = self.thick;
                    boards.boards.gauges(u64::from(self.ms) * 1000)
                }
                None => self.thick.map(Some),
            };
            self.controller.hear_thickness(gauges);
            self.outputs = self.controller.tick(self.ms, readings);
            if let Some(boards) = &mut self.boards {
                boards.set(self.ms, &self.outputs, self.controller.status().holds);
            }
            while let Some(drive) = self.controller.drive() {
                if let Some(boards) = &mut self.boards {
                    boards.set_drive(&drive);
                }
            }
            let mut next = || {
                let here = self.controller.colour(true);
                here.or_else(|| self.controller.colour(false))
            };
            while let Some(colour) = next() {
                if let Some(boards) = &mut self.boards {
                    boards.set_light(&colour);
                }
                self.colours.push((self.ms, colour));
            }
        }
        // With more look-ahead than fits on the chip it also reads as fast as it likes.
        for _ in 0..if N > 1024 { 100 } else { 1 } {
            while !self.fed
                && let Some((at, room)) = self.controller.wants()
            {
                let from = at as usize;
                let to = from + room.min(512);
                let took = self.controller.feed(at, &self.job[from..to]);
                self.macros.sees(at, &self.job[from..from + took]);
            }
            self.macros.tick(self.ms);
            self.macros.press(self.controller.status().buttons);
            self.macros.warms(&self.controller.status());
            let status = self.controller.status();
            let pauses = matches!(status.state, State::Waiting(Reason::RanOut | Reason::Stuck));
            let now = match status.state {
                _ if pauses && !self.was_out => While::Pauses,
                State::Running => While::Prints,
                State::Idle | State::Waiting(_) => While::Rests,
                _ => While::Busy,
            };
            self.was_out = pauses;
            self.macros.feels(&status, now);
            if self.ms.is_multiple_of(100) {
                for command in self.macros.shows(&self.controller.status()) {
                    let _ = self.controller.command(command);
                }
            }
            if let (_, Some(command)) = self.macros.pulls(&self.controller.status()) {
                let _ = self.controller.command(command);
            }
            if self.macros.wants() && self.ms.is_multiple_of(100) {
                let _ = self.controller.command(Command::Errand);
            }
            for _ in 0..64 {
                if !self.controller.work() && !self.see_to_macros() {
                    break;
                }
            }
        }
        let mut words = [0; MS];
        self.controller.render(&mut words, inputs);
        let arms = self.controller.arms();
        if let Some(boards) = &mut self.boards {
            let (fine, steps) = self.controller.fine();
            boards.boards.set_phase(self.controller.phased());
            let moves = Moves {
                fine,
                steps,
                driven: self.controller.driven(),
                counts: self.controller.counts(),
                lights: self.controller.lights(),
                limp: self.controller.limp(),
            };
            let behind = BEHIND as u32 + self.controller.is_ahead();
            let arms = (arms, self.controller.coil());
            boards.play(self.ms, behind, &words, near, arms, moves);
        }
        let driven = self.controller.driven();
        self.buffer
            .push_back((words, self.controller.lights(), driven));
        let (mut words, lights, driven) = self.buffer.pop_front().expect("never empty");
        if let Some(boards) = &mut self.boards {
            boards.run(self.ms, &mut words, near, arms);
        }
        self.motors.driven = driven;
        self.play(&words, lights);
        self.go_by_boards(0..1000);
        self.ms += 1;
        let at = self.position();
        if let Some(path) = &mut self.path {
            path.push(at);
        }
    }

    /// Has the motors on boards do what they did in these microseconds of the last millisecond, unless they have.
    fn go_by_boards(&mut self, when: std::ops::Range<u32>) {
        let Some(boards) = &mut self.boards else {
            return;
        };
        boards.took.retain(|(us, motor, forwards)| {
            let now = when.contains(us);
            if now {
                self.motors.step(*motor, *us, *forwards);
            }
            !now
        });
        boards.went.retain(|(us, motor, round, by)| {
            let now = when.contains(us);
            if now && *motor < 2 {
                self.motors.goes(*motor, *round, *by);
            }
            !now
        });
    }

    /// Has the motors and the laser do what a millisecond of pulses says. Those of the
    /// extruder or the laser go to one of the two.
    fn play(&mut self, words: &[u16; MS], lights: bool) {
        let beam = self.profile.engine.machine.beam;
        let Some(beam) = beam.filter(|_| lights) else {
            self.lit = false;
            self.let_out += u32::from(self.controller.may_light());
            let Some(mut rings) = self.rings.take() else {
                return self.motors.feed(words);
            };
            for (i, words) in words.chunks(RINGS_US).enumerate() {
                self.motors.feed(words);
                let from = (i * RINGS_US) as u32;
                self.go_by_boards(from..from + RINGS_US as u32);
                rings.go(self.position());
            }
            if let Some(boards) = &mut self.boards {
                boards.shook(&rings.samples);
            }
            rings.samples.clear();
            self.rings = Some(rings);
            return;
        };
        let pins = self.profile.engine.machine.steppers[3];
        let not = !(1 << pins.step_bit | 1 << pins.dir_bit);
        // The one pin is as late as the motors' are, the other is not.
        let may = self.controller.may_light();
        self.lit = false;
        let mut before = self.position();
        for sample in words.chunks(SLOTS_PER_SAMPLE) {
            let motors: Vec<u16> = sample.iter().map(|word| word & not).collect();
            self.motors.feed(&motors);
            let high = |word: &&u16| **word & (1 << beam.bit) != 0;
            let high = sample.iter().filter(high).count();
            if !may {
                self.kept_in += high as u32;
            }
            let light = match may {
                true => high as f64 / SLOTS_PER_SAMPLE as f64,
                false => 0.0,
            };
            self.lit |= light > 0.0;
            if self.burns.is_some() {
                let now = self.position();
                let at = [0, 1].map(|i| (before[i] + now[i]) / 2.0);
                before = now;
                let burns = self.burns.get_or_insert_default();
                burns.push(Burn { at, light });
            }
        }
    }

    /// Goes on until `done`, for so many seconds at most. Returns whether it
    /// was done.
    pub fn until(&mut self, seconds: u32, done: impl Fn(&Self) -> bool) -> bool {
        for _ in 0..seconds * 1000 {
            if done(self) {
                return true;
            }
            self.step();
        }
        done(self)
    }

    /// Goes on until it has nothing to do, for so many seconds at most.
    pub fn finish(&mut self, seconds: u32) -> bool {
        self.step();
        let done = self.until(seconds, |m| {
            let status = m.controller.status();
            matches!(status.state, State::Idle | State::Stopped(_)) && !status.moving
        }) && self.controller.status().state == State::Idle;
        // For the pins to catch up.
        self.run(BEHIND as u32 + self.controller.is_ahead());
        done
    }

    /// Goes on for so many milliseconds.
    pub fn run(&mut self, ms: u32) {
        for _ in 0..ms {
            self.step();
        }
    }
}
