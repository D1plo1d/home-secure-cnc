// SPDX-License-Identifier: AGPL-3.0-or-later

//! A 3D printer or CNC machine, above its hardware.
//!
//! - [`Controller`] is the machine itself: it reads G-code, moves, heats, homes,
//!   pauses, and stops when something is wrong. It runs on the core that makes
//!   the pulses, and does no more at a time than that core can afford.
//!
//! No I/O, no `unsafe`. `docs/machine.md` explains the design.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(not(feature = "lent"))]
extern crate alloc;
#[cfg(test)]
extern crate std;

mod ahead;
mod air;
mod bend;
mod config;
mod controller;
mod extra;
mod fan;
mod feeds;
mod gcode;
mod heat;
mod motor;
mod one_wire;
mod phase;
mod pin;
mod profile;
mod script;
mod sense;
mod shake;
mod swell;
mod tables;
mod want;

pub use ahead::Ahead;
pub use air::{Air, FAN_NUMBERS, FANS, Filter, Hot, STILL, UNKNOWN};
pub use bend::{OUT, Object, SKEWS, Skew, object};
pub use config::{
    Config, EDDY, HALL, HALL_SAYS, LOAD_CELL, STUCK, Settings, Why, Wrong, bed_area, carriages_of,
    digipots, eddy, ends_of, feelers, feels_itself, firsts_of, motors_of, nozzle_fan_of,
    other_hotend, scale_pin, scales, sensor_of, setting, shares_of, steps_per_mm, thermistor_of,
};
pub use controller::{
    CRASHES, Command, Controller, Ended, Fault, Heeds, Inputs, NOZZLES, OUT_OF_HEAT, Outputs,
    PinHow, PinSays, Place, Pulled, RIDES, Reason, Refusal, Rooms, Rounds, SCREWS, SIDES, State,
    Status, TAPS, TICK_MS, TOUCHES, Tapped, Thickness, Told, Trouble, Turn, TurnGoes, Turned,
    Weighed, bed_part, bed_spots, fill,
};
#[cfg(feature = "lent")]
pub use controller::{NOTES, Notes, Space};
pub use extra::{
    BLTOUCH_PIN, BOARD_SENSORS, CHAIN_PIN, CHIP, Colour, Control, Cooling, EXTRAS, Extra, Extras,
    FILAMENT_PIN, HEATERS, KINDS, LASER_PINS, Level, Order, PROBE_PIN, Rule, SENSE_PINS, SENSORS,
    SLOTS, SPARE_PINS, Set, Slot, What, extra_sections, is_extra,
};
pub use fan::{Fan, FanConfig, NozzleFan, Share};
pub use feeds::{FEEDS, Feeds, renumbered};
pub use gcode::{Line, Unreadable, Value, Words};
pub use heat::{Block, HEAT_STEP, HeatFault, Heater, HeaterConfig, SMOOTH_TIME, Verify};
pub use hs_motion::{Bed, Curve, FOLLOWED, MEASURED, Mesh, WIDEST};

/// The most places in a row at which somebody measures something by hand, and at which a gantry is twisted.
pub const MESH: usize = 9;
pub use motor::{
    ByCarriage, CARRIAGES, Carriage, Carriages, Drive, Driven, Drives, EXTRUDERS, Feeder, Gantry,
    LIFTS, MORE_MOTORS, MOTORS, Motor, Role, Rows,
};
pub use one_wire::{OneWire, Pull, WIRED, Wires};
pub use phase::{
    Evens, LISTENS, MOST as MOST_EVEN, Pass, Passed, Phase, Phased, Tune, WAVES, Wave,
};
pub use pin::{
    BEHIND, BEHIND_LOST, BEHIND_UNKNOWN, BUTTONS, BoardFault, Boards, CUT, DOOR, Does, FEELERS,
    FIRST_SWITCHES, HEAD_BLIND, HEAD_FAULT, HEAD_LOST, MORE_SWITCHES, Ohms, PRESSED, Pin, SWITCHES,
};
pub use profile::{
    BedArea, Eddy, FAULTS, Faults, Feeler, FilamentSensor, Gauge, HomeConfig, Kind, Laser, More,
    Presses, Probe, Profile, Retraction, Samples, Shaping, Source, TILTS, Tools, usual_firsts,
};
pub use script::{Answer, Ask, LINES, NAMES, Names, Stands, command};
pub use sense::{CHIPS, COMBINED, Combined, PAIRED, Scale, Takes, Thermistor, Weather};
pub use shake::{
    ACCELEROMETERS, ANGLE_TAPE, Rang, Rings, SHAKES, Shake, ShakePlan, Shaken, Shakes, Shaking,
    Shaped, TAPES, Taped, accelerometer, accelerometers,
};
pub use swell::{Swelling, Twist};
pub use want::{ANGLES, Angles, Gathered, Got, Mmu, MmuDo, SCALES, Shook, Want, Weight, angles};

/// The nozzle, among the heaters.
pub const NOZZLE: usize = 0;
/// The bed, among the heaters.
pub const BED: usize = 1;
