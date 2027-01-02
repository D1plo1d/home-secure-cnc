// SPDX-License-Identifier: AGPL-3.0-or-later

mod crash;
mod eddy;
mod feel;
mod motors;
mod pin;
mod pull;

pub use self::motors::RIDES;
use self::motors::{Adjust, GcodeAxis, Manual, Regear, Riders, Rides, Train};
use crate::air::{self, Climate, Turning as Fans};
use crate::bend::{Bend, OUT, Object, SKEWS, Skew, plane, skew_of};
use crate::extra::{Around, Works};
use crate::feeds::{Says, renumber};
use crate::gcode::{Value, Words};
use crate::motor::{ByCarriage, Tries};
use crate::motor::{Drive, Drives};
use crate::script::{LINE, LINES, Script};
use spots::{Grid, Spot};
pub use spots::{bed_spots, fill};

use crate::phase::Evens;
use crate::shake::{Rang, Rings, ShakePlan, Shaking, Shaped};
use crate::swell::{Swells, Twist};
use crate::{
    Answer, Ask, BED, BUTTONS, BedArea, BoardFault, Boards, CARRIAGES, CUT, Colour, DOOR, Driven,
    EXTRAS, EXTRUDERS, FAN_NUMBERS, FANS, FEEDS, FEELERS, Fan, Feeds, FilamentSensor, Got,
    HEAT_STEP, HEATERS, HeatFault, Heater, Hot, Kind, Level, Line, MESH, MORE_MOTORS, Mmu, MmuDo,
    NOZZLE, Names, PRESSED, Probe, Profile, Retraction, SCALES, SENSORS, SLOTS, Samples, Set,
    Shaping, Stands, TAPES, TILTS, UNKNOWN, Want, Weather, Weight, What, command,
};
use core::ops::RangeInclusive;
use hs_motion::{
    AXES, Beam, Bed, Crooked, Curve, E, Engine, Goes, Kinematics, MEASURED, Mesh, Move, Pace,
    Refused, Room, SAMPLE_HZ, SLOT_HZ, SLOTS_PER_SAMPLE, Sweep, millimetres, units,
};
use libm::{acosf, atan2f, ceilf, fabs, fabsf, sincosf, sqrtf};

mod phase;
mod shake;
mod spots;
mod turns;
mod until;
mod weigh;

pub use crash::{CRASHES, SIDES, TAPS, TOUCHES};
pub use eddy::{Heeds, Tapped};
use eddy::{How, Way};
pub use feel::Thickness;
pub use pin::{PinHow, PinSays};
pub use pull::{NOZZLES, OUT as OUT_OF_HEAT, Pulled};

use shake::Shaky;
use turns::Turns;
pub(crate) use turns::turns;
pub use turns::{Goes as TurnGoes, Turn, Turned};
use until::Until;

/// Bytes of the job kept at hand.
const FED: usize = 8192;
/// The most steps that a motor makes in a second.
const STEPS: f32 = 460_000.0;
/// The furthest a motor turns to show which way it does, in millimetres.
const NUDGE: f32 = 20.0;
/// The most turns to measure one by, and the most in a second.
const TURNS: (f32, f32) = (20.0, 1.0);
/// The most turns until the switch of X, Y or Z is found: more than a metre of any
/// belt, and half a metre of an M8 rod.
const FIND: [f32; 3] = [40.0, 40.0, 400.0];
/// The most turns of a motor that may be near the end that has no switch.
const NEARBY: f32 = 1.0;
/// Changes that can wait for the head to get there.
const CHANGES: usize = 16;
/// How far an arc's pieces may be from the arc, in millimetres.
const ARC_ERROR: f32 = 0.005;
/// The longest that a machine waits for somebody before it lets go of what it holds, in
/// seconds: twenty days. See [`Profile::idle`].
const IDLE: f32 = 20.0 * 86_400.0;
/// How long a bed that stays warm under a print does so once the other heaters have gone off, in milliseconds: a day, so
/// that whoever comes back the next day finds the print where it was. See [`Command::BedRests`].
const BED_WAITS: u32 = 86_400_000;
/// How long the motors rest before they are switched off by `M84`, and after, in
/// milliseconds: Klipper's `DISABLE_STALL_TIME`.
const LETS: u32 = 100;
/// In a millisecond: see `Controller::moments`.
const MOMENTS: u32 = SLOT_HZ / SLOTS_PER_SAMPLE as u32 / 1000;
/// Milliseconds between two calls of [`Controller::tick`].
pub const TICK_MS: u32 = 100;
/// Those between two looks at the heaters.
const LOOK_EVERY: u32 = 3;
const _: () = assert!(HEAT_STEP == 0.3 && LOOK_EVERY * TICK_MS == 300);
/// A nozzle hotter than this drips, °C: plastic that is printed is too stiff to run by itself
/// long before.
const DRIPS: f32 = 100.0;
/// How many [`TICK_MS`] in a row the filament has to be gone to count as run out: a
/// switch bounces.
const GONE_FOR: u8 = 3;
/// How much filament there still is for the print once the switch has seen its end, in
/// millimetres: less than from any switch to the wheels that push it.
const TAIL: f32 = 10.0;
/// The furthest a job pulls filament back between two lines, in millimetres. More is to
/// take it out.
const PULLS: f32 = 15.0;
/// How far the head goes between two looks at least when it goes anywhere, in the
/// engine's units: a third of a micrometre.
const GOES: u64 = 350;
/// How fast filament is pulled back, in mm/s.
const PULL_SPEED: f32 = 35.0;
/// How far from the ends of X and Y the head waits, in millimetres, so that it does not
/// lean on a switch.
const FROM_END: f32 = 1.0;
/// How far above all else filament has to come out to fall down, in millimetres.
const FALLS: f32 = 2.0;
/// How long a spindle takes to come up to speed, in milliseconds.
const SPIN_UP: u32 = 3_000;
/// How long a laser has from being let on again until it goes on, in milliseconds: for a
/// relay to close, and for the air to get there.
const LASER_ON: u32 = 1_000;
/// The longest that a job may burn one place, in milliseconds: to get through before a cut.
const BURN: f64 = 5_000.0;
/// How long the fumes of a laser are still drawn off after a job, in milliseconds.
const FUMES: u32 = 60_000;
/// How fast the head goes round the edge of a job, for a person to look, in mm/s.
const FRAME: f32 = 100.0;
/// The most that drivers of motors are told at once.
const DRIVES: usize = 12;
/// How far below the bed the nozzle may go to find it, in millimetres.
const BELOW: f32 = 4.0;
/// How far askew what several motors move may be, each with a switch of its own, in
/// millimetres.
const ASKEW: f32 = 15.0;
/// The same for what is milled, which was touched off before: a sharp tool does not get far
/// into it if its clip is off.
const BELOW_STOCK: f32 = 1.0;
/// What is milled, before the G-code says how large it is: how high to go across it, seen from
/// its top, and how fast.
const STOCK: BedArea = BedArea {
    min: [0.0; 2],
    max: [0.0; 2],
    count: [5; 2],
    fade: [0.0; 2],
    across: [2.0, 20.0],
    zero: None,
    curve: Curve::USUAL,
    target: None,
    round: None,
};
/// How much cooler than it prints a nozzle lets go of what it has stuck to, °C, if it is
/// still hot enough to push filament: that drips less.
const LETS_GO: f32 = 40.0;
/// And how much hotter it is at least than what filament needs, °C: as a heater swings a little
/// round what it is told, it would be too cold every other moment.
const SURELY: f32 = 5.0;
/// How long the motors have to come to rest where they are switched on, in milliseconds.
const GRIPS: u32 = 500;
/// How high above a print the nozzle comes back down before a person takes it to where it
/// touches, in millimetres.
const NEAR: f32 = 1.0;
/// How much filament is pushed through to fill a nozzle that has dripped, in millimetres,
/// and how fast, in mm/s.
const FILLS: (f32, f32) = (15.0, 3.0);

/// What the controller is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Nothing, or a move by hand.
    Idle,
    /// Finding out where the axes are.
    Homing,
    /// Running a job.
    Running,
    /// Obeying a few lines that are no job, or not the one that waits: a macro that a person
    /// has called, say. See [`Command::Errand`].
    Errand,
    /// Coming to a stop, and getting out of the way.
    Pausing,
    /// Waiting for a person.
    Waiting(Reason),
    /// Going back to where it stopped.
    Resuming,
    /// Finding the place where a job was when the power went: [`Controller::return_to`].
    Returning,
    /// Giving a job up.
    Cancelling,
    /// Everything is off, until a person has had a look.
    Stopped(Fault),
}

/// Why the machine waits for a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// A person paused it.
    Asked,
    /// The job says to.
    Program,
    /// The job wants other filament.
    Filament,
    /// The job goes on with this one of its filaments, by the file's number: see
    /// [`Feeds::by_hand`].
    Feed(u8),
    /// The filament has run out.
    RanOut,
    /// The filament does not move although the motor pushes it: it has run out, is held by
    /// its roll, or cannot get through the nozzle.
    Stuck,
    /// Hardly any filament is left: [`Command::Low`].
    Low,
    /// The job wants this tool.
    Tool(u16),
    /// The nozzle is just above what was printed before the power went, and a person has to
    /// take it down to where it touches a sheet of paper on it: [`Command::Trim`], and then
    /// [`Command::Touches`].
    Height,
    /// It knows again where it was when the power went, and can go on.
    Returned,
    /// The head has been held up again and again in this print. It knows where it is.
    Crashed,
    /// Somebody opened the lid of a laser. The beam went off at once, and the head came to
    /// rest a little further on.
    Lid,
    /// The laser is not cooled any more. The beam went off at once here too.
    Cooling,
    /// Somebody opened the machine's door: [`More::door`](crate::More). It goes on by itself once that is shut.
    Door,
    /// The power is going. The nozzle is off the print, and nothing is warmed. It goes on by itself if the power
    /// stays after all.
    Power,
    /// There is no sheet on the bed: [`More::sheet`](crate::More).
    Sheet,
    /// The bed leans, or is bent, by more than [`More::uneven`](crate::More).
    Uneven,
    /// The job wants the bed so much higher that what lies on it may run into what is above:
    /// [`More::ceiling`](crate::More).
    Ceiling,
    /// The nozzle is not clean, however often it has touched the bed.
    Dirty,
    /// The nozzle has come off its head, or could not be taken again: [`More::nozzle`](crate::More). It is off. It is taken
    /// out of its dock once a person has the job go on.
    Nozzle,
    /// The part's fan (0) or the nozzle's own (1) gets power and does not turn. In the second case the nozzle is off.
    Still(u8),
}

/// What makes the machine turn everything off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Somebody pressed stop.
    Pressed,
    /// Something is wrong with this heater, or what is behind the last of them is a sensor alone:
    /// one of [`SENSORS`](crate::SENSORS).
    Heat(usize, HeatFault),
    /// This axis did not find its switch, or its switch is stuck.
    Switch(usize),
    /// The motion went wrong: a bug.
    Motion,
    /// The head was held up before anything was made that it could go on with.
    Crashed,
    /// Something is wrong with this one of the boards that it has of its own.
    Board(u8, BoardFault),
    /// Somebody opened its door while it moved without a job.
    Door,
    /// The pin of its probe does not do what it is told.
    Pin,
    /// The motor of this axis stood elsewhere in a round of its magnets than it does when its switch closes, or what
    /// drives it does not say where that is: `[endstop_phase]`.
    Phase(usize),
}

/// What is wrong with a job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// A line could not be read.
    Unreadable,
    /// It wants to go outside the machine.
    OutOfBounds,
    /// It moves before the machine knows where it is.
    NotHomed,
    /// It pushes filament through a cold nozzle.
    Cold,
    /// It pushes more of it than the settings allow: `max_extrude_only_distance`,
    /// `max_extrude_cross_section`.
    TooMuch,
    /// It wants Z to be shaken harder than `max_z_accel` and `max_z_velocity` allow.
    TooFast,
    /// It wants something hotter than the machine may be.
    TooHot,
    /// It wants something the machine does not have or do.
    CannotDo,
    /// The probe touched nothing.
    NoTouch,
    /// Its pin does not do what it is told.
    Pin,
    /// It said that it touched something before it went anywhere.
    Pressed,
    /// It felt the same place at heights that are too far apart.
    Unsteady,
    /// The bed is too uneven to be followed less and less from `fade_start` to `fade_end`, or it is nowhere as high as
    /// `fade_target`.
    Fades,
    /// The bed's screws are further apart in height than the job allows.
    Uneven,
    /// The gantry, or the bed, hangs so far askew that its motors cannot put it straight, or it
    /// does not get any straighter.
    Askew,
    /// One of the machine's macros cannot be worked out, or says that something is wrong.
    Macro,
    /// The accelerometer says nothing, or nothing that anything can be made of.
    NoShake,
    /// A motor shakes no less with what was found to even it out than without.
    Useless,
    /// The printer has a firmware of its own, which gave it up.
    Itself,
    /// The nozzle has come off before anything was made.
    Nozzle,
}

/// How the last job ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// All of it was done.
    Done,
    /// A person gave it up, or the machine stopped.
    Cancelled,
    /// This was wrong with it, on this line.
    Failed(Trouble, u32),
}

/// Where a job has got to, and all that takes to go on from there after the power has gone:
/// see [`Controller::place`]. It is worth keeping every second or so.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// How much of the job is done, in bytes. A little may be done twice, and nothing is
    /// left out.
    pub at: u32,
    /// How long the job is, in bytes.
    pub len: u32,
    /// How hot the nozzle in use and the bed were meant to be, °C.
    pub heat: [f32; 2],
    /// Which print head that was, and how hot each of them was meant to be.
    pub head: u8,
    /// See `head`.
    pub heads: [f32; EXTRUDERS],
    /// Where the job's filaments came from when it began, if somebody had said so.
    pub feeds: Option<Feeds>,
    /// The part's fan, from 0 to 1.
    pub fan: f32,
    /// Share of the job's speed.
    pub speed: f32,
    /// Where the job's zero was when it began, in the machine, in millimetres.
    pub zero: [f32; 3],
    /// How uneven the bed is, which cannot be measured with something on it.
    /// How high it is where it was measured is kept by itself: [`Controller::bed_measured`].
    pub mesh: Option<Bed>,
    /// Between which corners there is something on the bed, up to how high.
    pub made: [[f32; 3]; 2],
    /// How low the head is, or soon will be.
    pub z: f32,
    /// How much higher than that it is held, and next to the print: in a pause, or since
    /// [`Controller::put_aside`]. Zero if it is on the print.
    pub raised: f32,
    /// How high the head itself is, whatever the bed is like, and stays also when its motors are switched on again:
    /// it was known when the power went.
    pub stands: Option<f32>,
    /// The objects that somebody has left out, and from where in the job on.
    pub left_out: [Option<(Object, u32)>; OUT],
}

/// The most screws of a bed.
pub const SCREWS: usize = 8;

/// What a command came to that asks something.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Told {
    /// None did yet.
    #[default]
    Nothing,
    /// `PROBE`: how high the bed is, and where, X and Y in millimetres.
    Probe([f32; 3]),
    /// `PROBE_ACCURACY`: the highest, the lowest, the average, the middle, and by how much they
    /// differ (one standard deviation), in millimetres.
    Accuracy([f32; 5]),
    /// `SCREWS_TILT_CALCULATE`: how high the bed is at each of its screws, in millimetres, and
    /// how high it is to be.
    Screws([Option<f32>; SCREWS], f32),
    /// `BED_TILT_CALIBRATE`: how much higher it is for each millimetre of X and Y, and at zero.
    Tilt([f32; 3]),
    /// `CALC_MEASURED_SKEW`, or for `GET_CURRENT_SKEW` three of them.
    Skew([f32; 3]),
    /// `Z_OFFSET_CALIBRATION`: how much higher or lower the nozzle goes from now on.
    Offset(f32),
    /// `SHAPER_CALIBRATE`: what suits X, or Y.
    Shaped(u8, Shaped),
    /// `PHASE_STEPPING_CALIBRATE`: what evens the motor of X out, or of Y, and how much each of the two ways still shakes
    /// beside what it did, on average.
    Evens(u8, Evens, [f32; 2]),
    /// `TEST_RESONANCES`: where the head rings if it is shaken that way.
    Rings([f32; 3], Rings),
    /// A coil that feels the bed: how high the head is, how fast it swings there, in Hz, and by how
    /// much half of that was off at most.
    Heard([f32; 3]),
    /// What the last touch of the nozzle came to that such a coil has felt.
    Tapped(Tapped),
    /// What a board has said that was asked something: [`Want`].
    Got(Got),
    /// An errand came to nothing.
    Failed(Trouble),
}

/// What is put back once an errand is over that a job waits for.
#[derive(Clone, Copy, Debug)]
struct Kept {
    reason: Reason,
    modes: Modes,
    zero: [f32; 3],
    pace: Pace,
    ends: Option<Ends>,
}

/// Something to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    /// Run a job of this many bytes, to be given with [`Controller::feed`].
    Start(u32),
    /// Stop along the path and get out of the way.
    Pause,
    /// Hardly any filament is left: come to a pause as soon as the job lays none down.
    Low,
    /// Whether what it makes its next job of, or this one, gives off fumes: a filter runs then, if there is one.
    Fumes(bool),
    /// Go on although something is not as warm or as cold as the job waits for (`TEMPERATURE_WAIT`, `M191`).
    Skip,
    /// In [`Reason::Uneven`]: takes the bed all of the way down and a little further, so that the motors that lift it
    /// slip until it hangs straight, measures it once more, and goes on. Nothing may lie below it.
    Align,
    /// In a pause, pull the filament back again after some was pushed through, so that
    /// none comes out until the job goes on.
    PullBack,
    /// How hot the bed stays, °C, when the heaters go off in a pause, for a day; never hotter
    /// than the job had it. Zero, as after every pause, has it go off as well. With no job it
    /// gets that hot now, and stays so until the next one or a zero, or for a day.
    BedRests(f32),
    /// There are lines to obey that are not of the job, if there is one: it asks for them
    /// ([`Controller::asks`], with a call that is empty). Between two lines of a job that runs,
    /// and otherwise at once.
    Errand,
    /// The same with a needle, or else a spindle, while there is nothing to do: a camera is to
    /// learn how it sees the machine.
    Look,
    /// Take no notice of the filament's switch until the next job.
    NotWatched,
    /// Carry on.
    Resume,
    /// Give the job up.
    Cancel,
    /// Leave out what is left of an object of the job, or make it after all.
    LeaveOut(Object, bool),
    /// Turn everything off, now.
    Stop,
    /// Back to normal after a stop.
    Clear,
    /// Home these axes: X, Y, Z.
    Home([bool; 3]),
    /// A person has pushed every axis that has no switch to its end by hand: that is where
    /// they are. The others home after it, if they have not.
    Here,
    /// Let the motors go, so that a person can push the machine. It does not know where it is
    /// from then on.
    LetGo,
    /// Move by this much, in millimetres, at this speed, mm/s.
    Jog([f32; 3], f32),
    /// Push this much filament, in millimetres, at this speed, mm/s.
    Extrude(f32, f32),
    /// How far the filament of each tool was back when somebody wrote that down: [`Status::pulled`].
    Pulled([f32; NOZZLES]),
    /// Work with this tool from now on, if the machine has it: with it a job is done, and
    /// what [`Command::Zero`] says is remembered for each. The others are put away. What
    /// takes one of them does this by itself, as [`Command::Extrude`].
    Take(Kind),
    /// Where the filaments of the next job come from. Without it the numbers in the file are
    /// the machine's.
    Feeds(Feeds),
    /// Have filament be that of this print head, from 0: only at rest, for a person to put some
    /// in or take it out.
    Head(u8),
    /// Heat a heater to this, °C; zero for off.
    Heat(usize, f32),
    /// Turn the part's fan, from 0 to 1.
    Fan(f32),
    /// Has one of the machine's other things do something, by its place in
    /// [`Extras::all`](crate::Extras): how fast, as `SET_PIN` has it, how far or how hot, or red,
    /// green, blue and white.
    Set(u8, [f32; 4]),
    /// The same for one light of a chain, counted from one.
    Light(u8, u16, [f32; 4]),
    /// Run jobs at this share of their speed, from 0.1 to 3.
    Speed(f32),
    /// Run a laser's job at this share of its power, from 0.1 to 2, but never above the most
    /// that the machine has. At once, not with the next line.
    Power(f32),
    /// Take a laser once round this part of the job's bed, its lowest and highest X and Y,
    /// without any light, and back: for a person to see whether the sheet lies right.
    Frame([f32; 2], [f32; 2]),
    /// Call the place where the tool is zero on these axes.
    Zero([bool; 3]),
    /// Lower the tool until it touches a plate this thick, in millimetres, and
    /// call the plate's underside zero.
    TouchOff(f32),
    /// Move X, Y, Z or the filament by this much, in millimetres, slowly, whether
    /// or not the machine knows where it is: to see which way a motor turns.
    Nudge(usize, f32),
    /// Turns the motor of X, Y, Z or the filament by this many turns, at this many a
    /// second, for a person to measure how far that goes: only while nobody knows. It
    /// comes to rest where a switch is pressed on the way. By nothing, it does so now,
    /// and lets go of what [`Command::Find`] has found. X, Y and a delta's towers turn
    /// further than once only if their switch has been found, and away from it.
    Turn(usize, f32, f32),
    /// Turns the motor of X, Y or Z until the switch of that axis is pressed, by so many
    /// turns at most, at this many a second: only while nobody knows how far a turn
    /// goes. From there the whole axis is free on one side. See [`Status::found`].
    Find(usize, f32, f32),
    /// Finds out the PID settings of a heater at this temperature, °C. See
    /// [`Status::tuned`].
    Tune(usize, f32),
    /// Moves Z a little, by up to a millimetre, also to a few below the bed: to find
    /// out where the nozzle touches it.
    Trim(f32),
    /// Measures how flat the bed is.
    Level,
    /// What was found out to suit X (0) or Y from what [`Controller::shakes`] had measured, or
    /// nothing if nothing could be.
    Shaped(u8, Option<Rang>),
    /// Moves the belt on by so many millimetres, for what is on it to fall off.
    Advance(f32),
    /// At [`Reason::Height`]: the nozzle just touches a sheet this thick, in millimetres,
    /// that lies on the print.
    Touches(f32),
}

/// Why something will not be done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Not while it is doing what it is doing.
    Busy,
    /// There is nothing to do that to.
    Nothing,
    /// The machine does not know where it is: home it first.
    NotHomed,
    /// The same, and it has axes without a switch: push them to their ends first, and say so
    /// with [`Command::Here`].
    ByHand,
    /// The nozzle is too cold.
    Cold,
    /// Hotter than allowed.
    TooHot,
    /// Outside the machine.
    OutOfBounds,
    /// The machine has no such thing.
    CannotDo,
    /// One of the boards that it has of its own does not answer.
    NoBoard,
    /// Nobody has measured yet how far its motors move it.
    Unmeasured,
    /// The lid is open.
    Open,
    /// It is not cooled.
    Uncooled,
}

/// Where in a round of its magnets each motor of X, Y and Z stands, in steps, and how many of those a round has.
pub type Rounds = [Option<(u16, u16)>; 3];

/// What the machine's switches say.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Inputs {
    /// Whether the home switch of X, Y and Z is pressed.
    pub home: [bool; 3],
    /// Whether the probe touches something.
    pub probe: bool,
    /// Whether the filament has run out.
    pub no_filament: bool,
    /// The pin of a wheel that filament turns, whichever way round.
    pub wheel: bool,
    /// The same of [`Profile::feelers`]: whether there is filament, or what a wheel's pin is at.
    pub feels: [bool; FEELERS],
    /// Whether a laser's lid is open, as far as anybody knows.
    pub open: bool,
    /// Whether a laser is without cooling.
    pub uncooled: bool,
    /// How long ago the switches of X, Y and Z and the probe were pressed, in seconds, if that
    /// is only known now. It took that long to be told by the board that they are on.
    pub late: [f32; 4],
    /// Whether the nozzle presses on what feels that, and how long ago that began.
    pub presses: (bool, f32),
    /// Which of X, Y and Z the boards stop by themselves as soon as its motor feels its end, or
    /// with [`PRESSED`](crate::PRESSED) Z as soon as the nozzle presses on something, or none; nothing at all while that is changing: [`Controller::arms`].
    pub armed: Option<Option<u8>>,
    /// Whether the switches of [`Profile::motors`] are pressed, and how long ago.
    pub more: [bool; MORE_MOTORS],
    /// See [`Self::more`].
    pub more_late: [f32; MORE_MOTORS],
    /// Whether somebody presses [`Profile::buttons`].
    pub buttons: [bool; BUTTONS],
    /// Whether an accelerometer measures what [`Controller::shakes`] says.
    pub shakes: bool,
    /// The next that what [`Probe::weighs`] has said while [`Controller::is_weighing`].
    pub weighs: Option<Weighed>,
    /// What the nozzle is pushed with has jumped so many seconds ago, as it does if filament is stuck.
    pub jumped: Option<f32>,
    /// What says whether there is filament in the print head, if that is on the chip of a load cell.
    pub hall: Option<i32>,
    /// Where in a round of its magnets each motor of X, Y and Z stands, in steps, and how many of those a round has,
    /// once that is known after [`Controller::rounds`] has become another number.
    pub rounds: Option<Rounds>,
    /// The motors of X and Y have stopped by themselves so many seconds ago, as the head was held up
    /// while [`Controller::arms`] was [`CRASHES`].
    pub crash: Option<f32>,
    /// Whether X and Y go by currents, as [`Controller::phased`] has it. Nothing if no board can do that.
    pub phased: Option<bool>,
}

/// What something that feels the bed has measured.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Weighed {
    /// How hard the nozzle was pushed, in grams, or how fast a coil swung, in Hz.
    pub is: f32,
    /// How high that coil was over the bed by that, in millimetres: 99.9 if it was higher than it
    /// was ever seen to be, and less than nothing if it was lower.
    pub height: f32,
    /// How long ago, in seconds.
    pub ago: f32,
}

/// What to do with everything that is not a motor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Outputs {
    /// Power for the nozzle and the bed, from 0 to 1.
    pub heat: [f32; 2],
    /// How hot the bed is to be, °C, for what sees to that by itself: `HeaterConfig::is_told`. Zero is off.
    pub bed: f32,
    /// The same of the nozzle.
    pub nozzle: f32,
    /// What the board's spare pins do, for those that have something to do:
    /// [`Extras::slots`](crate::Extras).
    pub slots: [Level; SLOTS],
    /// The part's fan, from 0 to 1.
    pub fan: f32,
    /// The nozzle's own fan, which keeps the heat out of the filament above it, from 0 to 1.
    pub nozzle_fan: f32,
    /// A laser's air, from 0 to 1, which keeps the smoke off the lens and the fire down.
    pub air: f32,
    /// What draws a laser's fumes off.
    pub exhaust: bool,
    /// The spindle, in turns a minute, backwards if negative.
    pub spindle: f32,
    /// The coolant.
    pub coolant: bool,
    /// What a probe is told that has a pin to move, if anything.
    pub pin_says: Option<PinSays>,
    /// Whether there is a job.
    pub busy: bool,
}

/// How things stand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Status {
    /// What it is doing.
    pub state: State,
    /// The tool that it works with.
    pub tool: Kind,
    /// Whether it waits for the nozzle to be too cold to drip on what another tool makes.
    pub cools: bool,
    /// Whether there is a job.
    pub job: bool,
    /// How the last job ended.
    pub ended: Option<Ended>,
    /// Which print head, or which place in a changer, its filament comes from. In a job whose
    /// filaments a person changes, the number in the file of the one that is in.
    /// [`Self::NOBODY_KNOWS`]: a printer with a firmware of its own does not say.
    pub feed: u8,
    /// The heater of the print head in use, how hot that is, how hot it should be, and how hot it
    /// will be again as in [`Self::heat_again`], °C.
    pub nozzle: (u8, [f32; 3]),
    /// How far into the job it is, in bytes.
    pub at: u32,
    /// How long the job is, in bytes.
    pub len: u32,
    /// Which layer it is on, if the job says.
    pub layer: u32,
    /// How many layers it has begun to lay down. Goes up as the first line of one begins,
    /// so when Z is up and the head is where the layer starts.
    pub laying: u32,
    /// Minutes left, if the job says.
    pub minutes_left: Option<u16>,
    /// What the heaters are, °C.
    pub heat: [f32; 2],
    /// What they should be, °C.
    pub heat_target: [f32; 2],
    /// What they will be again when the job goes on, if they are off as it has waited for
    /// long, °C. Zero if not.
    pub heat_again: [f32; 2],
    /// See [`Command::BedRests`].
    pub bed_rests: f32,
    /// Nobody has used it for so long that its heaters have gone off.
    pub tired: bool,
    /// What the machine's other things are at: how fast, how much or how hot, how hot they
    /// should be, and how fast or hard they go for that. In the order of [`Extras::all`](crate::Extras).
    pub extras: [[f32; 3]; EXTRAS],
    /// The object that the job is at, and those that are left out:
    /// [`object`](crate::object()).
    pub object: Option<Object>,
    /// See [`Self::object`].
    pub left_out: [Option<Object>; OUT],
    /// What came of the last command that asks something, and how many there were.
    pub told: Told,
    /// See [`Self::told`].
    pub tells: u32,
    /// How often each sensor has read what cannot be for a moment, since the last job began:
    /// its wire may be loose.
    pub glitches: [u16; SENSORS],
    /// What the nozzle's sensor says, °C, if that has never made sense: [`Heater::odd`].
    pub odd: Option<f32>,
    /// Whether it is waiting for a heater.
    pub heating: bool,
    /// The fan, from 0 to 1.
    pub fan: f32,
    /// The spindle, turns a minute.
    pub spindle: f32,
    /// Share of the job's speed.
    pub speed: f32,
    /// Share of a laser's power: [`Command::Power`].
    pub power: f32,
    /// Whether its beam may be on at any moment: [`Controller::may_light`].
    pub may_light: bool,
    /// How often the head was held up in this job, and has found its place again.
    pub crashes: u16,
    /// How far the filaments are back from their nozzles, which are empty then. That is to be remembered.
    pub pulled: Pulled,
    /// Its fans that do not turn although they should, as bits of [`FANS`].
    pub stuck: u32,
    /// Whether its chamber is too hot, and how warm that is meant to be at most, °C, or zero.
    pub hot: Hot,
    /// See [`Self::hot`].
    pub chamber: f32,
    /// Its door is open.
    pub is_open: bool,
    /// Its job waits for something to be warm or cold, and [`Command::Skip`] has it go on.
    pub can_skip: bool,
    /// Whether its lid is open, if it has one that says so.
    pub open: bool,
    /// Whether it is without cooling, if anything says so.
    pub uncooled: bool,
    /// The boards that it has of its own, if it has any.
    pub boards: Boards,
    /// Which axes know where they are.
    pub homed: [bool; 3],
    /// Whether an axis without a switch does not know where it is, so that nothing works
    /// before [`Command::Here`].
    pub lost: bool,
    /// Where the head is, in the machine, in millimetres.
    pub position: [f32; 3],
    /// Where the job's zero is, in the machine, in millimetres.
    pub zero: [f32; 3],
    /// Filament used, in millimetres.
    pub used: f32,
    /// Filament that has gone in since it was switched on, less what came out again, in
    /// millimetres, whatever for.
    pub fed: f32,
    /// The power goes just now, or has gone and come for a moment.
    pub cut: bool,
    /// Whether there is filament, if a switch says so.
    pub filament: Option<bool>,
    /// How often a wheel that filament turns has said that it moves, if there is one.
    pub wheel: Option<u32>,
    /// Which of all that feels filament does so, as bits: the first lowest, then
    /// [`Profile::feelers`]. And which of them do not count: `SET_FILAMENT_SENSOR`.
    pub feels: u8,
    /// See [`Self::feels`].
    pub unwatched: u8,
    /// How thick it is, if anything measures that.
    pub thick: Thickness,
    /// Whether anything moves.
    pub moving: bool,
    /// Whether the switches of X, Y and Z are pressed.
    pub pressed: [bool; 3],
    /// Whether a probe that is not Z's switch feels something.
    pub felt: bool,
    /// Which of [`Profile::buttons`] somebody presses, as bits.
    pub buttons: u8,
    /// The bed's lowest and highest place, in millimetres, once it is measured.
    pub bed: Option<[f32; 2]>,
    /// Another number each time that it is: [`Controller::bed_measured`].
    pub meshed: u16,
    /// How many turns the last [`Command::Turn`] has made so far.
    pub turned: f32,
    /// The axis that rests where [`Command::Find`] has found its switch, or has only
    /// gone away from there since. Its motor should hold.
    pub found: Option<usize>,
    /// Whether the motors should be on. They jump a little when they are switched on, so
    /// not while the nozzle may stick to a print; and they are let go once nobody knows where
    /// they are.
    pub holds: bool,
    /// Which heaters are finding out their settings.
    pub tuning: [bool; HEATERS],
    /// What they have found out: `pid_kp`, `pid_ki` and `pid_kd`.
    pub tuned: [Option<[f32; 3]>; HEATERS],
    /// Along which axis the head is shaken to find out what suits it, 0 for X, and at which
    /// frequency, in Hz. Zero while it is not.
    pub shakes: Option<(u8, f32)>,
    /// How often the job did not come in time, since it began, so that the head had to slow
    /// down for no other reason.
    pub waits: u32,
    /// The fewest milliseconds of pulses that were ready since the job began. Not known here:
    /// whoever plays them can say.
    pub least: Option<u8>,
}

impl Status {
    /// Whether the bed has gone off under a job that waits, which may have come loose since.
    pub fn bed_is_off(&self) -> bool {
        matches!(self.state, State::Waiting(_))
            && self.heat_target[BED] == 0.0
            && self.heat_again[BED] > 0.0
    }

    /// See [`Self::feed`].
    pub const NOBODY_KNOWS: u8 = u8::MAX;

    /// A machine that does nothing, and of which nothing is known.
    pub fn at_rest(tool: Kind) -> Self {
        Self {
            state: State::Idle,
            tool,
            cools: false,
            job: false,
            ended: None,
            feed: 0,
            nozzle: (NOZZLE as u8, [0.0; 3]),
            at: 0,
            len: 0,
            layer: 0,
            laying: 0,
            minutes_left: None,
            heat: [0.0; 2],
            heat_target: [0.0; 2],
            heat_again: [0.0; 2],
            bed_rests: 0.0,
            tired: false,
            extras: [[0.0; 3]; EXTRAS],
            object: None,
            left_out: [None; OUT],
            told: Told::Nothing,
            tells: 0,
            glitches: [0; SENSORS],
            odd: None,
            heating: false,
            fan: 0.0,
            spindle: 0.0,
            speed: 1.0,
            power: 1.0,
            may_light: false,
            crashes: 0,
            pulled: Pulled::NONE,
            stuck: 0,
            hot: Hot::No,
            chamber: 0.0,
            is_open: false,
            can_skip: false,
            open: false,
            uncooled: false,
            boards: Boards::None,
            shakes: None,
            homed: [true; 3],
            lost: false,
            position: [0.0; 3],
            zero: [0.0; 3],
            used: 0.0,
            fed: 0.0,
            cut: false,
            filament: None,
            wheel: None,
            feels: u8::MAX,
            unwatched: 0,
            thick: Thickness::default(),
            moving: false,
            pressed: [false; 3],
            felt: false,
            buttons: 0,
            bed: None,
            meshed: 0,
            turned: 0.0,
            found: None,
            holds: false,
            tuning: [false; HEATERS],
            tuned: [None; HEATERS],
            waits: 0,
            least: None,
        }
    }
}

/// It does not read further ahead than this, in seconds, however few moves that is: what
/// somebody has it leave out is what it has not read yet. No machine takes as long to slow down.
const ENOUGH: f32 = 10.0;

/// A job that comes when there are fewer seconds of motion left than this comes late.
const LATE: f32 = 0.1;

/// More layers than are read ahead, but for those of a line or two.
const LAYERS: usize = 64;

/// A pause that waits for the head to come to where nothing is laid down, so that the
/// print has no mark of it.
#[derive(Clone, Copy, Debug)]
struct Due {
    reason: Reason,
    since: u32,
    /// How far the filament was then.
    fed: i64,
}

/// What to do once every move queued is done.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Then {
    /// Measure the bed.
    Level,
    Nothing,
    /// Wait for the nozzle to be too cold to drip.
    Cool,
    Home([bool; 3]),
    Dwell(u32),
    /// The motors are switched off, and nobody knows any more where the head is.
    LetGo,
    /// A laser burns where it is, with this power, for so many milliseconds.
    Burn(f32, u32),
    /// X and Y go no faster than that from now on, and speed up no harder, and Z: `LIMIT_AXES`.
    Limits([[f32; 2]; 2]),
    Heat(usize),
    HeatWithin(usize, f32, f32),
    Wait(Reason),
    Spin(f32),
    Probe(usize, f32, f32),
    /// Says what the last touch came to.
    Tapped,
    /// Has a board find out something.
    Asks(Want),
    /// The probe is told something.
    Pin(PinSays),
    /// Feels the bed for something.
    Feel(Purpose, How),
    /// Until all of the bed is as warm as its sensor says.
    Soak,
    /// See [`Command::Align`], and once that is done.
    Align,
    Aligned,
    /// A heater finds out its settings at this temperature.
    Tune(usize, f32),
    /// The head is shaken along these axes to find out what suits them.
    Shake(ShakePlan),
    /// It is found out how uneven this motor is, and whether the one after it as well.
    EvenOut(u8, bool),
    /// Phase stepping is used from now on, or not.
    Phase(bool),
    /// This is recorded from now on, or no more: [`Controller::tapes`].
    Tape(u8, bool),
    /// One motor moves by itself.
    Force(Force),
    /// The head goes until something is felt.
    Until(Until),
    /// The head is here, if anybody says so, and these axes know where they are, or no longer.
    Stands([Option<f32>; 3], [Option<bool>; 3]),
    /// What is to happen from now on if the head is held up.
    Minds(Option<crash::Minds>, Option<bool>),
    /// A motor by itself is switched off, or on again.
    Limp(u8, bool),
    /// Another pressure advance for a motor, smoothed over another window.
    Press(usize, f32, f32),
    /// The axes are shaped as `Modes::shaping` says.
    Shape,
    /// The extruder's motor makes so many steps for a millimetre, the other way round if
    /// less than nothing.
    Filament(usize, f32),
    /// Another print head is in use.
    Activate(u8),
    /// A motor goes by the filament of a print head, or of none.
    Sync(usize, Option<u8>),
    /// A motor goes by its carriages in another way: `regear`.
    Regear,
    /// One of several carriages does something else.
    Ride(u8, Rides),
    /// Both go back to where they were, the other one next.
    Rides(u8, f32),
    /// `SAVE_DUAL_CARRIAGE_STATE`, and `RESTORE_DUAL_CARRIAGE_STATE`, moving them if so.
    SaveRiders(u64),
    RestoreRiders(u64, Option<f32>),
    /// A `[manual_stepper]` moves.
    Manual(Manual),
    /// Such a motor with this line of its own is an axis of G-code from now on, or no longer.
    Axis(u8, Option<GcodeAxis>),
    /// Go by how uneven the bed is, or no longer.
    Follow(bool),
    /// Go there by the switches alone, whatever the job counts from and however uneven the bed
    /// is, so fast.
    Go([Option<f32>; 3], f32),
    /// Go by how uneven the bed is as somebody has found out.
    Given(BedArea),
    /// The probe's own lines have been gone through.
    Prepared,
    /// It is there. Whether it followed the bed before.
    Gone(bool),
    /// How twisted the gantry is along an axis: how many places, from where, and to where.
    Twists(u8, u8, [f32; 2]),
    /// And by how much it is at one of them.
    Twisted(u8, u8, f32),
    /// Look that up for a nozzle that is somewhere else.
    Shift([Option<f32>; 3]),
    Cancel,
    Finish,
    /// An errand is over.
    Done,
}

/// Something other than a move.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Change {
    Fan(f32),
    /// How the chamber is to be.
    Air(air::Say),
    Heat(usize, f32),
    /// A laser's air.
    Blow(bool),
    /// One of the machine's other things.
    Extra(u8, Set),
    /// What drives a motor.
    Drive(Drive),
}

/// What a job waits for before its next line.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    Moves(Then),
    /// Until the motor that goes by itself is there that this is about, or all of them.
    Alone(Then),
    /// So many milliseconds after [`Controller::moments`] was this. The motors let go then,
    /// if that is what it is for.
    Until(u32, u32, bool),
    Heat(usize),
    HeatWithin(usize, f32, f32),
    /// See [`Then::Soak`].
    Soak,
    /// The nozzle still drips.
    Cool,
    Probe,
    /// A heater finds out its settings.
    Tune(usize),
    /// A board finds out something, since then.
    Asks(Want, u32),
    /// The probe is told something.
    Pin,
}

/// A move of the job that waits for what comes before it.
#[derive(Clone, Copy, Debug)]
struct Pending {
    to: [f64; 3],
    extrude: f32,
    speed: f32,
    beam: Beam,
}

/// `FORCE_MOVE` and `STEPPER_BUZZ`: one motor moves, and nobody takes any notice.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Force {
    /// X, Y, Z or the filament; or a delta's tower.
    motor: usize,
    by: f32,
    speed: f32,
    accel: f32,
    /// How many more times it goes to and fro, twice, and whether it is moving.
    left: u8,
    moves: bool,
    /// Where the head is as far as anybody knows, the acceleration until then, and whether it
    /// went by how uneven the bed is.
    from: [f32; 3],
    paces: f32,
    follows: bool,
}

/// Klipper's `STEPPER_BUZZ`: how far, how fast, how often there and back, and how long it rests
/// there and here, in milliseconds.
const BUZZ: (f32, f32, u8, [u32; 2]) = (1.0, 4.0, 10, [50, 450]);
/// Places closer than this, in millimetres, are one.
const SAME: f64 = 1e-6;
/// The most loops in each other: `SDCARD_LOOP_BEGIN`.
const LOOPS: usize = 4;

/// A motor that turns to be measured.
#[derive(Clone, Copy, Debug)]
struct Turning {
    /// X, Y, Z or the filament.
    axis: usize,
    /// What the engine has for one turn, in millimetres.
    turn: f32,
    /// Where it began, as the engine has it.
    from: f32,
    /// The switches that were pressed then, or not since.
    pressed: [bool; 3],
    /// Which way its switch is, and how much is known of it.
    way: f32,
    found: Found,
}

/// Whether an axis is known to be next to its switch.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Found {
    No,
    /// It is on its way there.
    Looking,
    /// It has been there, and has gone away by less than a turn at a time since.
    Yes,
    /// It has gone away far enough to measure. Nothing says how much room is left.
    Left,
}

/// What closes when it is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Feels {
    /// The axis's own switch.
    Switch,
    /// Any axis's.
    Any,
    /// Any of the axis's, if its motors have one each.
    Line,
    /// That of one of [`Profile::motors`].
    Own(u8),
    /// The same, once it is let go of.
    Not(u8),
    /// [`Inputs::probe`].
    Probe,
    /// [`Inputs::presses`].
    Pressed,
    /// That one of the first motors is held up, whichever way the head goes.
    Held(u8),
    /// That the nozzle is pushed from beside.
    Side,
}

/// Looking for a switch.
#[derive(Clone, Copy, Debug)]
struct Seek {
    /// Which axis moves.
    axis: usize,
    feels: Feels,
    /// Speed, with the sign of the direction.
    speed: f32,
    /// Where it set off.
    from: f32,
    /// Where the axis was when the switch was pressed.
    hit: Option<f32>,
}

/// How far something went in the last `time` seconds that set off from rest, sped up by `accel`
/// until it was as fast as `speed`, and has gone `gone` by now.
fn since(gone: f32, speed: f32, accel: f32, time: f32) -> f32 {
    let (gone, ramp) = (gone.max(0.0), speed * speed / (2.0 * accel));
    let takes = match gone < ramp {
        true => sqrtf(2.0 * gone / accel),
        false => speed / accel + (gone - ramp) / speed,
    };
    let then = (takes - time).max(0.0);
    let before = match then < speed / accel {
        true => accel * then * then / 2.0,
        false => ramp + speed * (then - speed / accel),
    };
    gone - before
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HomeStep {
    /// Up a little first, as the head may be anywhere.
    Hop,
    /// The carriages of a delta go up together until the first is there.
    Together,
    /// That one's switch has closed.
    Arrived,
    Next,
    GoOver,
    Free,
    Seek,
    Back,
    Touch,
    Off,
    /// All of its motors are as far from their switches.
    Even,
    /// Not lower than that when all have homed.
    Stay,
}

#[derive(Clone, Copy, Debug)]
struct Homing {
    axes: [bool; 3],
    /// Whether Z was asked for, though a belt has none to look for.
    z: bool,
    axis: usize,
    step: HomeStep,
    /// Which of its motors, if they have a switch each: see [`Controller::switched`].
    group: u8,
    /// How many carriages of an axis with several have homed.
    riders: u8,
    /// How much further the axis is than its switch says: see [`Controller::turned`].
    turned: Option<f32>,
    /// Whether a job asked for it.
    job: bool,
    /// Where X and Y were before it went to where Z homes, if it is to go back there.
    back: Option<[f32; 2]>,
    /// Z homes where the head is: `[homing_override]` has seen to that, as with Klipper.
    here: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LevelStep {
    /// Go over the next place.
    Go,
    /// Feel for the bed.
    Feel,
    /// Write down where it was.
    Note,
}

/// What the bed is felt for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Purpose {
    /// How flat it is, at these places.
    Mesh(BedArea),
    /// How high it is where the head is: `PROBE`.
    Here([f32; 3]),
    /// The same so many times: `PROBE_ACCURACY`.
    Accuracy([f32; 3], u8),
    /// What a coil is heard to do where the head is.
    Heard([f32; 3]),
    /// How far to turn its screws: how much they may differ, and which of them is right: the
    /// first, the highest (1), or the lowest (-1).
    Screws(f32, i8),
    /// How it leans.
    Tilt,
    /// How far askew the gantry hangs, for its motors to put it straight.
    Gantry(Tries),
    /// How high the nozzle is over the probe, and by how much more it is to be off then.
    Offset(f32),
    /// Nothing: touching it again and again leaves behind what hangs on the nozzle. From where, and how many places
    /// across and along, [`WIPES`] apart, until it has been clean a few times in a row.
    Clean([f32; 2], [u8; 2]),
    /// Whether there is a sheet on the bed, here.
    Sheet([f32; 2]),
}

/// How far below the bed a sheet is looked for, in millimetres, and how often: Prusa's.
const NO_SHEET: f32 = 1.0;
const LOOKS_FOR_SHEET: u8 = 3;

/// How far apart that is, in millimetres, how high the nozzle goes in between, and how often in a row it has to be
/// clean: Prusa's.
const WIPES: f32 = 2.0;
const WIPE_LIFT: f32 = 2.0;
const WIPED: u8 = 3;
/// It is clean if the push goes away along a line as good as straight, and at the same height as the last time. How
/// good that has to be is made up.
const CLEAR: f32 = 0.9;
const LEVEL: f32 = 0.05;
/// How often a place is felt again if the nozzle did not touch it clearly.
const UNCLEAR: u8 = 3;

/// How many heights there are in one `SET_HEIGHT`.
const HEIGHTS: usize = 8;

/// The most times that a place is felt.
pub(crate) const SAMPLES: usize = 32;

/// Measuring the bed.
#[derive(Clone, Copy, Debug)]
struct Leveling {
    purpose: Purpose,
    /// How often each place is felt, and how.
    how: How,
    /// What this place came to so far, how often, and how often it had to begin again.
    seen: [f32; SAMPLES],
    sample: u8,
    tries: u8,
    /// How many places have been seen to.
    place: usize,
    /// Of a grid it is this one, and what others that say how high it is came to together.
    spot: Spot,
    sum: (f32, u16),
    step: LevelStep,
    /// Since when it stands still over that.
    rests: Option<u32>,
    /// Where the head is to be when that is done.
    back: Option<[f32; 3]>,
    /// What is known so far, but for those of a grid; not a number where it could not be felt.
    height: [f32; MESH],
    job: bool,
}

impl Leveling {
    /// Whether it is the nozzle itself that feels this place.
    fn presses(&self) -> bool {
        matches!(self.purpose, Purpose::Offset(_)) && self.place < 2
    }
}

#[derive(Clone, Copy, Debug)]
struct Arc {
    /// The two axes that it goes round along, and the one that it goes along meanwhile.
    axes: [usize; 3],
    centre: [f32; 2],
    radius: f32,
    from: f32,
    sweep: f32,
    pieces: u32,
    done: u32,
    start: f32,
    end: [f32; 3],
    extrude: f32,
    speed: f32,
    beam: Beam,
}

/// Which of the ways to light there are a job is in, as Grbl has them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lights {
    /// `M5`.
    No,
    /// `M3`: the same power however fast the head goes.
    Steady,
    /// `M4`: in proportion to how fast it goes.
    Even,
}

/// Getting back to where a job was when the power went.
#[derive(Clone, Copy, Debug)]
struct Returning {
    place: Place,
    step: Back,
    /// It only gets out of the way: [`Controller::put_aside`].
    parks: bool,
    /// It is out of the way already, this much higher than it was.
    put: Option<f32>,
    /// It is not for want of power that it has to, but as the head was held up.
    crashed: bool,
    /// There is no nozzle in the head: it has come off, or the power went as it was changed.
    bare: bool,
    /// As far as the job has been read: where the head is after that, where it last laid
    /// anything down, how much filament has gone in, and how much at most.
    end: [f32; 3],
    laid: Option<[f32; 3]>,
    fed: f64,
    furthest: f64,
    /// How hot it last said that each print head is to be.
    said: [f32; EXTRUDERS],
    /// Where two carriages on an axis are now, while it is read. After that: what they did
    /// then, and where.
    riders: Riders,
}

/// The macro that sees to it that the right nozzle is in the head before a job goes on, if there is such a one.
const TAKES: &[u8] = b"TAKE_NOZZLE";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Back {
    /// The motors of X and Y have stopped wherever they were, and those of the others do now.
    Crash,
    /// The job is read up to there, without doing any of it.
    Read,
    /// The bed gets warm, before anything pulls at what is on it.
    Bed,
    /// The nozzle gets warm enough to let go.
    Free,
    /// The motors are switched on.
    Grip,
    /// The filament goes back.
    Pull,
    /// It goes straight up.
    Up,
    /// It is over the print without a nozzle, until a person has put that back.
    Bare,
    /// The axes home that can with something on the bed.
    Home,
    /// It takes the nozzle that the job has: [`TAKES`].
    Take,
    /// Two carriages on an axis go where they were.
    Ride,
    /// It goes over what was laid down last, and a person takes it down to there.
    Height,
    /// It goes next to the print, and gets as hot as it was.
    Beside,
    /// It is filled again.
    Fill,
    /// It is, and waits until a person says so.
    Filled,
}

/// Numbers a job sets for the lines that follow.
#[derive(Clone, Copy, Debug)]
struct Modes {
    relative: bool,
    relative_e: bool,
    inches: bool,
    /// Speed, mm/s.
    feed: f32,
    /// The motion command that a line without one repeats.
    motion: u8,
    /// Which way it goes round then: `G17`, `G18` or `G19`.
    plane: u8,
    /// The extruder, as the job counts it. In double precision, because it
    /// counts up over a whole job.
    e: f64,
    /// How much filament to push for each millimetre that the job asks for (`M221`).
    flow: f64,
    /// The window that pressure advance is smoothed over, in seconds.
    smooth: f32,
    /// By how much more than `G92` said zero is moved, for X, Y, Z and the filament
    /// (`SET_GCODE_OFFSET`). It outlasts homing.
    offset: [f32; AXES],
    /// How the axes are shaped, if the job may say so.
    shaping: Option<[Shaping; 3]>,
    /// What `G10` and `G11` do, and whether the filament is back.
    retraction: Option<Retraction>,
    is_back: bool,
    /// The number behind the last `S`: turns a minute, or a laser's power.
    spindle: f32,
    lights: Lights,
    /// `M302 S155`: how hot the nozzle has to be, °C, and `M201 X4000`: the most that it may speed up, in mm/s².
    /// For files as Prusa's firmware wants them.
    coldest: f32,
    swiftest: f32,
    /// `M591`: whether it looks if filament is stuck.
    jumps: Option<bool>,
    /// How many seconds nobody may use it before the heaters go off, in this job.
    idle: f32,
}

/// How warm a room is, °C: a bed that is no warmer needs no time.
const ROOM: f32 = 25.0;

const FRESH: Modes = Modes {
    relative: false,
    relative_e: false,
    inches: false,
    feed: 25.0,
    motion: 0,
    plane: 17,
    e: 0.0,
    flow: 1.0,
    smooth: 0.0,
    offset: [0.0; AXES],
    shaping: None,
    retraction: None,
    is_back: false,
    spindle: 0.0,
    lights: Lights::No,
    coldest: f32::INFINITY,
    swiftest: f32::INFINITY,
    jumps: None,
    idle: 0.0,
};

/// What a macro says of the job. The rest of its lines come first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ends {
    /// It is to pause.
    Pauses,
    /// It goes on after that, with a macro for it if there is one.
    Resumes,
    /// Things have to be as they were before.
    GoesBack,
    Cancels,
}

/// How fast the head goes back to where it was before a pause: Klipper's `recover_velocity`.
const RECOVER: f32 = 50.0;
/// The power goes, or has gone.
#[derive(Clone, Copy, Debug)]
struct Cut {
    /// When that was said last.
    last: Option<u32>,
    /// It has been asked where the motors stand, and what has come of that.
    asked: Option<Option<Rounds>>,
    /// Where the motor that lifts the head stood when that was asked before.
    was: Option<u16>,
    /// How many steps further its rounds begin than it has counted, and how many a round has, if that is known.
    rounds: Option<(i64, i64)>,
    /// Where it was, and since when, and whether somebody finds that out now.
    moved: (i64, u32),
    measures: bool,
    /// Since which of [`Controller::moments`] it does what it does.
    since: u32,
    /// See [`Place::stands`].
    stands: Option<f32>,
}

impl Cut {
    const NONE: Self = Self {
        last: None,
        asked: None,
        was: None,
        rounds: None,
        moved: (0, 0),
        measures: false,
        since: 0,
        stands: None,
    };
}

/// The state that a pause saves.
const PAUSED: &[u8] = b"RESUME NAME=PAUSE_STATE";

/// How many states a job can have saved at a time, by different names.
const SAVED: usize = 8;

/// What `SAVE_GCODE_STATE` keeps, and `RESTORE_GCODE_STATE` brings back.
#[derive(Clone, Copy, Debug)]
struct Saved {
    /// Of the name that it goes by.
    mark: u64,
    relative: bool,
    relative_e: bool,
    feed: f32,
    speed: f32,
    flow: f64,
    e: f64,
    zero: [f32; 3],
    offset: [f32; AXES],
    /// Where the head was.
    at: [f64; 3],
}

/// What is large in a [`Controller`]: see [`hs_motion::Rooms`].
#[derive(Debug, Default)]
pub struct Rooms {
    motion: hs_motion::Rooms,
    fed: Room<u8>,
    text: Room<u8>,
    /// See [`weigh::Rise`] and [`eddy::Listen`].
    at: Room<f32>,
    felt: Room<(f32, f32)>,
    heard: Room<eddy::Heard>,
    /// How high a bed is where it was measured.
    bed: Room<f32>,
}

/// Memory for [`Rooms`], for a controller with room for `N` moves and [filters](hs_motion::Filters)
/// that remember `F` numbers. Nothing but zeros.
#[cfg(feature = "lent")]
#[derive(Debug)]
pub struct Space<const N: usize, const F: usize = { hs_motion::Filters::MOST }> {
    motion: hs_motion::Space<N, F>,
    fed: [u8; FED],
    text: [u8; LINES],
}

/// How much room [`Rooms::and`] wants for each of the parts of [`Notes`].
#[cfg(feature = "lent")]
pub const NOTES: [usize; 4] = [weigh::PLACES, weigh::SAMPLES, eddy::HEARD, MEASURED];
/// Room for what is noted while the nozzle feels the bed, which has time, and for what comes of it.
#[cfg(feature = "lent")]
pub type Notes = (
    Room<f32>,
    Room<(f32, f32)>,
    Room<(u32, f32, f32)>,
    Room<f32>,
);

#[cfg(feature = "lent")]
impl Rooms {
    /// The same with room for motors that go by themselves, and for feeling the bed.
    pub fn and(self, owns: hs_motion::Owns, (at, felt, heard, bed): Notes) -> Self {
        assert!(
            [at.len(), felt.len(), heard.len(), bed.len()] == NOTES,
            "that is no room"
        );
        Self {
            motion: self.motion.and(owns),
            at,
            felt,
            heard,
            bed,
            ..self
        }
    }
}

#[cfg(feature = "lent")]
impl<const N: usize, const F: usize> Space<N, F> {
    /// That.
    pub const NEW: Self = Self {
        motion: hs_motion::Space::NEW,
        fed: [0; FED],
        text: [0; LINES],
    };

    /// Lends it all. There is still to come what [`Rooms::and`] adds.
    pub fn lend(&'static mut self) -> Rooms {
        Rooms {
            motion: self.motion.lend(),
            fed: &mut self.fed,
            text: &mut self.text,
            at: &mut [],
            felt: &mut [],
            heard: &mut [],
            bed: &mut [],
        }
    }
}

#[cfg(not(feature = "lent"))]
impl Rooms {
    /// Room for `count` moves.
    pub fn new(count: usize) -> Self {
        let zeros = |count: usize| -> Room<u8> { alloc::vec![0; count].into() };
        Self {
            motion: hs_motion::Rooms::new(count),
            fed: zeros(FED),
            text: zeros(LINES),
            at: alloc::vec![0.0; weigh::PLACES].into(),
            felt: alloc::vec![(0.0, 0.0); weigh::SAMPLES].into(),
            heard: alloc::vec![(0, 0.0, 0.0); eddy::HEARD].into(),
            bed: alloc::vec![0.0; MEASURED].into(),
        }
    }
}

/// How a machine is that has just been switched on, for a new one, or for one that becomes another. The second gets one
/// thing after the other: all at once it would take the stack twice.
macro_rules! switched_on {
    ($does:ident($to:expr), $rooms:ident, $profile:ident, $delay:expr) => {
        $does! { $to;
        profile: *$profile,
        // It has been looked at.
        engine: Engine::sound($rooms.motion, &$profile.engine, Self::start($profile)),
        // Those come once it is where it stays: [`Self::wake`].
        heaters: [const { None }; HEATERS],
        power: [0.0; HEATERS],
        extras: Works::new(&$profile.extras),
        temps: [0.0; SENSORS],
        odd: [(0, 0); SENSORS],
        look_in: 0,
        state: State::Idle,
        delay: $delay,
        far: 0,
        tapes: 0,
        ahead: 0,
        now: 0,
        since: 0,
        fresh: true,
        fed: $rooms.fed,
        fed_from: 0,
        fed_to: 0,
        line: [0; LINE],
        line_len: 0,
        line_no: 0,
        names: Names::NONE,
        script: Script::new($rooms.text),
        ends: None,
        called: 0,
        began: 0,
        jobs: 0,
        job: false,
        feeds: [None; 2],
        opened: 0,
        feed: 0,
        soon: None,
        len: 0,
        ended: None,
        trouble: None,
        modes: FRESH,
        saved: [None; SAVED],
        hold: None,
        arc: None,
        homing: None,
        leveling: None,
        driven: Driven::FIRST,
        adjust: None,
        train: Train::new($profile),
        how_felt: How::usual(Samples::USUAL),
        straight: false,
        pressed_too: 0,
        buttons: 0,
        climate: Climate::NEW,
        fumes: false,
        turns: [UNKNOWN; FANS],
        turning_fans: Fans::NEW,
        skips: false,
        cut: Cut::NONE,
        regear: None,
        geared: None,
        shaped: [[None; CARRIAGES]; 2],
        phases: Turns::NEW,
        rounds: 0,
        hall: None,
        pushes: None,
        went: (0, 0),
        jumps: [None; 2],
        soaked: -1.0,
        sheet: false,
        may_go_down: false,
        aligns: false,
        clear: 0.0,
        wiped: 0,
        limp: 0,
        drives: [None; DRIVES],
        driven_anew: 0,
        swells: Swells::new($profile.more.swelling.as_ref()),
        lifts_anew: false,
        heights: $rooms.bed,
        meshed: 0,
        prepared: false,
        anew: false,
        within: None,
        shifted: false,
        shaking: None,
        phasing: phase::Phasing::new(match &$profile.more.phase { Some(phase) => phase.enabled, None => false }),
        measured: false,
        returning: None,
        bend: Bend::NONE,
        calls: false,
        calling: false,
        kept: None,
        before: ([0.0; 3], 0.0, [0.0; HEATERS]),
        tired: false,
        partial: false,
        measures: false,
        pending: None,
        loops: [(0, 0); LOOPS],
        looping: 0,
        looped: false,
        force: None,
        until: None,
        empty: pull::Pull::NONE,
        mmu: Mmu::NONE,
        stays_low: false,
        stopped: None,
        tilt: tilt_of($profile),
        skews: $profile.more.skews.unwrap_or([None; SKEWS]),
        told: Told::Nothing,
        tells: 0,
        put: None,
        marks: [0; 2],
        zero_before: [0.0; 3],
        tool: $profile.tools.first(),
        // The same place of the bed for each of them.
        zeros: $profile.offset.map(|[x, y]| [-x, -y, 0.0]),
        cools: None,
        connected: 0.0,
        mesh: None,
        apart: false,
        pin_fails: false,
        pin: $profile.pin().map(pin::Pin::new),
        seek: None,
        rise: weigh::Rise::new($rooms.at, $rooms.felt),
        listen: eddy::Listen::new($rooms.heard),
        tapped: Tapped::default(),
        is_bare: false,
        crashes: crash::Crashes::NONE,
        arms: None,
        lands: $profile.more.lands,
        armed: None,
        halted: false,
        around: None,
        quits: false,
        failed: false,
        takes: false,
        holds: false,
        turning: None,
        touch_off: None,
        pressed: [false; 3],
        felt: false,
        homed: $profile.known(),
        zero: [0.0; 3],
        speed: 1.0,
        layer: 0,
        layers: [0; LAYERS],
        laying: 0,
        lines: [0; LAYERS],
        opens: false,
        height: 0.0,
        minutes_left: None,
        waits: (0, false),
        used_before: 0.0,
        seen: true,
        gone: 0,
        unwatched: 0,
        felts: [feel::Felt::NEW; FEELERS],
        thick: feel::Thick::new($profile.more.gauge.as_ref()),
        wheel: (false, 0, 0),
        due: None,
        was: [0; AXES],
        across: false,
        furthest: 0,
        pull: 0.0,
        back: [0.0; 2],
        laid: None,
        fan: 0.0,
        fans: [Fan::new($profile.fan), Fan::new($profile.nozzle_fan.fan)],
        moments: 0,
        paused: 0,
        airs: [(0, Weather::default()); 4],
        weights: [Weight::NONE; SCALES],
        got: None,
        meanwhile: None,
        loose: false,
        changes: [(0, Change::Fan(0.0)); CHANGES],
        changes_waiting: 0,
        spindle: 0.0,
        coolant: false,
        power_share: 1.0,
        // Until the first look.
        open: true,
        uncooled: true,
        kept_in: None,
        burnt: None,
        reason: Reason::Asked,
        aside: None,
        parked: false,
        reheat: [0.0; HEATERS],
        bed_rests: 0.0,
        spindle_before: 0.0,
        boards: Boards::None,
        }
    };
}

macro_rules! made {
    ($to:expr; $($name:ident: $is:expr,)*) => { Self { $($name: $is,)* } };
}

macro_rules! remade {
    ($to:expr; $($name:ident: $is:expr,)*) => {
        $($to.$name = $is;)*
    };
}

/// A 3D printer or CNC machine, with room for `N` queued moves.
///
/// Call [`Self::render`] for pulses, [`Self::work`] again and again in between,
/// and [`Self::tick`] ten times a second. None of them takes long.
#[derive(Debug)]
#[cfg_attr(not(feature = "lent"), derive(Clone))]
pub struct Controller<const N: usize> {
    profile: Profile,
    engine: Engine<N>,
    heaters: [Option<Heater>; HEATERS],
    /// What they get until the next look at them.
    power: [f32; HEATERS],
    /// The machine's other things, what the sensors say that are no heater's, °C, and how often
    /// in a row and in all that was nonsense.
    extras: Works,
    temps: [f32; SENSORS],
    odd: [(u8, u16); SENSORS],
    /// Calls of [`Self::tick`] until then.
    look_in: u32,
    state: State,
    /// How far behind the renderer the pins are, in seconds.
    delay: f32,
    /// See [`Self::set_far`], and [`Self::is_ahead`].
    far: u8,
    /// See [`Self::tapes`].
    tapes: u16,
    ahead: u8,
    now: u32,
    since: u32,
    /// Nobody has told it the time yet.
    fresh: bool,

    /// Room for [`FED`] bytes.
    fed: Room<u8>,
    fed_from: u32,
    fed_to: u32,
    line: [u8; LINE],
    line_len: usize,
    line_no: u32,
    /// The names of the machine's macros, the one that a job is in, and what that has said of
    /// the job as a whole.
    names: Names,
    script: Script,
    ends: Option<Ends>,
    /// How long the line is that called it.
    called: usize,
    /// When the job began, and how many there were by then.
    began: u32,
    jobs: u32,

    job: bool,
    /// Where the job's filaments come from, if somebody has said so, and those of the next.
    /// Which place is in use of a machine with one print head and several of them. How hot the
    /// job wants a filament that is not in yet.
    feeds: [Option<Feeds>; 2],
    opened: u8,
    feed: u8,
    soon: Option<(u8, f32)>,
    len: u32,
    ended: Option<Ended>,
    trouble: Option<Trouble>,
    modes: Modes,
    saved: [Option<Saved>; SAVED],
    hold: Option<Hold>,
    arc: Option<Arc>,
    homing: Option<Homing>,
    leveling: Option<Leveling>,
    /// Which motors go by the pulses, what puts the gantry straight, how it was felt for that,
    /// and whether it is straight since the motors hold.
    driven: Driven,
    adjust: Option<Adjust>,
    /// The print heads, and the carriages.
    train: Train,
    how_felt: How,
    straight: bool,
    /// Which switches of [`Profile::motors`] are pressed, as bits, and which buttons.
    pressed_too: u16,
    buttons: u8,
    /// The chamber, and whether what is made gives off fumes.
    climate: Climate,
    fumes: bool,
    /// How fast the fans turn, and which of them do not: [`Self::set_turns`].
    turns: [u16; FANS],
    turning_fans: Fans,
    /// Somebody does not want to wait any longer: [`Command::Skip`].
    skips: bool,
    /// What becomes of it when the power goes.
    cut: Cut,
    /// What a line says that a motor goes by, and what all do as the settings have it, if that is something else, with
    /// [`Driven::turned`].
    regear: Option<Regear>,
    geared: Option<(crate::Rows, u16)>,
    /// How each of several carriages of an axis is shaped, if somebody has said so: always, and in this job.
    shaped: [ByCarriage<Option<crate::Shaping>>; 2],
    phases: Turns,
    rounds: u32,
    hall: Option<i32>,
    /// Since which of [`Self::moments`] filament has been pushed forward, if it is, and when the last two times were
    /// that the nozzle showed that it does not go.
    pushes: Option<u32>,
    /// When it was looked last how far the filament is, and how far it was.
    went: (u32, i64),
    jumps: [Option<u32>; 2],
    /// How warm all of the bed is, about, °C, by how long it has been that hot.
    soaked: f32,
    /// Whether a sheet is to be looked for again, and whether somebody has said that the bed may go higher than is
    /// safe for sure.
    sheet: bool,
    may_go_down: bool,
    /// See [`Command::Align`].
    aligns: bool,
    /// How clearly the nozzle touched the bed the last time, from 0 to 1, and how often in a row it was clean.
    clear: f32,
    wiped: u8,
    /// See [`Self::limp`].
    limp: u16,
    /// See [`Self::drive`].
    drives: [Option<Drive>; DRIVES],
    /// The motors, as bits, whose drivers have been told something since a job began.
    driven_anew: u16,
    swells: Swells,
    lifts_anew: bool,
    /// How high the bed is where it was measured, or as somebody has found out for `BED_MESH_CALIBRATE METHOD=given`:
    /// that of [`Self::measured`]. And another number each time that this is new.
    heights: Room<f32>,
    meshed: u16,
    /// Whether what a probe needs before it feels something has been done, by lines of its own.
    prepared: bool,
    /// It has to be done anew for the touch that comes.
    anew: bool,
    /// Such lines are gone through now: whether they are those before, where the head was, and
    /// whether a macro waits for them.
    within: Option<(bool, [f32; 3], bool)>,
    /// Whether a job has the mesh looked up for another nozzle.
    shifted: bool,
    /// The head is being shaken, and whether something measures that.
    shaking: Option<Shaky>,
    phasing: phase::Phasing,
    measured: bool,
    returning: Option<Returning>,
    /// What is done to the job's moves, one that waits, and the loops that it is in: how often
    /// each is still to be done, and where it begins.
    bend: Bend,
    /// Lines that are not of the job are wanted, or being obeyed.
    calls: bool,
    calling: bool,
    /// See [`Kept`].
    kept: Option<Kept>,
    /// How everything was when the errand began.
    before: ([f64; 3], f64, [f32; HEATERS]),
    /// See [`Status::tired`].
    tired: bool,
    /// The bed is to be measured before anything is laid on it, if nothing does so before.
    measures: bool,
    /// Whether it knows how uneven the bed is only where the last job wanted to know.
    partial: bool,
    pending: Option<Pending>,
    loops: [(u32, u32); LOOPS],
    looping: usize,
    looped: bool,
    force: Option<Force>,
    until: Option<Until>,
    empty: pull::Pull,
    /// What an MMU3 has said last, when somebody wanted to know.
    mmu: Mmu,
    /// It homes next without going up before.
    stays_low: bool,
    /// See [`Self::has_stopped`].
    stopped: Option<bool>,
    /// How the bed leans, and the skews that have a name.
    tilt: [f64; 3],
    skews: [Option<(u64, Skew)>; SKEWS],
    /// What something came to that was asked for last, and how often anything did.
    told: Told,
    tells: u32,
    /// The print that the head was put aside from, which is not made yet.
    put: Option<Place>,
    /// Where in the job the last move that was made to its end is, and the one after it.
    marks: [u32; 2],
    /// Where zero was when the job began.
    zero_before: [f32; 3],
    /// The tool in use, and where zero is for the others.
    tool: Kind,
    zeros: [[f32; 3]; 4],
    /// Where to go back to once the nozzle no longer drips, if it knows where it is.
    cools: Option<Option<[f32; 3]>>,
    /// How long the pulses have been the laser's, in seconds.
    connected: f32,
    /// The bed as it was measured, while the head does not follow it.
    mesh: Option<Mesh>,
    /// Whether the motors stand for themselves: a delta that has not homed.
    apart: bool,
    /// Where the probe's pin was last told to be, and when.
    pin: Option<pin::Pin>,
    /// It does not do what it is told.
    pin_fails: bool,
    seek: Option<Seek>,
    /// The nozzle goes up again from where it was pushed.
    rise: weigh::Rise,
    /// What a coil that feels the bed was heard to do, and what the last touch came to.
    listen: eddy::Listen,
    tapped: Tapped,
    is_bare: bool,
    /// How often the head was held up.
    crashes: crash::Crashes,
    /// How hard the head comes down to feel the bed, in mm/s², or zero for as usual, and how long
    /// it rests before that.
    lands: [f32; 2],
    /// Which axis is to be stopped by what its motor feels: [`Self::arms`]. Whether it is by now.
    /// And whether it has, so that what is still to come is not made.
    arms: Option<u8>,
    armed: Option<Option<u8>>,
    halted: bool,
    /// The head is among things that it could not leave straight, since the job was here, in bytes: a pause waits, and what
    /// goes wrong takes the job back to before that. And whether a person has given the job up meanwhile.
    around: Option<u32>,
    quits: bool,
    /// The errand that is on has not come to what it should.
    failed: bool,
    /// It is [`TAKES`].
    takes: bool,
    /// There has been a nozzle in the head since it was changed last, in this job.
    holds: bool,
    turning: Option<Turning>,
    /// The thickness of the plate being touched, when that is what for.
    touch_off: Option<f32>,
    /// What the home switches said last.
    pressed: [bool; 3],
    felt: bool,
    homed: [bool; 3],
    zero: [f32; 3],
    speed: f32,
    /// The layers read so far, and where in the job the last of them begin: a machine reads
    /// ahead of what it does.
    layer: u32,
    layers: [u32; LAYERS],
    /// The same of the first line that each layer lays down.
    laying: u32,
    lines: [u32; LAYERS],
    /// Whether the next line laid down is the first of its layer, and how high the last one
    /// was.
    opens: bool,
    height: f32,
    minutes_left: Option<u16>,
    /// See [`Status::waits`], and whether it waits now.
    waits: (u32, bool),
    used_before: f32,
    /// Whether the filament's switch has seen any since the last tick, for how many
    /// ticks it has not, and whether that matters to this job.
    seen: bool,
    gone: u8,
    /// Which of what feels filament does not count, as bits: [`Self::watches`].
    unwatched: u8,
    felts: [feel::Felt; FEELERS],
    thick: feel::Thick,
    /// The wheel's pin, how often it has changed, and how far the filament was meant to be
    /// then.
    wheel: (bool, u32, i64),
    /// Why it is to come to a pause at a good place.
    due: Option<Due>,
    /// Whether the head went across without laying anything down when last looked at.
    across: bool,
    /// Where the motors were meant to be last, how far the filament has been, and how far
    /// back the job has pulled it at most.
    was: [i64; AXES],
    furthest: i64,
    pull: f32,
    /// In a pause: how far back the filament is, and how far it was as the job had it, in
    /// millimetres.
    back: [f32; 2],
    /// Where the job has laid anything down: the lowest and highest X, Y and Z.
    laid: Option<[[f32; 3]; 2]>,

    fan: f32,
    /// The part's and the nozzle's.
    fans: [Fan; 2],
    /// How many times 100 µs of pulses have been made, which may wrap round.
    moments: u32,
    /// What it was when the last pause was over.
    paused: u32,
    /// See [`Self::hear_air`].
    airs: [(u8, Weather); 4],
    /// See [`Self::hear_scale`].
    weights: [Weight; SCALES],
    /// See [`Self::gets`].
    got: Option<Got>,
    /// What a board is to do while something else goes on, from this many milliseconds on.
    meanwhile: Option<(Want, u32)>,
    /// Whether the motors have been let go of since they moved last.
    loose: bool,
    changes: [(u32, Change); CHANGES],
    changes_waiting: usize,
    spindle: f32,
    coolant: bool,

    /// Share of a laser's power, what its lid and its cooling say, and when there was a job
    /// last.
    power_share: f32,
    open: bool,
    uncooled: bool,
    /// Why its beam is out until a person has the job go on.
    kept_in: Option<Reason>,
    burnt: Option<u32>,

    reason: Reason,
    /// Whether the head stepped aside for this pause and has to come back.
    aside: Option<[f32; 3]>,
    parked: bool,
    /// What to heat the nozzle and bed to again after a long pause.
    reheat: [f32; HEATERS],
    /// How hot the bed stays meanwhile.
    bed_rests: f32,
    spindle_before: f32,
    /// The boards that it has of its own, if it has any.
    boards: Boards,
}

impl<const N: usize> Controller<N> {
    /// A machine that has just been switched on. `delay` is how long the pins
    /// are behind [`Self::render`], in seconds. `None` if the profile makes no
    /// sense.
    #[cfg(not(feature = "lent"))]
    pub fn new(profile: &Profile, delay: f32) -> Option<Self> {
        Self::is_sound(profile, delay).then(|| {
            let mut new = Self::with(Rooms::new(N), profile, delay);
            new.wake();
            new
        })
    }

    fn start(profile: &Profile) -> [f32; 3] {
        let limits = &profile.engine.limits;
        [0, 1, 2].map(|i| 0.0f32.clamp(limits.min[i], limits.max[i]))
    }

    /// Whether the profile makes sense.
    pub fn is_sound(profile: &Profile, delay: f32) -> bool {
        let mut order = profile.home_order;
        order.sort_unstable();
        order == [0, 1, 2]
            && (0.0..1.0).contains(&delay)
            && profile.engine.is_sound(Self::start(profile))
    }

    /// Makes this another machine that has just been switched on, in the same room, and at
    /// once: only at rest, with every pulse out. `false` if the profile makes no sense, and it
    /// is what it was then.
    #[inline(never)]
    pub fn become_another(&mut self, profile: &Profile) -> bool {
        if !Self::is_sound(profile, self.delay) || !self.engine.has_room(&profile.engine) {
            return false;
        }
        self.renew(profile);
        self.wake();
        true
    }

    /// On its own, as there are two of them for a moment.
    #[inline(never)]
    fn renew(&mut self, profile: &Profile) {
        let rooms = self.take_rooms();
        self.refresh(rooms, profile);
    }

    #[inline(never)]
    fn take_rooms(&mut self) -> Rooms {
        Rooms {
            motion: self.engine.take_rooms(),
            fed: core::mem::take(&mut self.fed),
            text: self.script.take_room(),
            at: core::mem::take(&mut self.rise.at),
            felt: core::mem::take(&mut self.rise.felt),
            heard: core::mem::take(&mut self.listen.heard),
            bed: core::mem::take(&mut self.heights),
        }
    }

    /// The same as `new`, in this room, which has to be for `N` moves. It is to be told to [`wake`](Self::wake)
    /// where it stays: doing that here would take the stack twice.
    ///
    /// # Panics
    ///
    /// If the profile makes no [sense](Self::is_sound).
    #[inline(never)]
    pub fn with(rooms: Rooms, profile: &Profile, delay: f32) -> Self {
        Self::fresh(rooms, profile, delay)
    }

    /// On its own, and straight to where it goes, for the stack that it takes.
    #[inline(never)]
    fn fresh(rooms: Rooms, profile: &Profile, delay: f32) -> Self {
        switched_on!(made(()), rooms, profile, delay)
    }

    /// The same for one that is there.
    #[inline(never)]
    fn refresh(&mut self, rooms: Rooms, profile: &Profile) {
        switched_on!(remade(self), rooms, profile, self.delay);
    }

    /// The heaters are there, one after the other.
    #[inline(never)]
    fn add_heaters(&mut self) {
        for (to, config) in self.heaters.iter_mut().zip(&self.profile.heaters) {
            *to = config.map(Heater::new);
        }
    }

    /// The rest of being switched on.
    pub fn wake(&mut self) {
        self.add_heaters();
        self.driven = self.all_together();
        self.engine.use_laser(self.tool == Kind::Laser);
        // Nothing may light before there is a job.
        self.engine.set_dark(true);
        if self.is_delta() {
            // Where the head is depends on all three carriages, and nobody knows
            // where they are.
            self.part();
        }
    }

    /// How things stand.
    pub fn status(&self) -> Status {
        let [x, y, z, e] = self.engine.position();
        let heat =
            |f: fn(&Heater) -> f32| [NOZZLE, BED].map(|i| self.heaters[i].as_ref().map_or(0.0, f));
        Status {
            state: self.state,
            tool: self.tool,
            cools: self.cools.is_some(),
            job: self.job,
            ended: self.ended,
            feed: match (self.nozzle_of(1), self.feeds[0]) {
                (Some(_), _) => self.train.extruder,
                (None, Some(feeds)) if feeds.by_hand && self.job => feeds.first,
                _ => self.feed,
            },
            nozzle: (
                self.nozzle() as u8,
                self.heaters[self.nozzle()].map_or([0.0; 3], |h| {
                    [h.now(), h.target(), self.reheat[self.nozzle()]]
                }),
            ),
            at: if self.job {
                self.engine.mark().min(self.len)
            } else {
                0
            },
            len: self.len,
            layer: self.layer - self.ahead(self.layer, &self.layers, 0),
            laying: self.laying - self.ahead(self.laying, &self.lines, 1),
            minutes_left: self.minutes_left,
            heat: heat(Heater::now),
            heat_target: heat(Heater::target),
            heat_again: [self.reheat[NOZZLE], self.reheat[BED]],
            bed_rests: self.bed_rests,
            tired: self.tired,
            extras: self
                .extras
                .says(&self.profile.extras, &self.around(false), &self.power),
            object: self.bend.here(),
            left_out: self.bend.out().map(|out| out.map(|(object, _)| object)),
            told: self.told,
            tells: self.tells,
            glitches: core::array::from_fn(|i| {
                let heater = self.heaters.get(i).and_then(Option::as_ref);
                heater.map_or(self.odd[i].1, Heater::glitches)
            }),
            odd: self.heaters[NOZZLE].and_then(|heater| heater.odd()),
            heating: matches!(self.hold, Some(Hold::Heat(_) | Hold::HeatWithin(..)))
                || (self.state == State::Resuming && !self.is_hot()),
            fan: self.fan,
            spindle: self.spindle,
            speed: self.speed,
            power: self.power_share,
            may_light: self.may_light(),
            crashes: self.crash_count(),
            pulled: self.empty.kept,
            stuck: self.turning_fans.stuck,
            hot: self.climate.hot,
            chamber: self.climate.target,
            is_open: self.is_door_open(),
            can_skip: matches!(self.hold, Some(Hold::HeatWithin(..) | Hold::Soak)),
            open: self.is_open(),
            uncooled: self.is_uncooled(),
            boards: self.boards,
            homed: self.homed,
            lost: self.is_lost(),
            position: [x, y, z],
            zero: self.zero,
            used: e - self.used_before,
            fed: e,
            cut: self.is_cut(),
            filament: self.has_filament(),
            wheel: matches!(self.profile.sensor, FilamentSensor::Wheel(_)).then_some(self.wheel.1),
            feels: self.feelers(),
            unwatched: self.unwatched,
            thick: self.thick.says(self.modes.flow),
            moving: !self.engine.is_still(),
            pressed: self.pressed,
            felt: self.felt && !self.profile.probe.is_none_or(|probe| probe.homes),
            buttons: self.buttons,
            bed: self.engine.mesh().map(Mesh::range),
            meshed: self.meshed,
            turned: self
                .turning
                .map_or(0.0, |t| (self.engine.position()[t.axis] - t.from) / t.turn),
            found: self
                .turning
                .filter(|t| matches!(t.found, Found::Yes | Found::Left))
                .map(|t| t.axis),
            holds: self.holds(),
            tuning: self.heaters.map(|h| h.is_some_and(|h| h.is_tuning())),
            tuned: self.heaters.map(|h| h.and_then(|h| h.tuned())),
            shakes: self.shaken_at(),
            waits: self.waits.0,
            least: None,
        }
    }

    fn holds(&self) -> bool {
        let sticks = self
            .returning
            .is_some_and(|r| matches!(r.step, Back::Read | Back::Bed | Back::Free));
        !self.engine.is_still()
            || self.homed != self.profile.known()
            || ((self.job || self.returning.is_some()) && !sticks && !self.loose)
            || self
                .turning
                .is_some_and(|t| matches!(t.found, Found::Yes | Found::Left))
    }

    fn is_lost(&self) -> bool {
        let by_hand = self.profile.by_hand();
        (0..3).any(|i| by_hand[i] && !self.homed[i])
    }

    /// Refuses what moves the machine by itself, until every axis without a switch has been
    /// pushed to its end.
    fn is_placed(&self) -> Result<(), Refusal> {
        match self.is_lost() {
            true => Err(Refusal::ByHand),
            false => Ok(()),
        }
    }

    /// Steps each motor has taken, for tests.
    pub fn steps(&self) -> [i64; AXES] {
        self.engine.steps()
    }

    /// Where each motor stands, in millimetres, for tests: at rest that is less than a step
    /// from where the head is meant to be.
    pub fn stands(&self) -> [f32; AXES] {
        let (at, owes) = (self.engine.motors(), self.engine.owes());
        let motors = &self.profile.engine.machine.steppers;
        [0, 1, 2, 3].map(|i| at[i] - owes[i] / motors[i].steps_per_mm)
    }

    /// The same of the motors of [`Motor::line`](crate::Motor)s beyond the first four.
    pub fn others_stand(&self) -> [Option<f32>; hs_motion::LINES] {
        let machine = &self.profile.engine.machine;
        let all = self.engine.others();
        core::array::from_fn(|i| {
            let ([at, owes], line) = (all[i]?, machine.more[i]?);
            Some(at - owes / line.stepper.steps_per_mm)
        })
    }

    /// The pulses are on the pins so many seconds after they are rendered from now on. The machine
    /// rests.
    pub fn set_delay(&mut self, delay: f32) {
        self.delay = delay;
    }

    // ---- Commands ----

    /// Does something a person or another part of the device asks for.
    pub fn command(&mut self, command: Command) -> Result<(), Refusal> {
        match command {
            Command::Stop => {
                self.stop(Fault::Pressed);
                return Ok(());
            }
            Command::Clear => {
                return match self.state {
                    State::Stopped(_) => {
                        self.state = State::Idle;
                        self.since = self.now;
                        Ok(())
                    }
                    _ => Err(Refusal::Nothing),
                };
            }
            _ => {}
        }
        if let State::Stopped(_) = self.state {
            return Err(Refusal::Busy);
        }
        self.is_measured(command)?;
        self.has_boards(command)?;
        let moves = matches!(
            command,
            Command::Start(_)
                | Command::Resume
                | Command::Home(_)
                | Command::Jog(..)
                | Command::Nudge(..)
                | Command::Turn(..)
                | Command::Find(..)
                | Command::Errand
                | Command::Look
        );
        if moves && self.is_door_open() {
            return Err(Refusal::Open);
        }
        match command {
            Command::Fumes(fumes) => {
                self.fumes = fumes;
                Ok(())
            }
            Command::Skip => match self.hold {
                Some(Hold::HeatWithin(..) | Hold::Soak) => {
                    self.skips = true;
                    Ok(())
                }
                _ => Err(Refusal::Nothing),
            },
            Command::Align => match self.state {
                State::Waiting(Reason::Uneven) => {
                    self.aligns = true;
                    self.command(Command::Resume)
                }
                _ => Err(Refusal::Nothing),
            },
            Command::Start(len) => {
                // They are for this one, whether it begins or not.
                let feeds = self.feeds[1].take();
                if self.state != State::Idle || !self.engine.is_done() {
                    return Err(Refusal::Busy);
                }
                self.is_placed()?;
                self.is_shut()?;
                self.belt_starts_here();
                self.feeds[1] = feeds;
                self.begin(len);
                Ok(())
            }
            Command::Take(tool) => self.take(tool),
            Command::Pause => match self.state {
                State::Running if self.tool == Kind::Printer => {
                    self.pause_soon(Reason::Asked);
                    Ok(())
                }
                State::Running => {
                    self.pause(Reason::Asked);
                    Ok(())
                }
                _ => Err(Refusal::Busy),
            },
            Command::Low => match self.state {
                State::Running if self.tool == Kind::Printer => {
                    self.pause_soon(Reason::Low);
                    Ok(())
                }
                _ => Err(Refusal::Busy),
            },
            Command::PullBack => match self.state {
                State::Waiting(_) if self.aside.is_some() => {
                    self.pull_back();
                    Ok(())
                }
                _ => Err(Refusal::Nothing),
            },
            Command::Errand => self.errand(Kind::Printer),
            Command::Look => {
                let mut kinds = [Kind::Needle, Kind::Mill].into_iter();
                let kind = kinds.find(|kind| self.profile.tools.has(*kind));
                match self.state {
                    State::Idle if !self.job => self.errand(kind.ok_or(Refusal::CannotDo)?),
                    _ => Err(Refusal::Busy),
                }
            }
            Command::NotWatched => {
                self.unwatched = u8::MAX;
                Ok(())
            }
            Command::BedRests(to) if self.state == State::Idle && !self.job => {
                if !(0.0..=1000.0).contains(&to) {
                    return Err(Refusal::CannotDo);
                }
                if to > 0.0 {
                    self.take(Kind::Printer)?;
                }
                let now = self.heaters[BED].map_or(0.0, |bed| bed.target());
                // Somebody may have it hotter, for now.
                if now < to || (to == 0.0 && now <= self.bed_rests) {
                    self.heat(BED, to).map_err(|_| Refusal::TooHot)?;
                }
                self.bed_rests = to;
                Ok(())
            }
            Command::BedRests(to) => {
                if !matches!(self.state, State::Waiting(_)) || !(0.0..=1000.0).contains(&to) {
                    return Err(Refusal::CannotDo);
                }
                self.bed_rests = to;
                // It may be resting already, or be off.
                let before = self.reheat[BED];
                if before > 0.0 {
                    if self.heaters[BED].is_some_and(|bed| bed.target() == 0.0) {
                        // Somebody is there, and its day begins again.
                        self.since = self.now;
                    }
                    let _ = self.heat(BED, to.min(before));
                }
                Ok(())
            }
            Command::Resume => match self.state {
                State::Waiting(reason) if self.returning.is_none() => {
                    self.is_shut()?;
                    self.warm_again();
                    if matches!(reason, Reason::Feed(_)) {
                        // All before the change is made, and the next filament is in.
                        self.engine.set_mark(self.fed_from);
                        self.marks = [self.fed_from; 2];
                    }
                    if self.spindle_before != 0.0 {
                        self.spindle = self.spindle_before;
                        self.spindle_before = 0.0;
                        self.since = self.now;
                    } else if self.tool == Kind::Laser {
                        self.kept_in = None;
                        self.engine.set_dark(self.cools.is_some());
                        self.since = self.now.wrapping_sub(SPIN_UP - LASER_ON);
                    } else {
                        self.since = self.now.wrapping_sub(SPIN_UP);
                    }
                    self.parked = true;
                    self.state = State::Resuming;
                    Ok(())
                }
                State::Waiting(Reason::Nozzle) => {
                    self.warm_again();
                    if let Some(returning) = &mut self.returning
                        && returning.step == Back::Bare
                    {
                        returning.step = Back::Up;
                    }
                    self.state = State::Returning;
                    Ok(())
                }
                _ => Err(Refusal::Nothing),
            },
            Command::Cancel => {
                if !self.job || self.state == State::Cancelling {
                    return Err(Refusal::Nothing);
                }
                if self.around.is_some() && self.state == State::Running {
                    self.quits = true;
                } else {
                    self.cancel();
                }
                Ok(())
            }
            Command::LeaveOut(object, out) => {
                if !self.job {
                    return Err(Refusal::Nothing);
                }
                if !out {
                    self.bend.let_in(Some(object));
                } else if !self.leave_out(object) {
                    return Err(Refusal::CannotDo);
                }
                Ok(())
            }
            Command::Home(axes) => {
                if !self.is_free() || !self.engine.is_done() {
                    return Err(Refusal::Busy);
                }
                self.is_placed()?;
                if axes[self.profile.up()] && self.is_blind() {
                    return Err(Refusal::CannotDo);
                }
                self.home(axes, false);
                Ok(())
            }
            Command::Here => {
                let by_hand = self.profile.by_hand();
                if by_hand == [false; 3] {
                    return Err(Refusal::CannotDo);
                }
                if self.state != State::Idle || self.job || !self.engine.is_done() {
                    return Err(Refusal::Busy);
                }
                self.turning = None;
                self.unfollow();
                self.as_a_whole();
                let mut at = self.engine.end();
                for i in (0..3).filter(|&i| by_hand[i]) {
                    at[i] = self.profile.home[i].at;
                    self.homed[i] = true;
                }
                self.engine.set_position(at);
                self.since = self.now;
                self.home(self.homed.map(|homed| !homed), false);
                Ok(())
            }
            Command::LetGo => {
                if self.state != State::Idle || self.job || !self.engine.is_done() {
                    return Err(Refusal::Busy);
                }
                self.turning = None;
                self.let_go();
                Ok(())
            }
            Command::Jog(by, speed) => {
                if !self.is_free() {
                    return Err(Refusal::Busy);
                }
                if self.homed != [true; 3] {
                    return Err(Refusal::NotHomed);
                }
                let mut to = self.engine.end();
                for i in 0..3 {
                    to[i] += by[i];
                }
                self.push(to, 0.0, speed, Beam::Off)
                    .map_err(|trouble| match trouble {
                        Trouble::OutOfBounds => Refusal::OutOfBounds,
                        _ => Refusal::CannotDo,
                    })?;
                self.engine.go();
                self.since = self.now;
                Ok(())
            }
            Command::Nudge(axis, by) => {
                if !self.is_free() || !self.engine.is_done() {
                    return Err(Refusal::Busy);
                }
                if axis > 3 || by.is_nan() || fabsf(by) > NUDGE {
                    return Err(Refusal::CannotDo);
                }
                if axis == 3 && self.profile.tools.has(Kind::Printer) {
                    self.take(Kind::Printer)?;
                }
                if axis < 3 && self.is_curved() {
                    // One motor alone. After that it has to home again.
                    self.part();
                } else if axis < 3 && self.homed == [true; 3] {
                    let mut to = [0.0; 3];
                    to[axis] = by;
                    return self.command(Command::Jog(to, 5.0));
                }
                let mut to = self.engine.end();
                if axis < 3 {
                    to[axis] += by;
                }
                self.engine
                    .push_anywhere(Move {
                        to,
                        extrude: if axis == 3 { by } else { 0.0 },
                        speed: 5.0,
                        beam: Beam::Off,
                        mark: 0,
                    })
                    .map_err(|_| Refusal::CannotDo)?;
                self.engine.go();
                self.since = self.now;
                Ok(())
            }
            Command::Turn(axis, turns, speed) => {
                if axis == 3 && turns != 0.0 {
                    self.take(Kind::Printer)?;
                }
                self.turn(axis, turns, speed)
            }
            Command::Find(axis, turns, speed) => self.find(axis, turns, speed),
            Command::Tune(which, to) => {
                if self.state != State::Idle || self.job {
                    return Err(Refusal::Busy);
                }
                self.take(Kind::Printer)?;
                let heater = self.heaters.get_mut(which).and_then(Option::as_mut);
                self.since = self.now;
                match heater.ok_or(Refusal::CannotDo)?.tune(to) {
                    true => Ok(()),
                    false => Err(Refusal::TooHot),
                }
            }
            Command::Shaped(axis, shaped) => self.shaped(axis, shaped),
            Command::Trim(by) if self.state == State::Waiting(Reason::Height) => {
                self.trim_over_print(by)
            }
            Command::Touches(sheet) => self.touches(sheet),
            Command::Trim(by) => {
                if !self.is_free() || !self.engine.is_done() {
                    return Err(Refusal::Busy);
                }
                if self.homed != [true; 3] {
                    return Err(Refusal::NotHomed);
                }
                let (mut to, up) = (self.engine.end(), self.profile.up());
                to[up] += by;
                if by.is_nan() || fabsf(by) > 1.0 {
                    return Err(Refusal::CannotDo);
                }
                if to[up] < self.profile.engine.limits.min[up] - BELOW {
                    return Err(Refusal::OutOfBounds);
                }
                self.move_up(to[up], 2.0);
                self.since = self.now;
                Ok(())
            }
            Command::Level => {
                if !self.is_free() || self.job || !self.engine.is_done() {
                    return Err(Refusal::Busy);
                }
                if self.homed != [true; 3] {
                    return Err(Refusal::NotHomed);
                }
                if self.profile.tools.has(Kind::Printer) {
                    // How uneven the bed is only matters to that.
                    self.take(Kind::Printer)?;
                }
                match self.level(false) {
                    true => Ok(()),
                    false => Err(Refusal::CannotDo),
                }
            }
            Command::Advance(by) => {
                if self.profile.belt.is_none() || !(0.0..=5000.0).contains(&by) {
                    return Err(Refusal::CannotDo);
                }
                if self.state != State::Idle || !self.engine.is_done() {
                    return Err(Refusal::Busy);
                }
                self.belt_starts_here();
                let [x, y, _] = self.engine.end();
                let _ = self.engine.push_anywhere(Move {
                    to: [x, y, by],
                    extrude: 0.0,
                    speed: self.profile.engine.limits.axis_speed[2],
                    beam: Beam::Off,
                    mark: self.engine.mark(),
                });
                self.engine.go();
                self.since = self.now;
                Ok(())
            }
            Command::Extrude(by, speed) => {
                self.take(Kind::Printer)?;
                // What is out of the nozzle can go back out of the machine as it is.
                let is_out = by < 0.0 && self.empty.now().is_some_and(|now| now >= pull::OUT);
                if !self.is_warm() && !is_out {
                    return Err(Refusal::Cold);
                }
                if !(fabsf(by) <= 1000.0 && speed > 0.0) {
                    return Err(Refusal::CannotDo);
                }
                // What a pause pulled back comes first.
                let more = match self.state {
                    State::Waiting(_) if by > 0.0 => core::mem::take(&mut self.back[0]),
                    _ => 0.0,
                };
                if !matches!(self.state, State::Idle | State::Waiting(_)) {
                    return Err(Refusal::Busy);
                }
                // What is back from an empty nozzle, too, and faster.
                let lock = self.locks_first(by);
                let (first, by) = self.pushes_back(by);
                self.empty.went(by);
                let mark = self.engine.mark();
                let wanted = |to, extrude, speed| Move {
                    to,
                    extrude,
                    speed,
                    // It gets no further with a job by this.
                    beam: Beam::Off,
                    mark,
                };
                let done = match self.state {
                    State::Idle => {
                        let at = self.engine.end();
                        for (by, speed) in lock.into_iter().flatten() {
                            let _ = self.engine.push(wanted(at, by, speed));
                        }
                        if first > 0.0 {
                            let _ = self.engine.push(wanted(at, first, pull::BACK));
                        }
                        let done = self.engine.push(wanted(at, by, speed));
                        self.engine.go();
                        done
                    }
                    State::Waiting(_) if self.aside.is_some() => {
                        let at = self.engine.held_at();
                        for (by, speed) in lock.into_iter().flatten() {
                            let _ = self.engine.push_aside(wanted(at, by, speed));
                        }
                        self.engine.push_aside(wanted(at, by + more + first, speed))
                    }
                    _ => return Err(Refusal::Busy),
                };
                self.since = self.now;
                done.map_err(|_| Refusal::Busy)
            }
            Command::Pulled(by) => {
                self.empty.know(&by);
                Ok(())
            }
            Command::Feeds(feeds) => {
                if self.job {
                    return Err(Refusal::Busy);
                }
                if !self.has_feeds(&feeds) {
                    return Err(Refusal::CannotDo);
                }
                self.feeds[1] = Some(feeds);
                Ok(())
            }
            Command::Head(head) => {
                if self.state != State::Idle || self.job || !self.engine.is_done() {
                    return Err(Refusal::Busy);
                }
                match self.nozzle_of(1) {
                    Some(_) => self.activate(head).map_err(|_| Refusal::CannotDo),
                    None if head == 0 => Ok(()),
                    None => Err(Refusal::CannotDo),
                }
            }
            Command::Heat(which, to) => {
                if to > 0.0 {
                    self.take(Kind::Printer)?;
                }
                self.since = self.now;
                if let Some(reheat) = self.reheat.get_mut(which) {
                    *reheat = 0.0;
                }
                // Somebody is there and about to go on, and a bed takes its time.
                if which == NOZZLE && to > 0.0 && matches!(self.state, State::Waiting(_)) {
                    let bed = core::mem::take(&mut self.reheat[BED]);
                    if bed > 0.0 {
                        let _ = self.heat(BED, bed);
                    }
                }
                match self.heat(which, to) {
                    Ok(()) => Ok(()),
                    Err(Trouble::TooHot) => Err(Refusal::TooHot),
                    Err(_) => Err(Refusal::CannotDo),
                }
            }
            Command::Fan(to) => {
                if !(0.0..=1.0).contains(&to) {
                    return Err(Refusal::CannotDo);
                }
                self.fan = to;
                Ok(())
            }
            Command::Set(at, to) => {
                let extras = &self.profile.extras.all;
                let what = extras.get(at as usize).copied().flatten().map(|e| e.what);
                let what = what.ok_or(Refusal::CannotDo)?;
                if let What::Heater(heater, _) = what {
                    return self.command(Command::Heat(heater.into(), to[0]));
                }
                let set = Works::told(&what, to).ok_or(Refusal::CannotDo)?;
                self.extras.set(at.into(), set);
                Ok(())
            }
            Command::Light(at, light, to) => {
                let what = self.profile.extras.all.get(at as usize).copied().flatten();
                let sound = to.iter().all(|v| (0.0..=1.0).contains(v));
                match what.map(|extra| extra.what) {
                    Some(What::Chain(count, ..)) if sound && (1..=count).contains(&light) => {
                        let colour = to.map(|v| (v * 255.0 + 0.5) as u8);
                        self.extras.set(at.into(), Set::Colour(light, colour, true));
                        Ok(())
                    }
                    _ => Err(Refusal::CannotDo),
                }
            }
            Command::Speed(to) => {
                if !(0.1..=3.0).contains(&to) {
                    return Err(Refusal::CannotDo);
                }
                self.speed = to;
                Ok(())
            }
            Command::Power(to) => {
                if !self.profile.tools.has(Kind::Laser) || !(0.1..=2.0).contains(&to) {
                    return Err(Refusal::CannotDo);
                }
                self.power_share = to;
                self.engine.set_power(to);
                Ok(())
            }
            Command::Frame(low, high) => {
                self.take(Kind::Laser)?;
                if self.state != State::Idle || !self.engine.is_done() {
                    return Err(Refusal::Busy);
                }
                if self.homed != [true; 3] {
                    return Err(Refusal::NotHomed);
                }
                let from = self.engine.end();
                let at = |x: f32, y: f32| [x + self.zero[0], y + self.zero[1], from[2]];
                let ([left, front], [right, back]) = (low, high);
                let way = [
                    at(left, front),
                    at(right, front),
                    at(right, back),
                    at(left, back),
                    at(left, front),
                    from,
                ];
                if !way.iter().all(|to| self.engine.reaches(*to)) {
                    return Err(Refusal::OutOfBounds);
                }
                for to in way {
                    if to != self.engine.end() {
                        let _ = self.push(to, 0.0, FRAME, Beam::Off);
                    }
                }
                self.engine.go();
                Ok(())
            }
            Command::Zero(axes) => {
                if !self.is_free() || !self.engine.is_done() {
                    return Err(Refusal::Busy);
                }
                if self.homed != [true; 3] {
                    return Err(Refusal::NotHomed);
                }
                for i in (0..3).filter(|&i| axes[i]) {
                    self.zero[i] = self.engine.end()[i];
                }
                Ok(())
            }
            Command::TouchOff(plate) => {
                if !self.is_free() || !self.engine.is_done() || self.hold.is_some() {
                    return Err(Refusal::Busy);
                }
                if self.homed != [true; 3] {
                    return Err(Refusal::NotHomed);
                }
                if !(0.0..=100.0).contains(&plate) {
                    return Err(Refusal::CannotDo);
                }
                let end = self.engine.end()[2];
                let depth = (end - self.profile.engine.limits.min[2]).min(50.0);
                self.touch_off = Some(plate);
                self.probe(2, end - depth, 2.0);
                Ok(())
            }
            Command::Stop | Command::Clear => Ok(()),
        }
    }

    /// Works with this tool from now on, once the machine is at rest.
    fn take(&mut self, tool: Kind) -> Result<(), Refusal> {
        if !self.profile.tools.has(tool) {
            return Err(Refusal::CannotDo);
        }
        if tool == self.tool {
            return Ok(());
        }
        if self.state != State::Idle || self.job || !self.engine.is_done() {
            return Err(Refusal::Busy);
        }
        // Nothing stays hot or turns that nobody looks after.
        self.all_off();
        self.zeros[self.tool as usize] = self.zero;
        self.zero = self.zeros[tool as usize];
        self.tool = tool;
        self.engine.use_laser(tool == Kind::Laser);
        match self.follows_bed() {
            false => self.unfollow(),
            true if self.homed == [true; 3] && self.engine.mesh().is_none() => {
                if let Some(mesh) = self.mesh.take() {
                    self.engine.set_mesh(Some(mesh));
                }
            }
            true => {}
        }
        self.since = self.now;
        Ok(())
    }

    /// Whether what are the extruder's steps otherwise is a laser's light now. Whoever plays
    /// the pulses has to look at this before every [`Self::render`], and to have them on the
    /// right pin before anything of it is played. It only changes while the machine rests.
    pub fn lights(&self) -> bool {
        self.engine.lights()
    }

    /// Whether the tool in use goes by how uneven the bed is. If there is a print head, that
    /// was measured for it.
    fn follows_bed(&self) -> bool {
        self.tool == Kind::Printer || !self.profile.tools.has(Kind::Printer)
    }

    /// Refuses what takes knowing how far a turn of the motors goes, while nobody does.
    fn is_measured(&self, command: Command) -> Result<(), Refusal> {
        let [head @ .., filament] = self.profile.unmeasured.map(|turn| turn.is_some());
        let head = head.contains(&true);
        let unknown = match command {
            Command::Start(_) => head || (filament && self.tool == Kind::Printer),
            Command::Errand => head || filament,
            Command::Look => head || (filament && self.profile.tools.has(Kind::Needle)),
            Command::Extrude(..) | Command::Nudge(3, _) => filament,
            Command::Home(_)
            | Command::Here
            | Command::Jog(..)
            | Command::Nudge(..)
            | Command::Trim(_)
            | Command::TouchOff(_)
            | Command::Level
            | Command::Frame(..)
            | Command::Advance(_) => head,
            _ => false,
        };
        match unknown {
            true => Err(Refusal::Unmeasured),
            false => Ok(()),
        }
    }

    /// Refuses what takes the boards that it has of its own, until they have answered.
    fn has_boards(&self, command: Command) -> Result<(), Refusal> {
        let takes = matches!(
            command,
            Command::Start(_)
                | Command::Extrude(..)
                | Command::Home(_)
                | Command::Here
                | Command::Jog(..)
                | Command::Nudge(..)
                | Command::Trim(_)
                | Command::TouchOff(_)
                | Command::Level
                | Command::Frame(..)
                | Command::Advance(_)
                | Command::Heat(..)
                | Command::Fan(_)
                | Command::Tune(..)
                | Command::Turn(..)
                | Command::Find(..)
        );
        match self.boards {
            Boards::Missing(..) if takes => Err(Refusal::NoBoard),
            _ => Ok(()),
        }
    }

    /// Says how the boards are that it has of its own. Until they are ready nothing moves or heats.
    pub fn set_boards(&mut self, boards: Boards) {
        self.boards = boards;
    }

    /// One of the boards that it has of its own has given up, or does not answer: everything
    /// stops.
    pub fn board_fails(&mut self, board: u8, fault: BoardFault) {
        if !matches!(self.state, State::Stopped(_)) {
            self.stop(Fault::Board(board, fault));
        }
    }

    fn turn(&mut self, axis: usize, turns: f32, speed: f32) -> Result<(), Refusal> {
        if turns == 0.0 {
            if self.turning.is_none() || !self.is_free() {
                return Err(Refusal::Nothing);
            }
            self.stop_turning();
            if let Some(turning) = &mut self.turning {
                turning.found = Found::No;
            }
            return Ok(());
        }
        if self.state != State::Idle || self.job || !self.engine.is_done() {
            return Err(Refusal::Busy);
        }
        if !turns.is_finite() || fabsf(turns) > TURNS.0 {
            return Err(Refusal::CannotDo);
        }
        let near = fabsf(turns) <= NEARBY;
        let (way, found) = match self.turning.filter(|t| t.axis == axis) {
            Some(t) if matches!(t.found, Found::Yes | Found::Left) => {
                if turns * t.way > 0.0 {
                    // Not on against its switch. Next to it, it is no longer known where.
                    if !near || self.pressed[axis] {
                        return Err(Refusal::CannotDo);
                    }
                    (0.0, Found::No)
                } else if near {
                    (t.way, t.found)
                } else {
                    // Only once: then it has to find its switch again.
                    if t.found == Found::Left {
                        return Err(Refusal::CannotDo);
                    }
                    (t.way, Found::Left)
                }
            }
            _ => (0.0, Found::No),
        };
        if !near && found == Found::No && self.has_switch(axis) {
            return Err(Refusal::CannotDo);
        }
        self.rotate(axis, turns, speed, way, found)
    }

    /// Whether a switch stops this axis at one of its ends.
    fn has_switch(&self, axis: usize) -> bool {
        match axis {
            0 | 1 => true,
            2 => {
                self.profile.belt.is_none() && !self.profile.probe.is_some_and(|probe| probe.homes)
            }
            _ => false,
        }
    }

    fn find(&mut self, axis: usize, turns: f32, speed: f32) -> Result<(), Refusal> {
        if self.state != State::Idle || self.job || !self.engine.is_done() {
            return Err(Refusal::Busy);
        }
        if !self.has_switch(axis) || !turns.is_finite() || turns == 0.0 || fabsf(turns) > FIND[axis]
        {
            return Err(Refusal::CannotDo);
        }
        let way = turns.signum();
        self.rotate(axis, turns, speed, way, Found::Looking)?;
        // It may stand there already.
        if self.pressed[axis] {
            self.is_there();
        }
        Ok(())
    }

    /// The switch that it looks for is pressed.
    fn is_there(&mut self) {
        if let Some(turning) = &mut self.turning {
            turning.found = Found::Yes;
        }
        self.stop_turning();
    }

    fn rotate(
        &mut self,
        axis: usize,
        turns: f32,
        speed: f32,
        way: f32,
        found: Found,
    ) -> Result<(), Refusal> {
        let turn = self.profile.unmeasured.get(axis).copied().flatten();
        let turn = turn.ok_or(Refusal::CannotDo)?;
        if !speed.is_finite() || speed <= 0.0 {
            return Err(Refusal::CannotDo);
        }
        if axis < 3 && self.is_curved() {
            self.part();
        }
        let by = turns * turn;
        let mut to = self.engine.end();
        if axis < 3 {
            to[axis] += by;
        }
        self.turning = Some(Turning {
            axis,
            turn,
            from: self.engine.position()[axis],
            pressed: self.pressed,
            way,
            found,
        });
        self.engine
            .push_anywhere(Move {
                to,
                extrude: if axis == 3 { by } else { 0.0 },
                speed: speed.min(TURNS.1) * turn,
                beam: Beam::Off,
                mark: 0,
            })
            .map_err(|_| Refusal::CannotDo)?;
        self.engine.go();
        self.since = self.now;
        Ok(())
    }

    /// Comes to rest, at a motor's own pace.
    fn stop_turning(&mut self) {
        if let Some(turning) = self.turning
            && !self.engine.is_done()
        {
            self.engine
                .brake(self.profile.engine.limits.axis_accel[turning.axis]);
        }
    }

    /// Whether a person may move the machine by hand.
    fn is_free(&self) -> bool {
        self.state == State::Idle
            || (matches!(self.state, State::Waiting(_))
                && self.aside.is_none()
                && self.returning.is_none())
    }

    fn is_warm(&self) -> bool {
        let coldest = self.profile.coldest.min(self.modes.coldest);
        self.heaters[self.nozzle()].is_some_and(|h| h.now() >= coldest)
    }

    fn is_hot(&self) -> bool {
        self.heaters.iter().flatten().all(Heater::is_ready)
    }

    fn heat(&mut self, which: usize, to: f32) -> Result<(), Trouble> {
        match self.heaters.get_mut(which) {
            Some(Some(heater)) => match heater.set(to) {
                true => Ok(()),
                false => Err(Trouble::TooHot),
            },
            // Turning off what is not there is fine.
            _ if to == 0.0 => Ok(()),
            _ => Err(Trouble::CannotDo),
        }
    }

    /// What a sensor says, °C, whether or not there is a heater to it.
    pub fn temp(&self, which: usize) -> f32 {
        let heater = self.heaters.get(which).and_then(Option::as_ref);
        heater.map_or(self.temps[which], Heater::now)
    }

    /// See [`Around`].
    fn around(&self, looked: bool) -> Around {
        Around {
            targets: self.heaters.map(|h| h.map_or(0.0, |h| h.target())),
            temps: core::array::from_fn(|i| self.temp(i)),
            holds: self.holds(),
            stopped: matches!(self.state, State::Stopped(_)),
            looked,
        }
    }

    /// For macros: see [`Stands::airs`](crate::Stands).
    fn airs_known(&self) -> [(u8, Weather); 4] {
        let which = |at: u8| {
            let mut all = self.profile.extras.all.iter();
            all.position(|extra| {
                let of = extra.as_ref().map(|extra| extra.what);
                matches!(of, Some(What::Sensor(of, _) | What::Heater(of, _)) if of == at)
                    || matches!(of, Some(What::Fan(.., crate::Rule::Cools(by))) if by.sensor == at)
            })
        };
        self.airs.map(|(at, air)| match which(at) {
            Some(which) if air.is_known() => (which as u8, air),
            _ => (0, Weather::default()),
        })
    }

    /// What one of the machine's boards is to find out now. What came of it goes to [`Self::gets`].
    pub fn question(&self) -> Option<Want> {
        match self.hold {
            Some(Hold::Asks(want, _)) => self.got.is_none().then_some(want),
            _ => {
                let (want, from) = self.meanwhile?;
                (self.now.wrapping_sub(from) < u32::MAX / 2).then_some(want)
            }
        }
    }

    /// See [`Self::question`].
    pub fn gets(&mut self, got: Got) {
        match self.hold {
            Some(Hold::Asks(..)) => self.got = Some(got),
            _ => self.meanwhile = None,
        }
    }

    /// What a load cell has said of late: which of [`scales`](crate::scales) it is.
    pub fn hear_scale(&mut self, which: u8, weight: Weight) {
        if let Some(known) = self.weights.get_mut(usize::from(which)) {
            *known = weight;
        }
    }

    /// What one of the sensors knows of the air besides how warm it is.
    pub fn hear_air(&mut self, sensor: usize, air: Weather) {
        let is_its = |(at, was): &(u8, Weather)| usize::from(*at) == sensor || !was.is_known();
        if let Some(i) = self.airs.iter().position(is_its) {
            self.airs[i] = (sensor as u8, air);
        }
    }

    /// What the lights in a chain are told next, if anything. To be asked until there is
    /// nothing more, after every [`Self::tick`].
    /// `here`: those of the chain on this chip's own pin, or of all others.
    pub fn colour(&mut self, here: bool) -> Option<Colour> {
        self.extras.colour(&self.profile.extras, here)
    }

    /// What a driver of a motor is told next, if anything. To be asked as [`Self::colour`] is.
    pub fn drive(&mut self) -> Option<Drive> {
        if !self.hears_drives() {
            return None;
        }
        let first = self.drives[0].take();
        self.drives.rotate_left(1);
        first
    }

    fn say_drive(&mut self, drive: Drive) {
        self.driven_anew |= 1 << drive.motor;
        if let Some(free) = self.drives.iter_mut().find(|drive| drive.is_none()) {
            *free = Some(drive);
        }
    }

    // ---- Stopping ----

    /// Turns everything off, now.
    fn stop(&mut self, fault: Fault) {
        self.engine.halt();
        self.join();
        self.all_off();
        self.fan = self.profile.fan.stopped.unwrap_or(0.0);
        self.homed = self.profile.known();
        self.engine.set_dark(true);
        self.homing = None;
        self.leveling = None;
        self.shaking = None;
        self.end_evening();
        self.returning = None;
        self.seek = None;
        self.rise.end();
        self.listen.begin();
        (self.arms, self.halted) = (None, false);
        self.turning = None;
        self.touch_off = None;
        // In, whatever it was at.
        self.pin_goes_in();
        self.aside = None;
        if self.job {
            self.job = false;
            self.zero_again();
            self.ended = Some(Ended::Cancelled);
        }
        self.forget();
        self.state = State::Stopped(fault);
    }

    fn all_off(&mut self) {
        for heater in self.heaters.iter_mut().flatten() {
            heater.set(0.0);
        }
        self.reheat = [0.0; HEATERS];
        self.bed_rests = 0.0;
        self.fan = 0.0;
        self.changes_waiting = 0;
        self.spindle = 0.0;
        self.spindle_before = 0.0;
        self.coolant = false;
    }

    fn forget(&mut self) {
        self.due = None;
        self.hold = None;
        self.cools = None;
        self.arc = None;
        self.fed_from = self.fed_to;
        self.line_len = 0;
        self.script.forget();
        self.ends = None;
        self.pending = None;
        self.empty.then = None;
        (self.calls, self.calling, self.kept) = (false, false, None);
        self.meanwhile = None;
        if let Some(force) = self.force.take()
            && force.moves
        {
            // It has stopped somewhere on its way.
            self.homed = self.profile.known();
        }
        self.forgets_until();
    }

    fn cancel(&mut self) {
        // Where a delta's head is, nobody knows until all of it has homed.
        self.homing = None;
        self.leveling = None;
        self.within = None;
        self.shaking = None;
        self.end_evening();
        self.pin_goes_in();
        self.seek = None;
        self.rise.end();
        self.listen.begin();
        (self.arms, self.halted) = (None, false);
        self.forget();
        self.spindle = 0.0;
        self.coolant = false;
        self.engine.set_dark(true);
        self.engine.hold();
        self.parked = false;
        self.state = State::Cancelling;
    }

    fn pause(&mut self, reason: Reason) {
        if self.around.is_some() && self.state == State::Running {
            return self.pause_soon(reason);
        }
        self.pause_here(reason);
    }

    fn pause_here(&mut self, reason: Reason) {
        self.due = None;
        self.across = false;
        self.engine.hold();
        self.reason = reason;
        self.parked = false;
        self.state = State::Pausing;
    }

    /// Comes to a pause once the head goes from one place to another, or has to wait for
    /// anything: not in the middle of a line, if there is time.
    fn pause_soon(&mut self, reason: Reason) {
        let before = self.due.map(|due| due.reason);
        if before.is_none() || (before == Some(Reason::Low) && reason != Reason::Low) {
            self.due = Some(Due {
                reason,
                since: self.now,
                fed: self.engine.place()[E],
            });
        }
    }

    /// Follows what a job does with the filament, and pauses it if that is due and this
    /// is the place.
    fn follow(&mut self) {
        let mark = self.engine.mark();
        if mark != self.marks[1] {
            self.marks = [self.marks[1], mark];
        }
        self.crashes.note(self.moments, self.marks[0]);
        let at = self.engine.place();
        let before = core::mem::replace(&mut self.was, at);
        self.furthest = self.furthest.max(at[E]);
        let back = millimetres(self.furthest - at[E]);
        if back <= PULLS {
            self.pull = self.pull.max(back);
        }
        let is_stuck = matches!(self.profile.sensor, FilamentSensor::Wheel(every)
            if self.watches(0) && self.profile.pauses
                && millimetres(at[E] - self.wheel.2) > every);
        if is_stuck || self.feels_stuck(at[E]) {
            // Nothing comes out any more, so there is nothing to wait for.
            return self.pause(Reason::Stuck);
        }
        let may = self.hold != Some(Hold::Probe) && self.around.is_none();
        let Some(due) = self.due.filter(|_| may) else {
            return;
        };
        // Not where a line ends, too slowly for its filament to show.
        let goes = (0..3).any(|i| at[i].abs_diff(before[i]) >= GOES);
        let waited = self.now.wrapping_sub(due.since);
        let enough = match due.reason {
            Reason::RanOut => millimetres(at[E] - due.fed) >= TAIL,
            Reason::Low => waited >= 60_000,
            _ => waited >= 2_000,
        };
        // Twice in a row: a line may end and the filament be pulled back between two looks.
        let across = goes && at[E] <= before[E];
        let twice = core::mem::replace(&mut self.across, across) && across;
        if twice || enough || self.engine.is_still() {
            self.pause(due.reason);
        }
    }

    /// How far the job pulls filament back, or printers do if it has not yet.
    fn pulls(&self) -> f32 {
        match self.pull {
            ..0.3 => self.profile.retract,
            pull => pull,
        }
    }

    /// Pulls the filament back as far as the job does, or as printers do if it has not
    /// yet.
    fn pull_back(&mut self) {
        if !self.is_warm() {
            return;
        }
        let pull = self.pulls();
        let by = pull - self.back[0];
        if by > 0.0 {
            self.back[0] = pull;
            self.step_aside(self.engine.held_at(), -by, PULL_SPEED);
        }
    }

    // ---- Jobs ----

    fn begin(&mut self, len: u32) {
        (self.sheet, self.may_go_down, self.aligns) = (false, false, false);
        (self.holds, self.around, self.quits) = (false, None, false);
        self.phasing.job = None;
        self.climate.begins();
        self.forget();
        // What a job says to them counts for that job.
        self.drives = [None; DRIVES];
        let before = core::mem::take(&mut self.driven_anew);
        for motor in (0..AXES + MORE_MOTORS).filter(|motor| before >> motor & 1 != 0) {
            let says = Drives::AsSetUp;
            self.say_drive(Drive {
                motor: motor as u8,
                says,
            });
        }
        self.driven_anew = 0;
        // With an MMU there is nothing in the print head until that has given it something.
        self.unwatched = if self.profile.more.mmu { u8::MAX } else { 0 };
        self.odd = self.odd.map(|(times, _)| (times, 0));
        let heaters = self.heaters.iter_mut().flatten();
        heaters.for_each(Heater::forget_glitches);
        self.was = self.engine.place();
        self.furthest = self.was[E];
        self.wheel.2 = self.was[E];
        self.feels_from(self.was[E]);
        (self.pull, self.laid) = (0.0, None);
        self.job = true;
        self.feeds = [self.feeds[1], None];
        self.opened = self.feeds[0].map_or(0, |feeds| feeds.first);
        self.soon = None;
        self.len = len;
        self.marks = [0; 2];
        self.bed_rests = 0.0;
        self.put = None;
        self.zero_before = self.zero;
        self.fed_from = 0;
        self.fed_to = 0;
        self.line_no = 0;
        self.began = self.now;
        self.crashes = crash::Crashes::NONE;
        self.jobs = self.jobs.wrapping_add(1);
        self.ended = None;
        self.trouble = None;
        self.modes = Modes {
            shaping: self.profile.shaping,
            retraction: self.profile.retraction,
            idle: self.profile.idle,
            ..FRESH
        };
        self.saved = [None; SAVED];
        self.bend = Bend::NONE;
        self.bend.set_tilt(self.tilt);
        self.bend.set_lifts(self.swells.lifts);
        if core::mem::take(&mut self.shifted) {
            self.shift_mesh([Some(0.0); 3]);
        }
        (self.looping, self.looped) = (0, false);
        // What the job before this one asked for was for that one.
        let engine = &self.profile.engine;
        self.engine.set_pace(engine.pace());
        self.modes.smooth = engine.machine.pressure_smooth;
        let advance = engine.machine.pressure_advance;
        self.press(advance, self.modes.smooth);
        self.shape();
        self.shaped[1] = [None; CARRIAGES];
        self.first_again();
        // One of a part of the bed was for what was on it.
        self.measures = false;
        if core::mem::take(&mut self.partial) {
            self.engine.set_mesh(None);
            self.mesh = None;
        }
        self.follow_again(false);
        self.speed = 1.0;
        self.layer = 0;
        self.laying = 0;
        (self.opens, self.height) = (false, f32::MIN);
        self.minutes_left = None;
        self.waits = (0, false);
        self.pull_begins();
        self.used_before = self.engine.position()[E];
        self.engine.set_mark(0);
        self.power_share = 1.0;
        self.engine.set_power(1.0);
        self.kept_in = None;
        self.engine.use_laser(self.tool == Kind::Laser);
        self.engine.set_dark(self.tool != Kind::Laser);
        self.state = State::Running;
        self.open();
        let drips = self.heaters[NOZZLE].is_some_and(|h| h.now() > DRIPS);
        if self.tool != Kind::Printer && drips {
            self.cool_aside();
        }
    }

    /// The job begins with the filament that somebody has said it does.
    fn open(&mut self) {
        if let Some(feeds) = self.feeds[0].filter(|feeds| !feeds.by_hand) {
            self.feed = feeds.from[usize::from(feeds.first)];
            if feeds.opens {
                self.open_with(self.feed);
            }
        }
    }

    /// Goes to where the nozzle can drip, and waits there until it no longer does: it goes
    /// over what another tool makes. Nothing lights until then.
    fn cool_aside(&mut self) {
        self.engine.set_dark(true);
        // It pulls its filament back first, and that takes the extruder.
        self.engine.use_laser(false);
        self.hold = Some(Hold::Moves(Then::Cool));
        if self.homed != [true; 3] {
            self.cools = Some(None);
            return;
        }
        let from = self.engine.end();
        self.cools = Some(Some(from));
        let retract = match self.is_warm() {
            true => self.profile.retract,
            false => 0.0,
        };
        let up = self.lifted(from, self.profile.lift);
        self.aside_by(up, -retract, 10.0);
        // What it is about to work on is here. A beam is above it as it is, and a cutter may
        // touch it.
        let top = match self.tool {
            Kind::Laser => up[2] - 1.0,
            _ => from[2],
        };
        self.laid = Some([[from[0], from[1], top]; 2]);
        if let Some(side) = self.beside(up) {
            self.aside_by(side, 0.0, 150.0);
        }
        self.laid = None;
    }

    /// A move that is not the job's own, within it.
    fn aside_by(&mut self, to: [f32; 3], extrude: f32, speed: f32) {
        // A refusal means that it is there already or cannot go.
        let _ = self.engine.push(Move {
            to,
            extrude,
            speed,
            beam: Beam::Off,
            mark: self.engine.mark(),
        });
    }

    /// Where in the job the next bytes to [`Self::feed`] are, and how many fit;
    /// `None` when it needs no more.
    pub fn wants(&self) -> Option<(u32, usize)> {
        let room = FED - (self.fed_to - self.fed_from) as usize;
        let left = (self.len - self.fed_to) as usize;
        (self.job && self.state != State::Cancelling && left > 0 && room > 0)
            .then(|| (self.fed_to, room.min(left)))
    }

    /// Gives it more of the job, from where [`Self::wants`] said. Takes what
    /// fits and says how much that was.
    pub fn feed(&mut self, at: u32, bytes: &[u8]) -> usize {
        let Some((from, room)) = self.wants() else {
            return 0;
        };
        if at != from {
            return 0;
        }
        let count = room.min(bytes.len());
        for &byte in &bytes[..count] {
            self.fed[self.fed_to as usize % FED] = byte;
            self.fed_to += 1;
        }
        count
    }

    /// Does the next small piece of whatever there is to do. Returns whether
    /// there is more to do at once.
    pub fn work(&mut self) -> bool {
        let faults = self.engine.faults();
        if (faults.starved > 0 || faults.overrun > 0) && !matches!(self.state, State::Stopped(_)) {
            self.stop(Fault::Motion);
            return false;
        }
        if self.waits_for_phase() {
            return false;
        }
        match self.state {
            State::Stopped(_) => false,
            State::Idle | State::Waiting(_) => {
                if self.hold == Some(Hold::Probe) {
                    self.probed();
                }
                false
            }
            State::Homing if self.within.is_some() => self.run(),
            State::Homing if self.leveling.is_some() => self.level_on(),
            State::Homing if self.adjust.is_some() => self.adjust_on(),
            State::Homing if self.shaking.is_some() => self.shake_on(),
            State::Homing if self.is_evening() => self.even_on(),
            State::Homing => self.home_on(),
            State::Running | State::Errand => self.run(),
            State::Pausing => self.pause_on(),
            State::Resuming => self.resume_on(),
            State::Returning => self.return_on(),
            State::Cancelling => self.cancel_on(),
        }
    }

    fn pause_on(&mut self) -> bool {
        if !self.engine.is_still() {
            return false;
        }
        if self.parked {
            if self.reason == Reason::Power && !self.stands_still() {
                return false;
            }
            self.state = State::Waiting(self.reason);
            self.since = self.now;
            if core::mem::take(&mut self.crashes.goes_on) {
                let _ = self.command(Command::Resume);
            }
            return false;
        }
        self.parked = true;
        let at = self.engine.held_at();
        self.aside = Some(at);
        let printer = self.tool == Kind::Printer;
        if printer {
            // As far back as the job has it already.
            let back = millimetres(self.furthest - self.engine.place()[E]);
            self.back = [if back <= PULLS { back } else { 0.0 }; 2];
            if self.reason == Reason::Power {
                self.get_off(at);
                return false;
            }
            if self.has_parked(at) {
                return false;
            }
            self.pull_back();
        }
        if self.tool == Kind::Laser {
            // With the beam off it is in nobody's way, and a cut goes on best from right there.
            return false;
        }
        let way = self.out_of_the_way(at);
        for to in way {
            self.step_aside(to, 0.0, if printer { 25.0 } else { 10.0 });
        }
        if let Some(side) = self.beside(way[1]).filter(|_| printer) {
            self.step_aside(side, 0.0, 150.0);
        }
        if self.spindle != 0.0 {
            self.spindle_before = self.spindle;
            self.spindle = 0.0;
        }
        false
    }

    /// There may be a tenth of a second left. All that is worth doing in that is to get the nozzle off the print, and
    /// the filament out of it, in one move: as far as Prusa's firmware does.
    fn get_off(&mut self, at: [f32; 3]) {
        const OFF: f32 = 0.64;
        let pull = match self.is_warm() {
            true => self.pulls() - self.back[0],
            false => 0.0,
        };
        self.back[0] += pull.max(0.0);
        let up = self.profile.up();
        let steps_per_mm = self.profile.engine.machine.steppers[up].steps_per_mm;
        // To where its motor has done with a round, if that is known.
        let off = match self.cut.rounds {
            None => OFF,
            Some((from, round)) => {
                let least = (OFF * steps_per_mm) as i64;
                let past = (self.engine.steps()[up] + least + from).rem_euclid(round);
                let left = (round - past) % round;
                (least + left) as f32 / steps_per_mm - self.engine.owes()[up] / steps_per_mm
            }
        };
        self.step_aside(self.lifted(at, off), -pull.max(0.0), 25.0);
        self.cut.since = self.moments;
        (self.cut.asked, self.cut.was) = (None, None);
    }

    /// Whether it is known how high the nozzle is, and will be when the motor that lifts it is switched on again: it
    /// goes to the beginning of the round that it is in, or of the next, whichever is nearer.
    fn stands_still(&mut self) -> bool {
        // The motor has to have got there, and its board to have been asked.
        let arrives = 12 + u32::from(self.far) + (self.delay * 1000.0) as u32;
        let waited = self.moments.wrapping_sub(self.cut.since) / MOMENTS;
        let Some(says) = self.cut.asked else {
            if waited >= arrives {
                self.rounds += 1;
                (self.cut.asked, self.cut.since) = (Some(None), self.moments);
            }
            return false;
        };
        let Some(rounds) = says else {
            return waited > 300;
        };
        let up = self.profile.up();
        let mut more = self.profile.motors.iter().flatten();
        let is_alone = !more.any(|motor| usize::from(motor.line) == up);
        let Some((at, round)) = rounds[up].filter(|_| is_alone) else {
            return true;
        };
        // How far behind it is depends on its board, and so on. It is there once it says what it should, or, if nobody
        // knows what that is, the same twice.
        let should = self
            .cut
            .rounds
            .map(|(from, round)| (self.engine.steps()[up] + from).rem_euclid(round) as u16);

        if should != Some(at) && self.cut.was.replace(at) != Some(at) {
            (self.cut.asked, self.cut.since) = (None, self.moments);
            return false;
        }
        let steps_per_mm = self.profile.engine.machine.steppers[up].steps_per_mm;
        let (at, round) = (f32::from(at), f32::from(round));
        let past = if at > round / 2.0 { at - round } else { at };
        if fabsf(past) > 0.375 * round {
            // It might go either way.
            let [x, y, z] = self.engine.held_at();
            self.step_aside([x, y, z + round / 4.0 / steps_per_mm], 0.0, 25.0);
            (self.cut.asked, self.cut.since) = (None, self.moments);
            return false;
        }
        let is = self.engine.motors()[up] - self.engine.owes()[up] / steps_per_mm;
        self.cut.stands = Some(is - past / steps_per_mm);
        true
    }

    /// What says that the power goes has said so, or that it is there after all.
    fn see_to_power(&mut self, rounds: Option<Rounds>) {
        if !self.profile.more.cut || matches!(self.boards, Boards::Missing(..)) {
            return;
        }
        if let (Some(says @ None), Some(_)) = (&mut self.cut.asked, rounds) {
            *says = rounds;
        }
        self.see_to_rounds(rounds);
        if self.buttons >> CUT & 1 != 0 {
            self.cut.last = Some(self.now);
            if matches!(self.state, State::Running | State::Resuming)
                && self.job
                && self.tool == Kind::Printer
            {
                self.cut.stands = None;
                self.pause(Reason::Power);
            }
            return;
        }
        // It may come and go for a moment.
        const STAYS: u32 = 3000;
        if self
            .cut
            .last
            .is_some_and(|last| self.now.wrapping_sub(last) > STAYS)
        {
            self.cut.last = None;
            if self.state == State::Waiting(Reason::Power) {
                self.cut.stands = None;
                let _ = self.command(Command::Resume);
            }
        }
    }

    /// Finds out in good time where the rounds of the motor begin that lifts the head: whenever that rests for a moment,
    /// and until somebody else moves it or it is switched off.
    fn see_to_rounds(&mut self, rounds: Option<Rounds>) {
        let up = self.profile.up();
        let at = self.engine.steps()[up];
        let lost = self.halted
            || self.seek.is_some()
            || self.homing.is_some()
            || self.leveling.is_some()
            || self.homed != [true; 3]
            || self.limp & self.line_mask(up) != 0;
        if lost {
            self.cut.rounds = None;
        }
        if lost || core::mem::replace(&mut self.cut.moved.0, at) != at {
            (self.cut.moved.1, self.cut.measures) = (self.moments, false);
            return;
        }
        if self.cut.rounds.is_some() || self.state == State::Pausing {
            return;
        }
        if !self.cut.measures {
            if self.moments.wrapping_sub(self.cut.moved.1) > 150 * MOMENTS {
                self.cut.measures = true;
                self.rounds += 1;
            }
        } else if let Some(rounds) = rounds {
            self.cut.measures = false;
            self.cut.moved.1 = self.moments;
            self.cut.rounds = rounds[up].map(|(is, round)| {
                let round = i64::from(round);
                ((i64::from(is) - at).rem_euclid(round), round)
            });
        }
    }

    /// Whether the power goes just now: everything that takes some is to be off at once, and not with the next
    /// [`Self::tick`].
    pub fn is_cut(&self) -> bool {
        self.cut.last.is_some()
    }

    /// Changes whenever somebody is to find out what `Inputs::rounds` says.
    pub fn rounds(&self) -> u32 {
        self.rounds
    }

    /// Whether a macro of the machine's own for a pause has taken the head somewhere. Then
    /// that is where it waits, with the filament as that left it.
    fn has_parked(&self, at: [f32; 3]) -> bool {
        if self.ends != Some(Ends::Resumes) {
            return false;
        }
        let paused = Words::read(PAUSED).as_ref().map_or(0, mark);
        let mut saved = self.saved.iter().flatten();
        saved
            .find(|saved| saved.mark == paused)
            .is_some_and(|saved| (0..3).any(|i| fabsf(saved.at[i] as f32 - at[i]) > 0.5))
    }

    /// The way off what is being made: up, or for a belt a little further on, and then
    /// up the gantry.
    fn out_of_the_way(&self, at: [f32; 3]) -> [[f32; 3]; 2] {
        let limits = &self.profile.engine.limits;
        if self.stays_put() {
            return [at; 2];
        }
        if self.profile.belt.is_some() {
            let on = [at[0], at[1], at[2] + 1.0];
            let up = (at[1] + self.profile.lift).min(limits.max[1]);
            return [on, [at[0], up, on[2]]];
        }
        let lift = match self.tool {
            Kind::Printer => self.profile.lift,
            Kind::Mill | Kind::Needle => limits.max[2] - limits.min[2],
            Kind::Laser => 0.0,
        };
        [self.lifted(at, lift); 2]
    }

    /// So much higher, in millimetres, or as much of that as there is room for.
    fn lifted(&self, at: [f32; 3], lift: f32) -> [f32; 3] {
        let limits = &self.profile.engine.limits;
        // As high as it gets there: a delta's edge is not as high as its middle.
        [1.0, 0.5, 0.2, 0.0]
            .map(|share| [at[0], at[1], (at[2] + share * lift).min(limits.max[2])])
            .into_iter()
            .find(|to| self.engine.reaches(*to))
            .unwrap_or(at)
    }

    /// Whether nothing is in the way of what it makes: it has no nozzle that drips, or that goes nowhere.
    fn stays_put(&self) -> bool {
        self.tool == Kind::Printer && (self.profile.more.headless || self.profile.more.still)
    }

    /// A place next to what is being made, from up here, where the nozzle can drip and
    /// be cleaned: the corner furthest from it, or one at the front if that is much the
    /// same. `None` if there may be something in the way there.
    fn beside(&self, up: [f32; 3]) -> Option<[f32; 3]> {
        let limits = &self.profile.engine.limits;
        if self.stays_put() {
            return None;
        }
        let laid = self.laid.unwrap_or([up; 2]);
        let ends = |i: usize| match self.profile.more.free {
            Some(free) => [free[0][i], free[1][i]],
            None => [limits.min[i] + FROM_END, limits.max[i] - FROM_END],
        };
        let far = |at: f32, i: usize| (laid[0][i] - at).max(at - laid[1][i]).max(0.0);
        let mut best: Option<([f32; 3], f32)> = None;
        let mut take = |to: [f32; 3], far: f32| {
            if best.is_none_or(|(_, most)| far > most + 1.0) && self.engine.reaches(to) {
                best = Some((to, far));
            }
        };
        if self.profile.belt.is_some() {
            for x in ends(0) {
                take([x, up[1], up[2]], far(x, 0));
            }
            return best.map(|(to, _)| to);
        }
        // Something that was made before may be higher.
        if up[2] < laid[1][2] + 1.0 {
            return None;
        }
        let [left, right] = ends(0);
        let [front, back] = ends(1);
        let corners = match limits.round.filter(|round| round.is_round()) {
            // As far along the edge from each other as a third of it.
            Some(round) => {
                let (x, y) = (0.82 * round.reach, 0.47 * round.reach);
                // A bed that turns would have to be the other way round at once in the middle.
                let middle = if self.turns_bed() { 0.1 } else { 0.0 };
                [
                    [0.0, -0.95 * round.reach],
                    [-x, y],
                    [x, y],
                    [middle * round.reach, 0.0],
                ]
            }
            None => [[left, front], [right, front], [left, back], [right, back]],
        };
        for (k, [x, y]) in corners.into_iter().enumerate() {
            let (dx, dy) = (far(x, 0), far(y, 1));
            let away = sqrtf(dx * dx + dy * dy);
            // Easier to get at.
            let share = if k < 2 { 1.0 } else { 0.5 };
            take([x, y, up[2]], share * away);
        }
        best.map(|(to, _)| to)
    }

    fn step_aside(&mut self, to: [f32; 3], extrude: f32, speed: f32) {
        // A refusal means that it is there already or cannot go.
        let _ = self.engine.push_aside(Move {
            to,
            extrude,
            speed,
            beam: Beam::Off,
            mark: self.engine.mark(),
        });
    }

    fn resume_on(&mut self) -> bool {
        if !self.is_hot() || self.now.wrapping_sub(self.since) < SPIN_UP {
            return false;
        }
        if self.parked {
            self.parked = false;
            if let Some(at) = self.aside {
                let speed = match self.tool {
                    Kind::Printer => 10.0,
                    // The tool goes back into what it has cut already.
                    Kind::Mill | Kind::Needle => 5.0,
                    // It has not moved.
                    Kind::Laser => return true,
                };
                let now = self.engine.held_at();
                if self.profile.belt.is_some() {
                    self.step_aside([at[0], now[1], now[2]], 0.0, 150.0);
                }
                self.step_aside([at[0], at[1], now[2]], 0.0, 150.0);
                self.step_aside(at, 0.0, speed);
                let [back, as_it_was] = self.back;
                if self.tool == Kind::Printer && back != as_it_was && self.is_warm() {
                    self.step_aside(at, back - as_it_was, PULL_SPEED);
                }
                self.back[0] = as_it_was;
            }
            return false;
        }
        if !self.engine.is_still() {
            return false;
        }
        if self.aside.take().is_some() {
            self.engine.release();
        }
        // Filament that went in or out meanwhile does not count.
        self.was = self.engine.place();
        self.furthest = self.was[E] + units(self.back[1]);
        self.wheel.2 = self.furthest;
        self.feels_from(self.furthest);
        self.state = State::Running;
        true
    }

    fn cancel_on(&mut self) -> bool {
        if !self.engine.is_still() {
            return false;
        }
        if !self.parked {
            self.parked = true;
            self.aside = None;
            self.engine.clear();
            self.give_back();
            self.join();
            let returning = self.returning.take();
            if returning.is_some_and(|r| r.step == Back::Height) {
                // Nobody knows how high it is, but up is the way off.
                let up = self.engine.end()[2] + 0.5 * self.profile.lift;
                self.move_up(up.min(self.profile.engine.limits.max[2]), 10.0);
            } else if self.homed == [true; 3] && self.tool != Kind::Laser {
                let at = self.engine.end();
                let way = self.out_of_the_way(at);
                let retract = match self.is_warm() && self.tool == Kind::Printer {
                    true => self.profile.retract,
                    false => 0.0,
                };
                for (to, extrude) in way.into_iter().zip([-retract, 0.0]) {
                    let _ = self.engine.push(Move {
                        to,
                        extrude,
                        speed: 10.0,
                        beam: Beam::Off,
                        mark: self.engine.mark(),
                    });
                }
                self.empty.went(-retract);
                self.engine.go();
            }
            return false;
        }
        if !self.engine.is_done() {
            return false;
        }
        if self.trouble.is_none() && self.empties_first(Some(Ended::Cancelled)) {
            return true;
        }
        self.finish(match self.trouble {
            Some(trouble) => Ended::Failed(trouble, self.line_no),
            None => Ended::Cancelled,
        });
        false
    }

    fn finish(&mut self, ended: Ended) {
        self.bend = Bend::NONE;
        self.all_off();
        self.forget();
        self.returning = None;
        self.job = false;
        self.zero_again();
        // How uneven the stock was says nothing about the next.
        if self.tool == Kind::Mill && core::mem::take(&mut self.partial) {
            self.engine.set_mesh(None);
            self.mesh = None;
        }
        self.ended = Some(ended);
        self.state = State::Idle;
        self.since = self.now;
    }

    /// What a print has said of where its zero is was for that print. A mill's is where its
    /// stock is, and stays.
    fn zero_again(&mut self) {
        if self.tool == Kind::Printer {
            self.zero = self.zero_before;
        }
    }

    /// Whether it obeys lines while a job waits. That job's moves are held, and these are
    /// made beside them.
    fn is_beside(&self) -> bool {
        self.state == State::Errand && self.job && self.returning.is_none()
    }

    /// Whether everything that it is to do now is done.
    fn rests(&self) -> bool {
        match self.is_beside() {
            true => self.engine.is_still(),
            false => self.engine.is_done(),
        }
    }

    /// See [`Command::Errand`].
    fn errand(&mut self, tool: Kind) -> Result<(), Refusal> {
        // Somebody may have to say first which nozzle it is.
        let asks = self.state == State::Waiting(Reason::Nozzle);
        if self.returning.is_some() && !asks || !self.profile.tools.has(tool) {
            return Err(Refusal::CannotDo);
        }
        match self.state {
            State::Running => {
                self.calls = true;
                return Ok(());
            }
            State::Idle if !self.job && self.engine.is_done() => {
                self.take(tool)?;
                self.forget();
                self.len = self.fed_to;
                self.fed_from = self.fed_to;
                self.modes = Modes {
                    shaping: self.profile.shaping,
                    retraction: self.profile.retraction,
                    idle: self.profile.idle,
                    smooth: self.modes.smooth,
                    ..FRESH
                };
                self.engine.set_dark(true);
            }
            State::Waiting(reason)
                if self.tool == Kind::Printer
                    && (self.aside.is_some() || asks)
                    && self.engine.is_still()
                    && !self.script.is_on
                    && self.hold.is_none()
                    && self.arc.is_none()
                    && self.pending.is_none()
                    && self.empty.then.is_none() =>
            {
                self.kept = Some(Kept {
                    reason,
                    modes: self.modes,
                    zero: self.zero,
                    pace: self.engine.pace(),
                    ends: self.ends.take(),
                });
                (self.modes.relative, self.modes.relative_e) = (false, false);
                (self.modes.inches, self.modes.motion) = (false, 0);
            }
            _ => return Err(Refusal::Busy),
        }
        self.before = self.stands_now();
        self.state = State::Errand;
        self.call_errand();
        Ok(())
    }

    fn stands_now(&self) -> ([f64; 3], f64, [f32; HEATERS]) {
        let heat = self.heaters.map(|h| h.map_or(0.0, |h| h.target()));
        (self.engine.exact_end(), self.engine.end_of_filament(), heat)
    }

    fn call_errand(&mut self) {
        (self.calls, self.calling, self.called) = (false, true, 0);
        self.script.call();
    }

    /// An errand is over, and all is as it was.
    fn end_errand(&mut self) {
        self.make_changes();
        // One that only looks at something, now and then, does not keep it awake.
        if self.stands_now() != self.before {
            self.since = self.now;
        }
        self.calling = false;
        let failed = core::mem::take(&mut self.failed);
        let takes = core::mem::take(&mut self.takes);
        self.state = match self.kept.take() {
            Some(kept) => {
                (self.modes, self.zero, self.ends) = (kept.modes, kept.zero, kept.ends);
                self.engine.set_pace(kept.pace);
                self.bend.moved();
                match &mut self.returning {
                    Some(returning) if !failed && takes => {
                        returning.step = Back::Ride;
                        State::Returning
                    }
                    _ => State::Waiting(kept.reason),
                }
            }
            None => {
                self.ends = None;
                State::Idle
            }
        };
    }

    /// What is not of a job is no reason to give that up, as with Klipper.
    fn fail_errand(&mut self, trouble: Trouble) {
        self.tell(Told::Failed(trouble));
        self.script.forget();
        (self.pending, self.arc, self.ends) = (None, None, None);
        self.empty.then = None;
        self.calling = false;
        self.failed = true;
        if self.state == State::Errand {
            self.hold = Some(Hold::Moves(Then::Done));
        }
    }

    fn fail(&mut self, trouble: Trouble) {
        // What a probe needs before it can feel something.
        if let Some((.., inside)) = self.within.take() {
            let job = self.leveling.take().map(|now| now.job);
            let job = job.or(self.homing.take().map(|now| now.job));
            (self.homing, self.seek) = (None, None);
            if !inside {
                self.script.forget();
            }
            self.follow_as_before();
            self.go_on(job.unwrap_or(false));
            if job != Some(true) {
                self.tell(Told::Failed(trouble));
                return;
            }
        }
        if self.calling || self.state == State::Errand {
            return self.fail_errand(trouble);
        }
        self.trouble = Some(trouble);
        self.cancel();
    }

    /// Every move that was read is made: so it is known better than by the last two moves how much
    /// of the job is done. What comes next may take a while.
    fn has_made_all(&mut self) {
        let made = self.engine.mark();
        // Those of a macro say that they are its whole line, and there may be more to come of it.
        let is_line = made < self.fed_from && self.pending.is_none() && self.empty.then.is_none();
        if self.state == State::Running && self.job && is_line {
            self.marks = [made; 2];
        }
    }

    fn run(&mut self) -> bool {
        match self.hold {
            Some(Hold::Moves(then)) => {
                self.engine.go();
                if !self.rests() {
                    return false;
                }
                self.hold = None;
                self.has_made_all();
                // What came before the wait holds from here on, also within a macro, all of
                // whose moves are of one line.
                self.make_changes();
                self.then(then);
                return true;
            }
            Some(Hold::Alone(then)) => {
                let is_there = self.has_come(then);
                if is_there {
                    self.hold = None;
                    self.then(then);
                }
                return is_there;
            }
            Some(Hold::Until(from, ms, lets)) => {
                if self.moments.wrapping_sub(from) < ms.saturating_mul(MOMENTS) {
                    return false;
                }
                self.paused = from.wrapping_add(ms.saturating_mul(MOMENTS));
                self.hold = lets.then(|| {
                    self.let_go();
                    self.waits(LETS)
                });
            }
            Some(Hold::Cool) => {
                if self.heaters[NOZZLE].is_some_and(|h| h.now() > DRIPS) {
                    return false;
                }
                self.hold = None;
                self.engine.use_laser(self.tool == Kind::Laser);
                if let Some(Some(from)) = self.cools.take() {
                    let up = [from[0], from[1], self.engine.end()[2]];
                    self.aside_by(up, 0.0, 150.0);
                    self.aside_by(from, 0.0, 10.0);
                }
                self.engine.set_dark(self.tool != Kind::Laser);
            }
            Some(Hold::Heat(which)) => {
                if self.heaters[which].is_some_and(|h| !h.is_ready()) {
                    return false;
                }
                self.hold = None;
            }
            Some(Hold::HeatWithin(which, low, high)) => {
                let is_there = (low..=high).contains(&self.temp(which));
                if !is_there && !core::mem::take(&mut self.skips) {
                    return false;
                }
                self.hold = None;
            }
            Some(Hold::Soak) => {
                let bed = self.heaters[BED].map_or(0.0, |bed| bed.target());
                // Nobody waits for one that gets colder: that goes slowly, and everywhere.
                let least = self.profile.more.soaks[1].max(ROOM);
                if bed - self.soaked > 1.0 && bed > least && !core::mem::take(&mut self.skips) {
                    return false;
                }
                self.hold = None;
            }
            Some(Hold::Probe) => return self.probed(),
            Some(Hold::Tune(which)) => {
                if self.heaters[which].is_some_and(|h| h.is_tuning()) {
                    return false;
                }
                self.hold = None;
            }
            Some(Hold::Pin) => {
                if self.pin.is_some_and(|pin| !pin.is_told()) {
                    return false;
                }
                self.hold = None;
            }
            Some(Hold::Asks(want, since)) => {
                let got = self.got.take();
                if got.is_none() && self.now.wrapping_sub(since) < want.takes() {
                    return false;
                }
                if matches!(want, Want::Mmu(_) | Want::MmuEnds(_)) {
                    self.mmu = match got {
                        Some(Got::Mmu(mmu)) => mmu,
                        _ => Mmu::default(),
                    };
                }
                self.tell(Told::Got(got.unwrap_or_default()));
                self.hold = None;
            }
            None => {}
        }
        if self.force.is_some() {
            self.force_on();
            return true;
        }
        if self.until.is_some() {
            return self.until_on();
        }
        // Beside a job one move is made after the other. The queue is that job's.
        let is_full = match self.is_beside() {
            true => !self.engine.is_still(),
            false => {
                self.engine.is_full() || !self.bend.is_inside() && self.engine.has_enough(ENOUGH)
            }
        };
        if is_full {
            return false;
        }
        // It reads on once some are made, so that none is made too early. A line has a few.
        if self.changes_waiting + 4 > CHANGES {
            self.engine.go();
            return false;
        }
        if let Some(Pending {
            to,
            extrude,
            speed,
            beam,
        }) = self.empty.then.take()
        {
            if let Err(trouble) = self.make(to, extrude, speed, beam) {
                self.fail(trouble);
            }
            return true;
        }
        // A move that has something said before it waits for all that this comes to.
        if self.script.is_on
            && let Some(more) = self.script_on()
        {
            return more;
        }
        if let Some(Pending {
            to,
            extrude,
            speed,
            beam,
        }) = self.pending.take()
        {
            if let Err(trouble) = self.make(to, extrude, speed, beam) {
                self.fail(trouble);
            }
            return true;
        }
        if self.arc.is_some() {
            return self.go_on_round();
        }
        if let Some(more) = self.script_on() {
            return more;
        }
        if self.state == State::Errand {
            self.hold = Some(Hold::Moves(Then::Done));
            return true;
        }
        // There was none before, and somebody has put one on.
        if core::mem::take(&mut self.sheet) && self.look_for_sheet() {
            return true;
        }
        if core::mem::take(&mut self.aligns) {
            self.after(Then::Align);
            return true;
        }
        self.calling = false;
        if self.calls {
            self.call_errand();
            return true;
        }
        // At most so many bytes at a time, so as not to take long over a
        // comment that goes on for ever.
        for _ in 0..256 {
            if self.fed_from == self.fed_to {
                if self.fed_from < self.len {
                    let late = self.engine.is_short(LATE);
                    self.waits.0 += u32::from(late && !self.waits.1);
                    self.waits.1 |= late;
                    return false;
                }
                if self.line_len > 0 {
                    self.read_line();
                } else {
                    self.hold = Some(Hold::Moves(Then::Finish));
                }
                return true;
            }
            let byte = self.fed[self.fed_from as usize % FED];
            self.fed_from += 1;
            self.waits.1 = false;
            if byte == b'\n' {
                self.read_line();
                return true;
            }
            if self.line_len < LINE {
                self.line[self.line_len] = byte;
                self.line_len += 1;
            }
        }
        true
    }

    fn then(&mut self, then: Then) {
        if self.state == State::Errand {
            // Before a job goes on again, its moves are not there to be in the way.
            let beside = self.job && self.returning.is_none();
            match then {
                Then::Finish => return self.end_errand(),
                // There is nothing to pause or to give up, or it waits already.
                Then::Wait(_) => return,
                Then::Cancel if !self.job => return,
                // The job goes on from where it was.
                Then::Home(_)
                | Then::Level
                | Then::Feel(..)
                | Then::Force(_)
                | Then::Until(_)
                | Then::Go(..)
                | Then::Stands(..)
                | Then::Activate(_)
                | Then::Sync(..)
                | Then::Ride(..)
                | Then::Regear
                | Then::RestoreRiders(..)
                | Then::Manual(_)
                | Then::Axis(..)
                | Then::Probe(..)
                | Then::LetGo
                    if beside =>
                {
                    return self.fail(Trouble::CannotDo);
                }
                Then::Press(..)
                | Then::Shape
                | Then::Filament(..)
                | Then::SaveRiders(_)
                | Then::Follow(_)
                | Then::Shift(_)
                    if beside =>
                {
                    return;
                }
                _ => {}
            }
        }
        match then {
            Then::Nothing => {}
            Then::Tape(which, on) => {
                self.tapes = self.tapes & !(1 << which) | u16::from(on) << which;
            }
            Then::Done => self.end_errand(),
            Then::Cool => self.hold = Some(Hold::Cool),
            // Not within one another.
            Then::Home(_) | Then::Level | Then::Feel(..) if self.within.is_some() => {
                self.fail(Trouble::CannotDo);
            }
            Then::Home(axes) if axes[self.profile.up()] && self.is_blind() => {
                self.fail(Trouble::CannotDo);
            }
            Then::Home(axes) => self.home(axes, true),
            Then::Level => {
                self.level(true);
            }
            Then::Feel(purpose, how) => {
                if !self.feel(purpose, how, true) {
                    self.fail(Trouble::CannotDo);
                }
            }
            Then::Tune(which, to) => {
                self.make_changes();
                let heater = self.heaters[which].as_mut();
                match heater.is_some_and(|heater| heater.tune(to)) {
                    true => self.hold = Some(Hold::Tune(which)),
                    false => self.fail(Trouble::TooHot),
                }
            }
            Then::Shake(plan) => self.shake(plan),
            Then::EvenOut(motor, both) => self.even_out(motor, both),
            Then::Phase(uses) => self.use_phase(uses),
            Then::Force(force) => self.force = Some(force),
            Then::Until(until) => (self.until, self.stopped) = (Some(until), None),
            Then::Asks(want) => {
                (self.got, self.meanwhile) = (None, None);
                self.hold = Some(Hold::Asks(want, self.now));
            }
            Then::Tapped => self.tell(Told::Tapped(self.tapped)),
            Then::Go(to, speed) => {
                if let Err(trouble) = self.go_by_hand(to, speed) {
                    self.fail(trouble);
                }
            }
            Then::Given(bed) => {
                self.unfollow();
                (self.mesh, self.measures) = (None, false);
                match self.shape_bed(&bed.bed(), None) {
                    Ok(mesh) => {
                        self.engine.set_mesh(Some(mesh));
                        self.partial = self.is_part(&bed);
                        self.bend.moved();
                    }
                    Err(trouble) => self.fail(trouble),
                }
            }
            Then::Pin(says) => {
                if let Some(pin) = &mut self.pin {
                    pin.tell(self.now, says);
                    self.hold = Some(Hold::Pin);
                }
            }
            Then::Prepared => {
                if let Err(trouble) = self.is_prepared() {
                    self.fail(trouble);
                }
            }
            Then::Gone(follows) => {
                if follows {
                    self.follow_as_before();
                }
                self.bend.moved();
            }
            Then::Stands(at, homed) => self.stands_at(at, homed),
            Then::Minds(minds, around) => {
                self.crashes.minds = minds.unwrap_or(self.crashes.minds);
                match around {
                    Some(true) if self.job && self.state == State::Running => {
                        // From the first time on.
                        let _ = self.around.get_or_insert(self.engine.mark().max(1));
                    }
                    Some(false) => {
                        self.around = None;
                        if core::mem::take(&mut self.quits) {
                            self.cancel();
                        }
                    }
                    _ => {}
                }
            }
            Then::Limp(motor, limp) => {
                self.limp &= !(1 << motor);
                self.limp |= u16::from(limp) << motor;
            }
            // It counts from the end of the last move, which was a little before this.
            Then::Dwell(ms) => {
                let tail = (self.engine.tail() * 1000.0 * MOMENTS as f32) as u32;
                // Or from the end of another pause.
                let gone = tail.min(self.moments.wrapping_sub(self.paused));
                self.hold = Some(Hold::Until(self.moments.wrapping_sub(gone), ms, false));
            }
            Then::LetGo => self.hold = Some(Hold::Until(self.moments, LETS, true)),
            Then::Burn(power, ms) => {
                self.engine.burn(power, ms as f32 / 1000.0);
                self.hold = Some(Hold::Moves(Then::Nothing));
            }
            Then::Heat(which) => {
                self.make_changes();
                self.hold = Some(Hold::Heat(which));
            }
            Then::Align => {
                self.unfollow();
                self.mesh = None;
                let end = self.profile.engine.limits.max[2];
                // As fast and as far as Prusa's firmware does it.
                self.move_up(end - 5.0, 15.0);
                self.move_up(end + 15.0, 15.0);
                self.hold = Some(Hold::Moves(Then::Aligned));
            }
            Then::Aligned => {
                let end = self.profile.engine.limits.max[2];
                let [x, y, _] = self.engine.end();
                self.engine.set_position([x, y, end]);
                self.move_up(end - 5.0, 15.0);
                self.homed[2] = false;
                self.home([false, false, true], true);
            }
            Then::Limits([xy, z]) => {
                let mut limits = self.profile.engine.limits;
                for (axis, [speed, accel]) in [xy, xy, z].into_iter().enumerate() {
                    limits.axis_speed[axis] = limits.axis_speed[axis].min(speed);
                    limits.axis_accel[axis] = limits.axis_accel[axis].min(accel);
                }
                if !self.engine.set_limits(&limits) {
                    self.fail(Trouble::CannotDo);
                }
            }
            Then::Soak => {
                self.make_changes();
                self.skips = false;
                self.hold = Some(Hold::Soak);
            }
            Then::HeatWithin(which, low, high) => {
                self.make_changes();
                self.skips = false;
                self.hold = Some(Hold::HeatWithin(which, low, high));
            }
            Then::Wait(reason) => match self.tool {
                Kind::Printer | Kind::Laser => {
                    // What was asked for before it is not to come in the middle of the pause.
                    self.make_changes();
                    self.pause_here(reason);
                }
                // The tool is out of the work, or the job would not stop here.
                // The machine can be moved by hand, to set the new tool up.
                Kind::Mill | Kind::Needle => {
                    self.aside = None;
                    self.spindle = 0.0;
                    self.coolant = false;
                    self.since = self.now;
                    self.state = State::Waiting(reason);
                }
            },
            Then::Spin(speed) => {
                let wait = if speed == 0.0 { 0 } else { SPIN_UP };
                self.spindle = speed;
                self.hold = Some(self.waits(wait));
            }
            Then::Probe(axis, to, speed) => self.probe(axis, to, speed),
            Then::Press(at, advance, smooth) => {
                self.train.pushers[at].press = [advance, smooth];
                self.press_again();
            }
            Then::Activate(_)
            | Then::Sync(..)
            | Then::Ride(..)
            | Then::Rides(..)
            | Then::Regear
            | Then::SaveRiders(_)
            | Then::RestoreRiders(..)
            | Then::Manual(_) => {
                let done = match then {
                    Then::Activate(extruder) => self.activate(extruder),
                    Then::Sync(at, extruder) => self.sync(at, extruder),
                    Then::Ride(which, rides) => self.ride(which.into(), rides),
                    Then::Rides(which, speed) => self.restore_on(which, speed),
                    Then::Regear => match self.regear.take() {
                        Some(new) => self.regear(new),
                        None => Ok(()),
                    },
                    Then::SaveRiders(mark) => self.save_riders(mark),
                    Then::RestoreRiders(mark, moves) => self.restore_riders(mark, moves),
                    Then::Manual(manual) => self.manual_on(manual),
                    _ => Ok(()),
                };
                if let Err(trouble) = done {
                    self.fail(trouble);
                }
            }
            Then::Axis(line, axis) => {
                if self.engine.is_there(line.into()) {
                    self.axis_on(line.into(), axis);
                } else {
                    self.hold = Some(Hold::Alone(then));
                }
            }
            Then::Shape => {
                self.shapes_carriages(!self.job);
                self.shape();
            }
            Then::Filament(at, steps) => {
                let before = core::mem::replace(&mut self.train.pushers[at].steps, steps);
                if self.gear().is_err() {
                    self.train.pushers[at].steps = before;
                    let _ = self.gear();
                    self.fail(Trouble::CannotDo);
                }
            }
            Then::Follow(true) => self.follow_again(true),
            Then::Follow(false) => self.unfollow(),
            Then::Twists(axis, count, [from, to]) => {
                self.profile.more.twists[usize::from(axis)] = (count > 0).then_some(Twist {
                    from,
                    to,
                    count,
                    by: [0.0; MESH],
                });
            }
            Then::Twisted(axis, at, by) => {
                if let Some(twist) = &mut self.profile.more.twists[usize::from(axis)] {
                    twist.by[usize::from(at)] = by;
                }
            }
            Then::Shift(by) => self.shift_mesh(by),
            Then::Cancel => self.cancel(),
            Then::Finish if !self.all_there() => self.hold = Some(Hold::Alone(then)),
            Then::Finish if self.empties_first(None) => {}
            Then::Finish => self.finish(self.ended_before().unwrap_or(Ended::Done)),
        }
    }

    /// Has filament be ahead by that much for the moves that are queued next. The machine has
    /// to rest if the window is another one, or if there was no pressure advance and now is.
    fn press(&mut self, advance: f32, smooth: f32) {
        let pace = self.engine.pace();
        self.engine.set_pace(Pace { advance, ..pace });
        self.engine.set_smooth(match advance {
            0.0 => 0.0,
            _ => smooth,
        });
    }

    /// An axis goes by this carriage of several, and rings as that does.
    fn shape_as(&mut self, axis: usize, which: usize) {
        let [always, now] = &self.shaped;
        let own = now[which].or(always[which]);
        let own = own.or(self.profile.shaping.map(|shaping| shaping[axis]));
        if let (Some(shaping), Some(own)) = (&mut self.modes.shaping, own)
            && shaping[axis] != own
        {
            shaping[axis] = own;
            // While a job is only read, and before the first, that comes later.
            if self.engine.is_done() {
                self.shape();
            }
        }
    }

    /// The carriages that go now are shaped so: from now on, or in this job. What is said while nothing is made counts
    /// always, as they have no place of their own in the settings.
    fn shapes_carriages(&mut self, always: bool) {
        let (Some(shared), Some(shaping)) = (&self.profile.carriages, self.modes.shaping) else {
            return;
        };
        let to = &mut self.shaped[usize::from(!always)];
        for (at, one) in shared.in_order() {
            if self.train.riders[at].rides != Rides::Not {
                to[at] = Some(shaping[usize::from(one.axis)]);
            }
        }
    }

    /// Shapes the axes as the job says, or the machine's settings. The machine rests.
    fn shape(&mut self) {
        if let Some(shaping) = self.modes.shaping {
            let shapers = shaping.map(|axis| axis.shaper().unwrap_or(hs_motion::Shaper::NONE));
            self.engine.set_shapers(&shapers);
        }
    }

    /// Goes by how uneven the bed is again. If nobody knows that yet, the probe finds out, if
    /// a job may wait for it.
    fn follow_again(&mut self, job: bool) {
        if !self.follows_bed() || self.homed != [true; 3] || self.engine.mesh().is_some() {
            return;
        }
        match self.mesh.take() {
            Some(mesh) => self.engine.set_mesh(Some(mesh)),
            // The job is going to say so itself.
            None if job && self.can_measure() && self.will_measure() => {
                self.measures = true;
            }
            None if job => {
                self.level(true);
            }
            None => {}
        }
    }

    fn can_measure(&self) -> bool {
        self.profile.bed.is_some() && self.profile.probe.is_some()
    }

    /// Whether what the job is about to say, or a macro of the machine's, has the bed measured, or followed as it was once
    /// measured.
    fn will_measure(&self) -> bool {
        const SAYS: [&[u8]; 2] = [b"BED_MESH_CALIBRATE", b"BED_MESH_PROFILE"];
        let next = (self.fed_from..self.fed_to).map(|at| self.fed[at as usize % FED]);
        let mut same = [0; 2];
        let mut says = next.map(|byte| {
            let byte = byte.to_ascii_uppercase();
            let mut all = false;
            for (same, says) in same.iter_mut().zip(SAYS) {
                *same = match byte {
                    byte if byte == says[*same] => *same + 1,
                    b'B' => 1,
                    _ => 0,
                };
                all |= *same == says.len();
                *same %= says.len();
            }
            all
        });
        self.profile.more.measures || says.any(|says| says)
    }

    /// How many of so many layers have been read and not begun. `from`: 0 if they begin
    /// with the move after the place noted, and 1 if with the one there.
    fn ahead(&self, count: u32, places: &[u32; LAYERS], from: u32) -> u32 {
        let mark = self.engine.mark() + from;
        let last = places[..(count as usize).min(LAYERS)].iter();
        last.filter(|at| **at >= mark).count() as u32
    }

    /// Notes where the job begins to lay down a layer. It says so itself, or the head is at
    /// another height than for the line before.
    fn note_layer(&mut self, from: [f32; 3], to: [f32; 3]) {
        if from[..2] == to[..2] {
            return;
        }
        let is_new = match self.layer {
            0 => fabsf(from[2] - self.height) > 0.01,
            _ => self.opens,
        };
        if is_new {
            self.lines.rotate_right(1);
            self.lines[0] = self.fed_from;
            self.laying += 1;
        }
        (self.opens, self.height) = (false, to[2]);
    }

    fn read_line(&mut self) {
        self.line_no += 1;
        let mut line = self.line;
        let text = line[..self.line_len].trim_ascii();
        let is_whole = self.line_len < LINE;
        self.line_len = 0;
        if text.starts_with(b";LAYER_CHANGE") || text.starts_with(b";LAYER:") {
            self.layers.rotate_right(1);
            self.layers[0] = self.fed_from;
            self.layer += 1;
            self.opens = true;
        }
        if let Some(feeds) = self.feeds[0]
            && is_whole
        {
            let len = text.len();
            let from = line.len() - line.trim_ascii_start().len();
            return self.read_for(&mut line[from..], len, feeds);
        }
        if self.names.has(command(text)) {
            match is_whole {
                true => self.call(text),
                false => self.fail(Trouble::Unreadable),
            }
            return;
        }
        self.obey_text(text);
    }

    /// Reads a line of a job whose filaments are somewhere else than the file says.
    fn read_for(&mut self, line: &mut [u8], len: usize, feeds: Feeds) {
        // A nozzle for several of them is as hot as the one that is in wants it: that of the only
        // print head, or of one that two of the file come from.
        let is_one = self.nozzle_of(1).is_none();
        let from = |which: u8| feeds.from[usize::from(which)];
        let has_that_in = |which: u8| which != feeds.first && from(which) == from(feeds.first);
        let as_it_is = Feeds::default();
        let said = match feeds.by_hand {
            true => renumber(line, len, &as_it_is),
            false => renumber(line, len, &feeds),
        };
        let Some((len, says)) = said else {
            return self.fail(Trouble::Unreadable);
        };
        match says {
            Says::Takes(which) => {
                if let Some((of, to)) = self.soon.take()
                    && of == which
                    && let nozzle = self.nozzle_of(from(which).into()).unwrap_or(NOZZLE)
                    && let Err(trouble) = self.heat_later(nozzle, to)
                {
                    return self.fail(trouble);
                }
                if let Some(feeds) = &mut self.feeds[0] {
                    feeds.first = which;
                }
                if feeds.by_hand {
                    if from(which) != from(feeds.first) {
                        self.after(Then::Wait(Reason::Feed(which)));
                    }
                    return;
                }
                self.feed = from(which);
            }
            Says::Heats(which, at, to) if is_one || has_that_in(which) => {
                line[at..to].fill(b' ');
                if which != feeds.first {
                    // For one that is not in yet, or out again.
                    let said = Line::read(line[..len].trim_ascii()).ok();
                    let heat = said.and_then(|line| line.number(b'S').or(line.number(b'R')));
                    if let Some(to) = heat.filter(|to| *to > 0.0) {
                        self.soon = Some((which, to as f32));
                    }
                    return;
                }
            }
            _ => {}
        }
        let text = line[..len].trim_ascii();
        match self.names.has(command(text)) {
            true => self.call(text),
            false => self.obey_text(text),
        }
    }

    /// Whether this machine has all the places that those are in.
    fn has_feeds(&self, feeds: &Feeds) -> bool {
        let there = |feed: &u8| match self.nozzle_of(1) {
            Some(_) => self.nozzle_of((*feed).into()).is_some(),
            None => usize::from(*feed) < FEEDS,
        };
        usize::from(feeds.first) < FEEDS && feeds.from.iter().all(there)
    }

    /// Has a job begin with a filament that its file says nothing about.
    fn open_with(&mut self, feed: u8) {
        let text = [b'T', b'0' + feed / 10 % 10, b'0' + feed % 10];
        let (text, len) = match feed {
            10.. => (text, 3),
            _ => ([b'T', text[2], 0], 2),
        };
        let text = &text[..len];
        match self.names.has(text) {
            true => self.call(text),
            false => self.obey_text(text),
        }
    }

    fn obey_text(&mut self, text: &[u8]) {
        let done = match Words::read(text) {
            // Klipper's own commands are words.
            Some(words) => self.obey_words(&words),
            None => match Line::read(text) {
                Ok(line) if line.words().is_empty() => Ok(()),
                Ok(line) => self.obey(&line),
                // Some have words for people, or for something else, behind a number.
                Err(_) if is_passed_over(text) => Ok(()),
                Err(_) => Err(Trouble::Unreadable),
            },
        };
        if let Err(trouble) = done {
            self.fail(trouble);
        }
    }

    // ---- Macros ----

    /// From now on lines that begin with one of these are somebody else's to work out: see
    /// [`Self::asks`].
    pub fn set_names(&mut self, names: &Names) {
        self.names = *names;
    }

    /// What it has to know of a macro before it can go on, if anything.
    pub fn asks(&self) -> Option<Ask> {
        let call = self.script.asks.filter(|_| self.script.is_on)?;
        let call = call.then(|| &self.line[..self.called]);
        Some(Ask::new(self.script.id, call, self.stands_for_macros()))
    }

    /// Tells it. Nothing happens unless `id` is what it asked last.
    pub fn answer(&mut self, id: u32, answer: Answer<'_>) {
        if !self.script.is_on || self.script.asks.is_none() || self.script.id != id {
            return;
        }
        let fits = match answer {
            Answer::Lines(lines, is_last) => self.script.give(lines, is_last),
            Answer::Wrong => false,
        };
        if !fits {
            self.fail(Trouble::Macro);
        }
    }

    /// Asks for what a line comes to, which stays here meanwhile.
    fn call(&mut self, line: &[u8]) {
        self.line[..line.len()].copy_from_slice(line);
        self.called = line.len();
        self.script.call();
    }

    /// Goes on with a macro, or with what it has said of the job. `None` if there is nothing
    /// of the kind, and otherwise whether there is more to do at once.
    fn script_on(&mut self) -> Option<bool> {
        if self.script.is_on {
            if self.script.asks.is_some() {
                return Some(false);
            }
            let mut line = [0; LINE];
            if let Some(len) = self.script.next(&mut line) {
                self.obey_text(line[..len].trim_ascii());
            }
            return Some(true);
        }
        match self.ends? {
            Ends::Pauses => {
                self.ends = Some(Ends::Resumes);
                self.after(Then::Wait(Reason::Program));
            }
            Ends::Cancels => {
                self.ends = None;
                self.after(Then::Cancel);
            }
            Ends::Resumes if self.names.has(b"RESUME") => {
                // If that does not go back by itself, it is done afterwards.
                self.ends = Some(Ends::GoesBack);
                self.call(b"RESUME");
            }
            Ends::Resumes | Ends::GoesBack => self.go_back(None),
        }
        Some(true)
    }

    /// Has everything be as it was before a pause.
    fn go_back(&mut self, speed: Option<f32>) {
        self.ends = None;
        if let Some(words) = Words::read(PAUSED)
            && let Err(trouble) = self.restore(&words, Some(speed.unwrap_or(RECOVER)))
        {
            self.fail(trouble);
        }
    }

    fn stands_for_macros(&self) -> Stands {
        let at = self.said_end();
        let used = self.engine.end_of_filament() - f64::from(self.used_before);
        let waiting = &self.changes[..self.changes_waiting];
        // What the job has said already, although the head is not there yet.
        let target = |which: usize| {
            waiting.iter().rev().find_map(|(_, change)| match change {
                Change::Heat(of, to) if *of == which => Some(*to),
                _ => None,
            })
        };
        let fan = waiting.iter().rev().find_map(|(_, change)| match change {
            Change::Fan(to) => Some(*to),
            _ => None,
        });
        let limits = &self.profile.engine.limits;
        Stands {
            axes: self.gcode_axes(),
            airs: self.airs_known(),
            weights: self.weights,
            object: self.bend.here(),
            left_out: self.bend.out().map(|out| out.map(|(object, _)| object)),
            told: self.told,
            skew: self.bend.skew(),
            reads: self.is_reading(),
            makes: self.job,
            tired: self.tired,
            ended: self.ended,
            job: self.jobs,
            at: [at[0], at[1], at[2], used],
            said: core::array::from_fn(|i| match i {
                E => self.modes.e,
                _ => at[i] - f64::from(self.zero[i]),
            }),
            bare: self.engine.bare_end(),
            offset: self.modes.offset,
            feed: self.modes.feed,
            speed: self.speed,
            flow: self.modes.flow,
            relative: [self.modes.relative, self.modes.relative_e],
            extras: self
                .extras
                .says(&self.profile.extras, &self.around(false), &self.power),
            turns: self.turns,
            heat: [NOZZLE, BED].map(|i| {
                let heater = self.heaters[i].as_ref()?;
                let target = target(i).unwrap_or(heater.target());
                Some([heater.now(), target, self.power[i]])
            }),
            coldest: self.profile.coldest,
            fan: fan.unwrap_or(self.fan),
            // Klipper says of one without axes that none is.
            homed: self.homed.map(|homed| homed && !self.profile.more.still),
            reach: [limits.min, limits.max],
            pace: self.engine.pace(),
            smooth: self.modes.smooth,
            retraction: self.modes.retraction,
            byte: self.fed_from,
            len: self.len,
            seconds: self.now.wrapping_sub(self.began) as f32 / 1000.0,
            used: used as f32,
            filament: self.has_filament(),
            feels: self.feelers(),
            unwatched: self.unwatched,
            thick: self.thick.says(self.modes.flow),
            hall: self.hall,
            paused: self.ends.is_some_and(|ends| ends != Ends::Cancels),
            follows: self.engine.mesh().is_some(),
            meshed: self.meshed,
            turned: self.phases.last,
            stopped: self.stopped,
            pulled: self.empty.now(),
            mmu: self.mmu,
            hot: self.empty.hot,
            straight: self.straight,
            extruder: self.train.extruder,
            press: self.train.presses(),
            rides: match &self.profile.carriages {
                Some(shared) => self.train.rides(shared),
                None => [None; CARRIAGES],
            },
            pressed: self.pressed,
            pressed_too: self.pressed_too,
            felt: match self.profile.probe_is_z() {
                true => self.pressed[self.profile.up()],
                false => self.felt,
            },
            limp: self.limp,
            phased: self.phase_is_used(),
            swells: (
                [self.swells.now, self.swells.from, self.swells.lifts as f32],
                self.swells.is_on,
            ),
        }
    }

    /// Obeys those of Klipper's commands that have to do with what is made. As with Klipper,
    /// one that nobody knows is passed over.
    fn obey_words(&mut self, words: &Words<'_>) -> Result<(), Trouble> {
        let number = |key: &str| match words.number(key) {
            Ok(number) => Ok(number.map(|number| number as f32)),
            Err(_) => Err(Trouble::Unreadable),
        };
        let within = |key: &str, range: RangeInclusive<f32>| match number(key)? {
            Some(number) if !range.contains(&number) => Err(Trouble::CannotDo),
            number => Ok(number),
        };
        let which = |key: &str| {
            let name = words.value(key).ok_or(Trouble::CannotDo)?;
            let mut room = [0; 64];
            match name.text(&mut room).map_err(|_| Trouble::CannotDo)? {
                "extruder" => Ok(NOZZLE),
                "heater_bed" => Ok(BED),
                name => {
                    let sensor = self
                        .extras
                        .sensor(&self.profile.extras, name, key == "HEATER");
                    sensor.ok_or(Trouble::CannotDo)
                }
            }
        };
        // No macro of Klipper's has a longer name.
        let mut name = [0; 40];
        let Some(name) = name.get_mut(..words.name.len()) else {
            return Ok(());
        };
        name.copy_from_slice(words.name);
        name.make_ascii_uppercase();
        let sound = || words.check().map_err(|_| Trouble::Unreadable);
        let object_of = |key: &str| {
            let name = words.value(key)?;
            Some(crate::bend::object_of(name.bytes()))
        };
        let skews = self.profile.more.skews.is_some();
        match &*name {
            b"TURN_OFF_HEATERS" => {
                for heater in 0..HEATERS {
                    if self.heaters[heater].is_some() {
                        self.change(Change::Heat(heater, 0.0));
                    }
                }
            }
            b"SET_IDLE_TIMEOUT" => {
                sound()?;
                match number("TIMEOUT")? {
                    Some(seconds) if seconds > 0.0 => self.modes.idle = seconds,
                    Some(_) => return Err(Trouble::CannotDo),
                    None => {}
                }
            }
            b"SET_HEATER_TEMPERATURE" => {
                sound()?;
                let to = number("TARGET")?.unwrap_or(0.0);
                self.heat_later(which("HEATER")?, to)?;
            }
            b"TEMPERATURE_WAIT" => {
                sound()?;
                let which = which("SENSOR")?;
                let (low, high) = (number("MINIMUM")?, number("MAXIMUM")?);
                if which < 2 && self.heaters[which].is_none() {
                    return Err(Trouble::CannotDo);
                }
                if low.is_none() && high.is_none() {
                    return Err(Trouble::Unreadable);
                }
                let (low, high) = (low.unwrap_or(f32::MIN), high.unwrap_or(f32::MAX));
                if low >= high {
                    return Err(Trouble::CannotDo);
                }
                self.after(Then::HeatWithin(which, low, high));
            }
            b"SET_VELOCITY_LIMIT" => {
                const LEAST: f32 = f32::MIN_POSITIVE;
                sound()?;
                let pace = self.engine.pace();
                self.engine.set_pace(Pace {
                    speed: within("VELOCITY", LEAST..=1e6)?.unwrap_or(pace.speed),
                    accel: within("ACCEL", LEAST..=1e9)?.unwrap_or(pace.accel),
                    corner_speed: within("SQUARE_CORNER_VELOCITY", 0.0..=1e6)?
                        .unwrap_or(pace.corner_speed),
                    cruise_ratio: within("MINIMUM_CRUISE_RATIO", 0.0..=0.999_999)?
                        .unwrap_or(pace.cruise_ratio),
                    ..pace
                });
            }
            b"SET_PRESSURE_ADVANCE" => {
                sound()?;
                let at = self.pusher_named(words.value("EXTRUDER"))?;
                let pace = self.engine.pace();
                let [advance, smooth] = self.train.pushers[at].press;
                let advance = within("ADVANCE", 0.0..=2.0)?.unwrap_or(advance);
                let smooth = within("SMOOTH_TIME", 0.0..=0.2)?.unwrap_or(smooth);
                let is_in_use = self.pusher_named(None) == Ok(at);
                let same = smooth == self.modes.smooth && (advance == 0.0) == (pace.advance == 0.0);
                if is_in_use && same {
                    self.train.pushers[at].press = [advance, smooth];
                    self.engine.set_pace(Pace { advance, ..pace });
                } else {
                    // Klipper stops for that as well.
                    self.at_rest(Then::Press(at, advance, smooth));
                }
            }
            b"SET_INPUT_SHAPER" => {
                let Some(mut shaping) = self.modes.shaping else {
                    return Ok(());
                };
                sound()?;
                if words.told().next().is_none() {
                    return Ok(());
                }
                let keys = [
                    ["SHAPER_TYPE_X", "SHAPER_FREQ_X", "DAMPING_RATIO_X"],
                    ["SHAPER_TYPE_Y", "SHAPER_FREQ_Y", "DAMPING_RATIO_Y"],
                    ["SHAPER_TYPE_Z", "SHAPER_FREQ_Z", "DAMPING_RATIO_Z"],
                ];
                for (axis, [kind, hertz, damping]) in shaping.iter_mut().zip(keys) {
                    if let Some(kind) = words.value("SHAPER_TYPE").or(words.value(kind)) {
                        let mut room = [0; 48];
                        let kind = kind.text(&mut room).map_err(|_| Trouble::CannotDo)?;
                        *axis = axis.as_said(kind).ok_or(Trouble::CannotDo)?;
                    }
                    axis.hertz = number(hertz)?.unwrap_or(axis.hertz);
                    axis.damping = number(damping)?.unwrap_or(axis.damping);
                    axis.shaper().ok_or(Trouble::CannotDo)?;
                }
                self.modes.shaping = Some(shaping);
                self.at_rest(Then::Shape);
            }
            b"SET_EXTRUDER_ROTATION_DISTANCE" => {
                sound()?;
                let at = self.pusher_named(words.value("EXTRUDER"))?;
                let Some(turn) = number("DISTANCE")? else {
                    return Ok(());
                };
                let own = at.checked_sub(1).and_then(|at| self.profile.motors[at]);
                let steps = own.map_or(self.profile.filament_turn, |motor| motor.turn) / turn;
                if !(0.5..=4000.0).contains(&fabsf(steps)) {
                    return Err(Trouble::CannotDo);
                }
                self.at_rest(Then::Filament(at, steps));
            }
            b"SAVE_GCODE_STATE" => {
                sound()?;
                self.save(mark(words))?;
            }
            b"RESTORE_GCODE_STATE" => {
                sound()?;
                let goes = number("MOVE")?.is_some_and(|goes| goes != 0.0);
                let speed = within("MOVE_SPEED", 0.0..=1e6)?;
                let speed = speed.unwrap_or(f32::INFINITY);
                self.restore(words, goes.then_some(speed))?;
            }
            b"SET_GCODE_OFFSET" => {
                sound()?;
                let keys = [
                    ("X", "X_ADJUST"),
                    ("Y", "Y_ADJUST"),
                    ("Z", "Z_ADJUST"),
                    ("E", "E_ADJUST"),
                ];
                let mut by = [0.0; AXES];
                for (i, (key, adjust)) in keys.into_iter().enumerate() {
                    let is = self.modes.offset[i];
                    by[i] = match number(key)? {
                        Some(to) => to - is,
                        None => number(adjust)?.unwrap_or(0.0),
                    };
                    self.modes.offset[i] = is + by[i];
                }
                for i in 0..3 {
                    self.zero[i] += by[i];
                }
                let moves = number("MOVE")?.is_some_and(|goes| goes != 0.0);
                if moves {
                    let mut to = self.said_end();
                    for i in 0..3 {
                        to[i] += f64::from(by[i]);
                    }
                    self.goes_as_told(to, by[E], within("MOVE_SPEED", 0.0..=1e6)?)?;
                } else {
                    self.modes.e -= f64::from(by[E]) / self.modes.flow;
                }
            }
            b"SET_FILAMENT_SENSOR" => {
                sound()?;
                let which = within("WHICH", 0.0..=FEELERS as f32)?.unwrap_or(0.0) as u8;
                let is = number("ENABLE")?.is_none_or(|is| is != 0.0);
                self.unwatched = self.unwatched & !(1 << which) | u8::from(!is) << which;
            }
            b"ENABLE_FILAMENT_WIDTH_SENSOR" | b"DISABLE_FILAMENT_WIDTH_SENSOR"
                if self.profile.more.gauge.is_some() =>
            {
                let is_on = name.starts_with(b"ENABLE");
                let pushes = number("FLOW_COMPENSATION")?.filter(|_| is_on);
                let pushes = pushes.map(|is| is != 0.0);
                self.set_thickness([Some(is_on), pushes, None], false);
            }
            b"ENABLE_FILAMENT_WIDTH_LOG" | b"DISABLE_FILAMENT_WIDTH_LOG" => {
                self.set_thickness([None, None, Some(name.starts_with(b"ENABLE"))], false);
            }
            b"RESET_FILAMENT_WIDTH_SENSOR" => self.set_thickness([None; 3], true),
            b"SET_RETRACTION" => {
                let Some(now) = self.modes.retraction else {
                    return Ok(());
                };
                sound()?;
                self.modes.retraction = Some(Retraction {
                    length: within("RETRACT_LENGTH", 0.0..=100.0)?.unwrap_or(now.length),
                    speed: within("RETRACT_SPEED", 1.0..=1000.0)?.unwrap_or(now.speed),
                    extra: within("UNRETRACT_EXTRA_LENGTH", 0.0..=100.0)?.unwrap_or(now.extra),
                    back_speed: within("UNRETRACT_SPEED", 1.0..=1000.0)?.unwrap_or(now.back_speed),
                });
                self.modes.is_back = false;
            }
            b"BED_MESH_CALIBRATE" => {
                sound()?;
                self.check_homed()?;
                let bed = match self.tool {
                    Kind::Mill => Some(STOCK),
                    _ => self.profile.bed,
                };
                let given = words.value("METHOD").is_some_and(|how| how.is("given"));
                if let Some(bed) = bed.filter(|_| given) {
                    let area = part_of(bed, words)?;
                    self.after(Then::Given(area));
                } else if let (Some(bed), Some(probe)) = (bed, self.feeler()) {
                    let how = how_often(&probe, words)?;
                    let probe = self.feeler_for(&how).unwrap_or(probe);
                    let mut area = part_of(bed, words)?;
                    // What is milled is wherever somebody has fixed it.
                    if self.tool == Kind::Mill {
                        for i in 0..2 {
                            area.min[i] += self.zero[i];
                            area.max[i] += self.zero[i];
                        }
                        area.across[0] += self.zero[2];
                    }
                    // Only where the probe gets to. Of a round bed that is seen place by place.
                    let limits = &self.profile.engine.limits;
                    let ways = area.round.map_or(self.profile.up(), |_| 0);
                    for i in 0..ways {
                        area.min[i] = area.min[i].max(limits.min[i] + probe.offset[i]);
                        area.max[i] = area.max[i].min(limits.max[i] + probe.offset[i]);
                    }
                    self.after(Then::Feel(Purpose::Mesh(area.stepped()), how));
                }
            }
            b"SET_HEIGHT" => {
                sound()?;
                let at = within("AT", 0.0..=MEASURED as f32)?.ok_or(Trouble::CannotDo)? as usize;
                // Without any it is from now on not known how high anything is.
                let Some(all) = words.value("Z") else {
                    self.heights.fill(f32::NAN);
                    return Ok(());
                };
                let (all, count) = all.up_to::<HEIGHTS>().ok_or(Trouble::Unreadable)?;
                let to = self.heights.iter_mut().skip(at);
                for (to, height) in to.zip(&all[..count]) {
                    *to = *height as f32;
                }
            }
            b"BED_MESH_CLEAR" => {
                self.measures = false;
                self.after(Then::Follow(false));
            }
            // There is one, whatever its name.
            b"BED_MESH_PROFILE" => {
                sound()?;
                if words.value("LOAD").is_some() && self.profile.bed.is_some() {
                    self.check_homed()?;
                    self.after(Then::Follow(true));
                }
            }
            // Objects that are left out: Klipper's `[exclude_object]`.
            b"EXCLUDE_OBJECT_START" => {
                sound()?;
                self.bend
                    .enter(Some(object_of("NAME").ok_or(Trouble::CannotDo)?));
            }
            b"EXCLUDE_OBJECT_END" => self.bend.enter(None),
            b"EXCLUDE_OBJECT_DEFINE" if words.value("RESET").is_some() => {
                self.bend.enter(None);
                self.bend.let_in(None);
            }
            b"EXCLUDE_OBJECT" => {
                sound()?;
                let name = object_of("NAME");
                let which = match words.value("CURRENT").is_some() {
                    true => name.or(self.bend.here()),
                    false => name,
                };
                if words.value("RESET").is_some() {
                    self.bend.let_in(name);
                } else if let Some(which) = which
                    && !self.leave_out(which)
                {
                    return Err(Trouble::CannotDo);
                } else if which.is_none() && words.value("CURRENT").is_some() {
                    return Err(Trouble::CannotDo);
                }
            }
            b"SET_SKEW" if skews => {
                sound()?;
                let mut skew = self.bend.skew();
                if number("CLEAR")?.is_some_and(|clear| clear != 0.0) {
                    skew = [0.0; 3];
                } else {
                    for (skew, key) in skew.iter_mut().zip(["XY", "XZ", "YZ"]) {
                        if let Some(lengths) = words.value(key) {
                            let lengths = lengths.numbers::<3>().ok_or(Trouble::Unreadable)?;
                            *skew = skew_of(lengths).ok_or(Trouble::CannotDo)?;
                        }
                    }
                }
                self.bend.set_skew(skew);
            }
            // Where a camera has seen that the stock is: `docs/board.md`.
            b"LAY_STOCK" => {
                sound()?;
                let number = |key: &str| -> Result<f64, Trouble> {
                    let number = words.number(key).map_err(|_| Trouble::Unreadable)?;
                    Ok(number.unwrap_or(0.0))
                };
                let (by, turn) = ([number("X")?, number("Y")?], number("TURN")?);
                if self.tool != Kind::Mill || by.iter().any(|by| fabs(*by) > 50.0) {
                    return Err(Trouble::CannotDo);
                }
                let zero = [self.zero[0].into(), self.zero[1].into()];
                self.bend.lay(zero, by, turn);
            }
            b"SKEW_PROFILE" if skews => {
                sound()?;
                let named = |value: Value<'_>| {
                    let mark = value.mark();
                    move |skew: &Option<(u64, Skew)>| skew.is_some_and(|(name, _)| name == mark)
                };
                if let Some(name) = words.value("LOAD") {
                    // As with Klipper, one that nobody knows changes nothing.
                    if let Some(Some((_, skew))) = self.skews.iter().find(|s| named(name)(s)) {
                        self.bend.set_skew(*skew);
                    }
                } else if let Some(name) = words.value("SAVE") {
                    let skew = self.bend.skew();
                    let there = self.skews.iter().position(|s| named(name)(s));
                    let free = there.or(self.skews.iter().position(Option::is_none));
                    self.skews[free.ok_or(Trouble::CannotDo)?] = Some((name.mark(), skew));
                } else if let Some(name) = words.value("REMOVE") {
                    let there = self.skews.iter_mut().find(|s| named(name)(s));
                    there.into_iter().for_each(|skew| *skew = None);
                }
            }
            b"GET_CURRENT_SKEW" if skews => {
                self.tell(Told::Skew(self.bend.skew().map(|v| v as f32)));
            }
            b"CALC_MEASURED_SKEW" if skews => {
                sound()?;
                let mut lengths = [0.0; 3];
                for (length, key) in lengths.iter_mut().zip(["AC", "BD", "AD"]) {
                    let found = words.number(key).map_err(|_| Trouble::Unreadable)?;
                    *length = found.filter(|v| *v > 0.0).ok_or(Trouble::CannotDo)?;
                }
                let skew = skew_of(lengths).ok_or(Trouble::CannotDo)?;
                self.tell(Told::Skew([skew as f32, 0.0, 0.0]));
            }
            b"TUNING_TOWER" => {
                sound()?;
                let built = self.bend.build(words).map_err(|_| Trouble::Unreadable)?;
                built.ok_or(Trouble::CannotDo)?;
            }
            // One motor by itself: Klipper's `[force_move]`.
            b"SET_KINEMATIC_POSITION" if self.profile.more.places => {
                sound()?;
                let at = [number("X")?, number("Y")?, number("Z")?];
                let axes = |value: Option<Value<'_>>, usual: bool| {
                    b"xyz".map(|axis| {
                        value.map_or(usual, |value| {
                            value.bytes().any(|b| b.eq_ignore_ascii_case(&axis))
                        })
                    })
                };
                let homed = axes(words.value("SET_HOMED"), true);
                let clear = words.value("CLEAR_HOMED").or(words.value("CLEAR"));
                let clear = axes(clear, false);
                let homed = [0, 1, 2].map(|i| match (homed[i], clear[i]) {
                    (_, true) => Some(false),
                    (true, _) => Some(true),
                    _ => None,
                });
                self.after(Then::Stands(at, homed));
            }
            b"FORCE_MOVE" | b"STEPPER_BUZZ" | b"TURN_MOTOR" => {
                let buzzes = &*name == b"STEPPER_BUZZ";
                // What says how far a motor has turned has to have it turn.
                let turns = &*name == b"TURN_MOTOR" && self.names.has(b"ANGLE_CALIBRATE");
                if !buzzes && !turns && !self.profile.more.force {
                    return Ok(());
                }
                sound()?;
                let motor = words.value("STEPPER").ok_or(Trouble::CannotDo)?;
                let motor = self.motor_named(motor).ok_or(Trouble::CannotDo)?;
                let (by, speed, accel, left) = match buzzes {
                    true => (BUZZ.0, BUZZ.1, 0.0, 2 * BUZZ.2 - 1),
                    false => {
                        let by = number("DISTANCE")?.ok_or(Trouble::CannotDo)?;
                        let speed = within("VELOCITY", f32::MIN_POSITIVE..=1e6)?;
                        let accel = within("ACCEL", 0.0..=1e9)?.unwrap_or(0.0);
                        (by, speed.ok_or(Trouble::CannotDo)?, accel, 0)
                    }
                };
                self.after(Then::Force(Force {
                    motor,
                    by,
                    speed,
                    accel,
                    left,
                    moves: false,
                    from: [0.0; 3],
                    paces: 0.0,
                    follows: false,
                }));
            }
            // One axis homes where the head is. The nozzle has got off what is below it before.
            b"HOME_ENDS" => {
                sound()?;
                let axis = words.value("AXIS").and_then(|axis| axis.bytes().next());
                let axis = axis.ok_or(Trouble::CannotDo)?.to_ascii_uppercase();
                self.stays_low = true;
                self.after(Then::Home(b"XYZ".map(|a| a == axis)));
            }
            // An MMU3. What it has said is `printer.mmu` then.
            b"MMU_DO" => {
                let mut room = [0; 8];
                let what = words.value("COMMAND").ok_or(Trouble::CannotDo)?;
                let what = what.text(&mut room).map_err(|_| Trouble::CannotDo)?;
                let [what @ (b'T' | b'L' | b'U' | b'E' | b'K' | b'H' | b'X')] = *what.as_bytes()
                else {
                    return Err(Trouble::CannotDo);
                };
                let slot = within("SLOT", 0.0..=255.0)?.unwrap_or(0.0) as u8;
                self.after(Then::Asks(Want::Mmu(MmuDo::Command(what, slot))));
            }
            b"MMU_SET" => {
                let at = within("REGISTER", 0.0..=35.0)?.ok_or(Trouble::CannotDo)?;
                let to = within("VALUE", 0.0..=65535.0)?.ok_or(Trouble::CannotDo)?;
                self.after(Then::Asks(Want::Mmu(MmuDo::Set(at as u8, to as u16))));
            }
            b"MMU_BUTTON" => {
                let which = within("BUTTON", 0.0..=2.0)?.ok_or(Trouble::CannotDo)?;
                self.after(Then::Asks(Want::Mmu(MmuDo::Button(which as u8))));
            }
            b"MMU_WAIT" => {
                let seconds = within("SECONDS", 0.0..=600.0)?.unwrap_or(120.0);
                self.after(Then::Asks(Want::MmuEnds(seconds)));
            }
            // Filament that is above what melts it may go when that is cold.
            b"COLD_FILAMENT" => {
                self.modes.coldest = match within("ENABLE", 0.0..=1.0)? {
                    Some(0.0) => f32::INFINITY,
                    _ => 0.0,
                };
            }
            b"LIMIT_AXES" => {
                sound()?;
                let most = |key: &str| {
                    let most = within(key, 1.0..=1e6)?;
                    Ok::<f32, Trouble>(most.unwrap_or(f32::INFINITY))
                };
                let xy = [most("XY_SPEED")?, most("XY_ACCEL")?];
                let z = [most("Z_SPEED")?, most("Z_ACCEL")?];
                self.at_rest(Then::Limits([xy, z]));
            }
            b"FILAMENT_PULLED" => {
                let tool = within("TOOL", -1.0..=NOZZLES as f32 - 1.0)?;
                let length = within("LENGTH", -1.0..=1000.0)?;
                let lock = within("LOCK", 0.0..=10.0)?;
                self.is_pulled(tool, length, lock);
            }
            b"GO_UNTIL" => {
                let until = self.reads_until(words)?;
                self.after(Then::Until(until));
            }
            // More print heads, and motors of all kinds.
            b"ACTIVATE_EXTRUDER" => {
                sound()?;
                let name = words.value("EXTRUDER").ok_or(Trouble::CannotDo)?;
                let extruder = Self::extruder_named(name).ok_or(Trouble::CannotDo)?;
                self.nozzle_of(extruder.into()).ok_or(Trouble::CannotDo)?;
                self.after(Then::Activate(extruder));
            }
            b"TELL_PIN" => {
                sound()?;
                let which = within("SAYS", 0.0..=7.0)?.ok_or(Trouble::CannotDo)? as usize;
                self.pin.ok_or(Trouble::CannotDo)?;
                self.after(Then::Pin(PinSays::ALL[which].1));
            }
            // How hard the head comes down on the bed to feel it, and how long it stands still before
            // that: `SET_SMART_EFFECTOR`.
            b"SET_PROBE_REST" => {
                for (is, key) in self.lands.iter_mut().zip(["ACCEL", "TIME"]) {
                    *is = within(key, 0.0..=1e6)?.unwrap_or(*is);
                }
            }
            b"PROBE_READY" => {
                sound()?;
                self.after(Then::Prepared);
            }
            b"TEMPERATURE_PROBE_ENABLE" if self.has_coil() => {
                let is = within("ENABLE", 0.0..=1.0)?.ok_or(Trouble::CannotDo)?;
                self.is_bare = is == 0.0;
            }
            b"TELL_TAP" => self.after(Then::Tapped),
            b"ASK_BOARD" => {
                let mut all = [0.0; 4];
                for (is, key) in all.iter_mut().zip(["KIND", "A", "B", "C"]) {
                    *is = number(key)?.unwrap_or(0.0);
                }
                if let Some(name) = words.value("STEPPER") {
                    all[1] = self.motor_named(name).ok_or(Trouble::CannotDo)? as f32;
                }
                let want = Want::read(all).ok_or(Trouble::CannotDo)?;
                match within("AFTER", 0.0..=1e5)? {
                    Some(seconds) => {
                        let from = self.now.wrapping_add((seconds * 1000.0) as u32);
                        self.meanwhile = Some((want, from));
                    }
                    None => self.after(Then::Asks(want)),
                }
            }
            // For a coil of which nobody knows yet what it does, and which Z would home by.
            b"TAKE_HEIGHT" if self.has_coil() => {
                let is = within("KNOWN", 0.0..=1.0)?.ok_or(Trouble::CannotDo)? > 0.0;
                let limits = &self.profile.engine.limits;
                let middle = is.then_some((limits.min[2] + limits.max[2]) / 2.0);
                self.after(Then::Stands([None, None, middle], [None, None, Some(is)]));
            }
            b"GO_BY_HAND" => {
                sound()?;
                let to = [number("X")?, number("Y")?, number("Z")?];
                let speed = within("SPEED", f32::MIN_POSITIVE..=1e4)?;
                self.after(Then::Go(to, speed.ok_or(Trouble::CannotDo)?));
            }
            b"SET_TWIST" => {
                sound()?;
                let whole = |key, most: usize| {
                    let n = within(key, 0.0..=most as f32)?;
                    Ok::<_, Trouble>(n.map(|n| n as u8))
                };
                let axis = whole("AXIS", 1)?.ok_or(Trouble::CannotDo)?;
                match (whole("COUNT", MESH)?, whole("AT", MESH - 1)?) {
                    (Some(count), _) => {
                        let [from, to] = [number("FROM")?, number("TO")?];
                        let ends = [from.unwrap_or(0.0), to.unwrap_or(0.0)];
                        self.after(Then::Twists(axis, count, ends));
                    }
                    (None, Some(at)) => {
                        let by = number("BY")?.ok_or(Trouble::CannotDo)?;
                        self.after(Then::Twisted(axis, at, by));
                    }
                    _ => return Err(Trouble::CannotDo),
                }
            }
            b"BED_MESH_OFFSET" => {
                sound()?;
                self.after(Then::Shift([number("X")?, number("Y")?, number("ZFADE")?]));
            }
            b"USE_PHASE_STEPPING" if self.profile.more.phase.is_some() => {
                sound()?;
                let uses = within("ENABLE", 0.0..=1.0)?.ok_or(Trouble::Unreadable)?;
                self.after(Then::Phase(uses != 0.0));
            }
            b"PHASE_STEPPING_CALIBRATE" if self.profile.more.phase.is_some() => {
                sound()?;
                let shakes = self.profile.more.shakes.ok_or(Trouble::CannotDo)?;
                let (motor, both) = match words.value("AXIS") {
                    None => (0, true),
                    Some(axis) if axis.is("X") => (0, false),
                    Some(axis) if axis.is("Y") => (1, false),
                    Some(_) => return Err(Trouble::CannotDo),
                };
                let has = |i: usize| shakes.chips[i].is_some();
                let hears = has(motor.into()) && (!both || has(1));
                if self.phasing.seen.is_none() || !hears || self.is_beside() {
                    return Err(Trouble::CannotDo);
                }
                self.check_homed()?;
                self.after(Then::EvenOut(motor, both));
            }
            b"CRASH_DETECTION"
                if self.profile.more.crashes || self.profile.more.phase.is_some() =>
            {
                sound()?;
                let is_on = within("ENABLE", 0.0..=1.0)?.unwrap_or(1.0) != 0.0;
                let goes_on = within("RECOVER", 0.0..=1.0)?.unwrap_or(1.0) != 0.0;
                let minds = match (is_on, goes_on) {
                    (false, _) => crash::Minds::Nothing,
                    (_, false) => crash::Minds::Stops,
                    _ => crash::Minds::GoesOn,
                };
                // `PAUSE=0`: the head is among things that it could not leave straight.
                let around = within("PAUSE", 0.0..=1.0)?.map(|may| may == 0.0);
                let says = |what| words.value(what).is_some();
                let other = around.is_none() || says("ENABLE") || says("RECOVER");
                self.after(Then::Minds(other.then_some(minds), around));
            }
            b"SET_Z_THERMAL_ADJUST" if self.profile.more.swelling.is_some() => {
                sound()?;
                if let Some(from) = number("REF_TEMP")? {
                    self.swells.from = from;
                }
                if let Some(by) = within("TEMP_COEFF", -1.0..=1.0)? {
                    self.swells.by = by;
                }
                if let Some(is_on) = within("ENABLE", 0.0..=1.0)? {
                    self.swells.is_on = is_on != 0.0;
                }
            }
            b"SET_STEPPER_ENABLE" => {
                sound()?;
                let motor = words.value("STEPPER").ok_or(Trouble::CannotDo)?;
                let motor = self.motor_named(motor).ok_or(Trouble::CannotDo)?;
                let on = number("ENABLE")?.unwrap_or(1.0) != 0.0;
                self.after(Then::Limp(motor as u8, !on));
            }
            b"SET_TMC_CURRENT" | b"SET_TMC_FIELD" | b"INIT_TMC" => {
                sound()?;
                let motor = words
                    .value("STEPPER")
                    .and_then(|name| self.motor_named(name));
                let motor = motor.ok_or(Trouble::CannotDo)? as u8;
                let says = match &*name {
                    b"INIT_TMC" => Drives::Again,
                    b"SET_TMC_CURRENT" => {
                        let amperes = |key| within(key, 0.0..=100.0);
                        let both = [amperes("CURRENT")?, amperes("HOLDCURRENT")?];
                        if both == [None; 2] {
                            return Ok(());
                        }
                        Drives::Amperes(both)
                    }
                    _ => {
                        let field = words.value("FIELD").ok_or(Trouble::CannotDo)?;
                        let mut small = [0; 24];
                        let len = field.bytes().count();
                        let small = small.get_mut(..len).ok_or(Trouble::CannotDo)?;
                        for (to, byte) in small.iter_mut().zip(field.bytes()) {
                            *to = byte.to_ascii_lowercase();
                        }
                        let field = Words::mark(small);
                        match (number("VALUE")?, within("VELOCITY", 0.0..=1e6)?) {
                            (Some(value), None) => Drives::Field(field, value as i32),
                            (None, Some(speed)) => Drives::Speed(field, speed),
                            _ => return Err(Trouble::CannotDo),
                        }
                    }
                };
                self.change(Change::Drive(Drive { motor, says }));
                if self.uses_phase() {
                    // It is told once the motors go by steps again.
                    self.after(Then::Nothing);
                }
            }
            b"SYNC_EXTRUDER_MOTION" => {
                sound()?;
                let at = self.pusher_named(words.value("EXTRUDER"))?;
                let to = words.value("MOTION_QUEUE").ok_or(Trouble::CannotDo)?;
                let extruder = match to.bytes().next() {
                    None => None,
                    Some(_) => {
                        let extruder = Self::extruder_named(to).ok_or(Trouble::CannotDo)?;
                        self.nozzle_of(extruder.into()).ok_or(Trouble::CannotDo)?;
                        Some(extruder)
                    }
                };
                self.after(Then::Sync(at, extruder));
            }
            b"SET_DUAL_CARRIAGE" if self.profile.carriages.is_some() => {
                sound()?;
                let which = words.value("CARRIAGE").ok_or(Trouble::CannotDo)?;
                let shared = self.profile.carriages.as_ref();
                let all = || shared.into_iter().flat_map(|shared| shared.in_order());
                let named = all().find(|(_, one)| one.mark == which.mark());
                // They have numbers only if there are two.
                let nth = match all().count() {
                    2 if which.is("0") => Some(0),
                    2 if which.is("1") => Some(1),
                    _ => None,
                };
                let named = named.or_else(|| all().nth(nth?));
                let (which, _) = named.ok_or(Trouble::CannotDo)?;
                let mode = match words.value("MODE") {
                    None => Rides::First,
                    Some(mode) => {
                        let mut room = [0; 10];
                        let mode = mode.text(&mut room).map_err(|_| Trouble::CannotDo)?;
                        let known = [
                            ("PRIMARY", Rides::First),
                            ("COPY", Rides::Copies),
                            ("MIRROR", Rides::Mirrors),
                            ("INACTIVE", Rides::Not),
                        ];
                        let is = |(name, _): &&(&str, _)| name.eq_ignore_ascii_case(mode);
                        known.iter().find(is).ok_or(Trouble::CannotDo)?.1
                    }
                };
                self.after(Then::Ride(which as u8, mode));
            }
            // What its carriages are called only the macros' core knows.
            b"SET_STEPPER_CARRIAGES" if self.profile.rows.is_some() => {
                sound()?;
                let motor = words.value("STEPPER").ok_or(Trouble::CannotDo)?;
                let motor = self.motor_named(motor).ok_or(Trouble::CannotDo)?;
                let mut room = [0; 96];
                let by = words.value("BY").ok_or(Trouble::CannotDo)?;
                let by = by.text(&mut room).map_err(|_| Trouble::CannotDo)?;
                let mut new = [0.0; CARRIAGES];
                for (to, by) in new.iter_mut().zip(by.split(',')) {
                    *to = by.parse().map_err(|_| Trouble::Unreadable)?;
                }
                self.regear = Some(Regear {
                    motor: motor as u8,
                    by: new,
                    unchecked: number("DISABLE_CHECKS")?.is_some_and(|is| is != 0.0),
                });
                self.after(Then::Regear);
            }
            b"SAVE_DUAL_CARRIAGE_STATE" | b"RESTORE_DUAL_CARRIAGE_STATE"
                if self.profile.carriages.is_some() =>
            {
                sound()?;
                let mark = words.value("NAME").map_or(0, Value::mark);
                match &*name {
                    b"SAVE_DUAL_CARRIAGE_STATE" => self.after(Then::SaveRiders(mark)),
                    _ => {
                        let moves = number("MOVE")?.is_none_or(|moves| moves != 0.0);
                        let speed = within("MOVE_SPEED", f32::MIN_POSITIVE..=1e6)?;
                        let moves = moves.then_some(speed.unwrap_or(0.0));
                        self.after(Then::RestoreRiders(mark, moves));
                    }
                }
            }
            b"MANUAL_STEPPER" => {
                sound()?;
                self.manual(words)?;
            }
            // Parts of the file again and again: Klipper's `[sdcard_loop]`.
            b"SDCARD_LOOP_BEGIN" if self.profile.more.loops => {
                sound()?;
                let count = within("COUNT", 0.0..=1e6)?.ok_or(Trouble::CannotDo)?;
                let free = self.loops.get_mut(self.looping).ok_or(Trouble::CannotDo)?;
                *free = (count as u32, self.fed_from);
                self.looping += 1;
            }
            b"SDCARD_LOOP_END" if self.profile.more.loops => {
                if self.looping > 0 {
                    let (count, at) = self.loops[self.looping - 1];
                    match count {
                        1 => self.looping -= 1,
                        _ => {
                            self.loops[self.looping - 1].0 = count.saturating_sub(1);
                            self.looped = true;
                            (self.fed_from, self.fed_to) = (at, at);
                        }
                    }
                }
            }
            b"SDCARD_LOOP_DESIST" if self.profile.more.loops => self.looping = 0,
            b"PID_CALIBRATE" => {
                sound()?;
                let which = which("HEATER")?;
                let to = number("TARGET")?.ok_or(Trouble::CannotDo)?;
                if self.tool != Kind::Printer {
                    return Err(Trouble::CannotDo);
                }
                match self.heaters.get(which) {
                    Some(Some(heater)) if heater.can_be(to) => {}
                    Some(Some(_)) => return Err(Trouble::TooHot),
                    _ => return Err(Trouble::CannotDo),
                }
                self.after(Then::Tune(which, to));
            }
            // The other core makes the second of what people write: `hs-macro`.
            // `ACCELEROMETER_MEASURE`: at rest, as with Klipper.
            b"RECORD" => {
                let which = within("SOURCE", 0.0..=(TAPES - 1) as f32)?;
                let which = which.ok_or(Trouble::Unreadable)?;
                let on = within("ON", 0.0..=1.0)?.ok_or(Trouble::Unreadable)?;
                self.after(Then::Tape(which as u8, on > 0.0));
            }
            b"SHAPER_CALIBRATE" | b"SHAKE_HEAD" => {
                sound()?;
                let shakes = self.profile.more.shakes.ok_or(Trouble::CannotDo)?;
                let one = |i: usize| core::array::from_fn(|axis| f32::from(u8::from(axis == i)));
                let part = |key| within(key, -1.0..=1.0);
                let along = match [part("X")?, part("Y")?, part("Z")?] {
                    [None, None, None] => match words.value("AXIS") {
                        None => [Some(one(0)), Some(one(1))],
                        Some(axis) if axis.is("X") => [Some(one(0)), None],
                        Some(axis) if axis.is("Y") => [Some(one(1)), None],
                        Some(axis) if axis.is("Z") => [Some(one(2)), None],
                        Some(_) => return Err(Trouble::CannotDo),
                    },
                    along => [Some(along.map(|part| part.unwrap_or(0.0))), None],
                };
                let is_z = along[0].is_some_and(|along| along[2] != 0.0);
                let mut how = shakes.how;
                if is_z {
                    [how.hertz[1], how.accel, how.sway[0]] = shakes.how_z;
                }
                let ([from, to], [sways, round]) = (&mut how.hertz, &mut how.sway);
                for (value, name, range) in [
                    (from, "FREQ_START", 1.0..=300.0),
                    (to, "FREQ_END", 1.0..=300.0),
                    (&mut how.faster, "HZ_PER_SEC", 0.05..=2.0),
                    (&mut how.accel, "ACCEL_PER_HZ", 0.1..=500.0),
                    (sways, "SWEEPING_ACCEL", 0.1..=10_000.0),
                    (round, "SWEEPING_PERIOD", 0.0..=10.0),
                    (&mut how.smooth, "MAX_SMOOTHING", 0.05..=100.0),
                ] {
                    *value = within(name, range)?.unwrap_or(*value);
                }
                let at = |key| within(key, -2000.0..=2000.0);
                let plan = ShakePlan {
                    along,
                    chips: within("CHIPS", 0.0..=255.0)?.unwrap_or(0.0) as u8,
                    at: match [at("AT_X")?, at("AT_Y")?, at("AT_Z")?] {
                        [Some(x), Some(y), Some(z)] => Some([x, y, z]),
                        _ => None,
                    },
                    finds: words.value("TEST").is_none(),
                    records: words.value("RECORD").is_some(),
                    is_shaped: within("INPUT_SHAPING", 0.0..=1.0)? == Some(1.0),
                    how,
                };
                let ways = plan.along.iter().flatten().count();
                if (0..ways).any(|i| plan.chips(&shakes, i) == 0) || self.is_beside() {
                    return Err(Trouble::CannotDo);
                }
                // Z has limits of its own.
                let limits = &self.profile.engine.limits;
                let sweep = Sweep {
                    along: along[0].unwrap_or_default(),
                    is_shaped: false,
                    hertz: how.hertz,
                    faster: how.faster,
                    accel: how.accel,
                    sway: how.sway,
                };
                let [accel, speed] = sweep.most();
                if is_z && (accel > limits.axis_accel[2] || speed > limits.axis_speed[2]) {
                    return Err(Trouble::TooFast);
                }
                self.check_homed()?;
                self.after(Then::Shake(plan));
            }
            // What feels the bed.
            // `G29 G` of Prusa's: until all of the bed is as warm as its sensor says.
            b"SOAK_BED" => self.after(Then::Soak),
            // `G29 P9` of Prusa's.
            b"TOUCH_CLEAN"
                if self
                    .profile
                    .probe
                    .is_some_and(|probe| probe.weighs && probe.eddy.is_none()) =>
            {
                let of = |key| within(key, -1000.0..=1000.0);
                let ([Some(x), Some(y)], [Some(w), Some(h)]) =
                    ([of("X")?, of("Y")?], [of("W")?, of("H")?])
                else {
                    return Err(Trouble::Unreadable);
                };
                let count = |size: f32| (size / WIPES).clamp(1.0, 100.0) as u8;
                let from = [x + w - WIPES / 2.0, y + WIPES / 2.0];
                self.check_homed()?;
                let how = self
                    .profile
                    .probe
                    .map_or(Samples::USUAL, |probe| probe.samples);
                self.after(Then::Feel(
                    Purpose::Clean(from, [count(w), count(h)]),
                    How::usual(how),
                ));
            }
            b"PROBE"
            | b"PROBE_ACCURACY"
            | b"HEAR_COIL"
            | b"SCREWS_TILT_CALCULATE"
            | b"BED_TILT_CALIBRATE"
            | b"QUAD_GANTRY_LEVEL"
            | b"Z_TILT_ADJUST"
            | b"Z_OFFSET_CALIBRATION" => {
                let Some(probe) = self.profile.probe else {
                    return Ok(());
                };
                sound()?;
                let mut how = how_often(&probe, words)?;
                if &*name == b"HEAR_COIL" {
                    how.way = Way::Scan(eddy::LISTENS);
                }
                let here = self.exact_end().map(|at| at as f32);
                let more = &self.profile.more;
                let purpose = match &*name {
                    b"PROBE" => Purpose::Here(here),
                    b"HEAR_COIL" if !self.has_coil() => return Ok(()),
                    b"HEAR_COIL" => Purpose::Heard(here),
                    b"PROBE_ACCURACY" => {
                        let count = within("SAMPLES", 1.0..=SAMPLES as f32)?;
                        Purpose::Accuracy(here, count.unwrap_or(10.0) as u8)
                    }
                    b"Z_OFFSET_CALIBRATION" if more.presses.is_none() => return Ok(()),
                    b"Z_OFFSET_CALIBRATION" => {
                        Purpose::Offset(within("ADJUST", -5.0..=5.0)?.unwrap_or(0.0))
                    }
                    b"BED_TILT_CALIBRATE" if more.tilts[..3].contains(&None) => return Ok(()),
                    b"BED_TILT_CALIBRATE" => Purpose::Tilt,
                    b"Z_TILT_ADJUST" | b"QUAD_GANTRY_LEVEL" => {
                        let Some((gantry, _)) = more.gantry else {
                            return Ok(());
                        };
                        if gantry.twists.is_some() != (&*name == b"QUAD_GANTRY_LEVEL") {
                            return Ok(());
                        }
                        let retries = within("RETRIES", 0.0..=30.0)?;
                        let tolerance = within("RETRY_TOLERANCE", 0.0..=1.0)?;
                        Purpose::Gantry(Tries::new(
                            retries.map_or(gantry.retries, |retries| retries as u8),
                            tolerance.unwrap_or(gantry.tolerance),
                        ))
                    }
                    _ if more.screws[0].is_none() => return Ok(()),
                    _ => {
                        let most = within("MAX_DEVIATION", 0.0..=100.0)?;
                        let way = match words.value("DIRECTION") {
                            None => 0,
                            Some(way) if way.is("CW") => 1,
                            Some(way) if way.is("CCW") => -1,
                            Some(_) => return Err(Trouble::CannotDo),
                        };
                        let most = most.filter(|most| *most > 0.0).unwrap_or(f32::INFINITY);
                        Purpose::Screws(most, way)
                    }
                };
                self.check_homed()?;
                if let Purpose::Gantry(_) = purpose {
                    self.straight = false;
                }
                if let Purpose::Offset(_) = purpose {
                    self.set_off(0.0);
                }
                self.after(Then::Feel(purpose, how));
            }
            // In a macro the rest of that comes first.
            b"PAUSE" if self.script.is_on => {
                if self.ends.is_none() {
                    self.save(Words::read(PAUSED).as_ref().map_or(0, mark))?;
                    self.ends = Some(Ends::Pauses);
                }
            }
            b"PAUSE" => self.after(Then::Wait(Reason::Program)),
            b"RESUME" if self.ends == Some(Ends::GoesBack) => {
                self.go_back(within("VELOCITY", 0.1..=1e6)?);
            }
            b"CANCEL_PRINT" if self.script.is_on => self.ends = Some(Ends::Cancels),
            b"CANCEL_PRINT" => self.after(Then::Cancel),
            _ => {
                if let Some((at, set)) = self.extras.read(&self.profile.extras, words)? {
                    self.change(Change::Extra(at, set));
                }
            }
        }
        Ok(())
    }

    /// Keeps how places are said, to go back to that.
    fn save(&mut self, mark: u64) -> Result<(), Trouble> {
        let now = Saved {
            mark,
            relative: self.modes.relative,
            relative_e: self.modes.relative_e,
            feed: self.modes.feed,
            speed: self.speed,
            flow: self.modes.flow,
            e: self.modes.e,
            zero: self.zero,
            offset: self.modes.offset,
            at: self.said_end(),
        };
        let mut saved = self.saved.iter_mut();
        let place = match saved.find(|s| s.is_some_and(|s| s.mark == mark)) {
            Some(place) => place,
            None => {
                let free = self.saved.iter_mut().find(|s| s.is_none());
                free.ok_or(Trouble::CannotDo)?
            }
        };
        *place = Some(now);
        Ok(())
    }

    /// Has places be said again as when that was kept, and if `goes` brings the head back at
    /// so many mm/s, or as fast as it was going then if that is without end.
    fn restore(&mut self, words: &Words<'_>, goes: Option<f32>) -> Result<(), Trouble> {
        let wanted = mark(words);
        let mut saved = self.saved.iter().flatten();
        let then = *saved
            .find(|saved| saved.mark == wanted)
            .ok_or(Trouble::CannotDo)?;
        self.modes.relative = then.relative;
        self.modes.relative_e = then.relative_e;
        self.modes.feed = then.feed;
        self.modes.flow = then.flow;
        // The filament is where it is, and is called what it was called then.
        self.modes.e = then.e;
        self.modes.offset = then.offset;
        self.speed = then.speed;
        self.zero = then.zero;
        match goes {
            Some(speed) => self.goes_as_told(then.at, 0.0, Some(speed).filter(|s| s.is_finite())),
            None => Ok(()),
        }
    }

    /// Does something that says how the machine goes from now on, once it rests. A job that
    /// is only read again does it at once.
    fn at_rest(&mut self, then: Then) {
        match self.is_reading() {
            true => self.then(then),
            false => self.after(then),
        }
    }

    /// A move that is asked for with a command: at `speed` in mm/s, or else as fast as the
    /// job goes.
    fn goes_as_told(
        &mut self,
        to: [f64; 3],
        extrude: f32,
        speed: Option<f32>,
    ) -> Result<(), Trouble> {
        let speed = match speed {
            Some(0.0) => return Err(Trouble::CannotDo),
            Some(speed) => speed,
            None => self.modes.feed * self.speed,
        };
        let to = self.allowed(to, extrude, true)?;
        self.make(to, extrude, speed, Beam::Off)
    }

    /// Pulls the filament back or pushes it again, as `G10` and `G11` have it.
    fn pull_or_push(&mut self, back: bool) -> Result<(), Trouble> {
        let Some(retraction) = self.modes.retraction else {
            return Ok(());
        };
        if core::mem::replace(&mut self.modes.is_back, back) == back {
            return Ok(());
        }
        let (length, speed) = match back {
            true => (-retraction.length, retraction.speed),
            false => (retraction.length + retraction.extra, retraction.back_speed),
        };
        // Klipper has this as a line of G-code, with so many digits.
        let length = libm::round(f64::from(length) * 1e5) / 1e5;
        let speed = libm::floorf(speed * 60.0) / 60.0 * self.speed;
        let to = self.said_end();
        self.goes_as_told(to, (length * self.modes.flow) as f32, Some(speed))
    }

    /// Heats a heater once the head is where the job is now.
    fn heat_later(&mut self, which: usize, to: f32) -> Result<(), Trouble> {
        match &self.heaters[which] {
            // Only the print head has anybody look after its heat.
            _ if self.tool != Kind::Printer && to > 0.0 => return Err(Trouble::CannotDo),
            Some(heater) if heater.can_be(to) => self.change(Change::Heat(which, to)),
            Some(_) => return Err(Trouble::TooHot),
            None if to == 0.0 => {}
            None => return Err(Trouble::CannotDo),
        }
        Ok(())
    }

    fn obey(&mut self, line: &Line) -> Result<(), Trouble> {
        let scale = if self.modes.inches { 25.4 } else { 1.0 };
        // A line may hold several commands: the modes come first, then what is
        // to be done, then the motion.
        let mut machine_zero = false;
        let mut motion = None;
        // Of a laser's, not one that is about how fast a fan turns, say.
        let has_power = match self.tool {
            Kind::Printer | Kind::Needle => false,
            Kind::Mill => true,
            Kind::Laser => line.words().iter().all(|&(letter, value)| match letter {
                b'M' => (3.0..=9.0).contains(&value) && value != 6.0,
                b'G' => value != 4.0,
                _ => true,
            }),
        };
        // A print that says nothing after a letter, or what makes no sense, is refused as
        // Klipper does. What is written for mills and lasers is not as strict.
        let strict = self.tool == Kind::Printer;
        let number = |letter: u8| match line.number(letter) {
            None if strict && line.has(letter) => Err(Trouble::Unreadable),
            value => Ok(value),
        };
        let over = |letter: u8| match number(letter)? {
            Some(value) if strict && value <= 0.0 => Err(Trouble::CannotDo),
            value => Ok(value),
        };
        // `M3 S9000` is as good as `S9000 M3`.
        if let Some(power) = line.number(b'S').filter(|_| has_power) {
            self.modes.spindle = power as f32;
        }
        for &(letter, value) in line.words() {
            if letter == b'F' && value > 0.0 {
                self.modes.feed = (value * scale / 60.0) as f32;
            }
            // With one decimal: G38.2 is 382.
            let code = libm::round(value * 10.0) as i32;
            match (letter, code) {
                // Klipper leaves that to a macro.
                (b'T', _) if self.tool == Kind::Printer && self.nozzle_of(1).is_some() => {
                    let extruder = value.max(0.0) as usize;
                    self.nozzle_of(extruder).ok_or(Trouble::CannotDo)?;
                    self.after(Then::Activate(extruder as u8));
                    return Ok(());
                }
                (b'G', 0 | 10 | 20 | 30) => motion = Some((code / 10) as u8),
                (b'G', 40) => {
                    let seconds = number(b'S')?.unwrap_or(0.0);
                    // Mills count P in seconds.
                    let each = match self.tool {
                        Kind::Printer | Kind::Needle => 1.0,
                        Kind::Mill | Kind::Laser => 1000.0,
                    };
                    let ms = number(b'P')?.unwrap_or(0.0) * each + seconds * 1000.0;
                    if strict && ms < 0.0 {
                        return Err(Trouble::CannotDo);
                    }
                    let power = self.power();
                    if self.modes.lights == Lights::Steady
                        && self.modes.motion > 0
                        && power > 0.0
                        && ms > 0.0
                    {
                        // As Grbl has it, the beam stays on. Longer than to get through
                        // something that is a fire.
                        if ms > BURN {
                            return Err(Trouble::CannotDo);
                        }
                        self.after(Then::Burn(power, ms as u32));
                        return Ok(());
                    }
                    self.after(Then::Dwell(ms.clamp(0.0, 3.6e6) as u32));
                    return Ok(());
                }
                (b'G', 100) if line.number(b'L') == Some(20.0) => {
                    // The tool is at this place of the job.
                    for i in 0..3 {
                        if let Some(value) = line.number(b'X' + i as u8) {
                            self.zero[i] = self.said_end()[i] as f32 - (value * scale) as f32;
                        }
                    }
                    return Ok(());
                }
                (b'G', 100 | 110) if self.tool == Kind::Printer => {
                    return self.pull_or_push(code == 100);
                }
                (b'G', 200) => self.modes.inches = true,
                (b'G', 210) => self.modes.inches = false,
                (b'G', 280) => {
                    let axes = b"XYZ".map(|a| line.has(a));
                    let axes = self.home_with(axes);
                    self.zero_from_offset(axes);
                    self.after(Then::Home(axes));
                    return Ok(());
                }
                (b'G', 290) => {
                    self.check_homed()?;
                    self.after(Then::Level);
                    return Ok(());
                }
                (b'G', 382 | 383) => {
                    self.check_homed()?;
                    let to = self.target(line, scale, false).map(|to| to as f32);
                    let at = self.end();
                    let mut moved = (0..3).filter(|&i| to[i] != at[i]);
                    let axis = moved.next().ok_or(Trouble::CannotDo)?;
                    if moved.next().is_some() {
                        return Err(Trouble::CannotDo);
                    }
                    self.after(Then::Probe(axis, to[axis], self.modes.feed.min(10.0)));
                    return Ok(());
                }
                (b'G', 530) => machine_zero = true,
                (b'G', 900) => self.modes.relative = false,
                (b'G', 910) => self.modes.relative = true,
                (b'G', 920) => {
                    for letter in *b"XYZE" {
                        number(letter)?;
                    }
                    let end = self.said_end().map(|at| at as f32);
                    for i in 0..3 {
                        if let Some(value) = line.number(b'X' + i as u8) {
                            self.zero[i] = end[i] - (value * scale) as f32;
                        }
                    }
                    if let Some(value) = line.number(b'E') {
                        self.modes.e = value;
                    }
                    if self.tool == Kind::Printer && !b"XYZE".iter().any(|l| line.has(*l)) {
                        // As with Klipper: all of it is zero here.
                        (self.zero, self.modes.e) = (end, 0.0);
                    }
                    return Ok(());
                }
                (b'G', plane @ (170 | 180 | 190)) => self.modes.plane = (plane / 10) as u8,
                // Cutter compensation.
                (b'G', 410 | 420) => return Err(Trouble::CannotDo),
                // Canned drilling cycles.
                (b'G', 730 | 810..=890) => return Err(Trouble::CannotDo),
                (b'M', 0 | 10 | 250 | 6010) => {
                    self.after(Then::Wait(Reason::Program));
                    return Ok(());
                }
                (b'M', 20 | 300) => {
                    self.after(Then::Finish);
                    return Ok(());
                }
                (b'M', 30 | 40 | 50) if self.tool == Kind::Laser => {
                    // For the lines that follow. Nothing waits for it.
                    self.modes.lights = match code {
                        30 => Lights::Steady,
                        40 => Lights::Even,
                        _ => Lights::No,
                    };
                }
                (b'M', 70 | 80 | 90) if self.tool == Kind::Laser => {
                    self.change(Change::Blow(code < 90));
                }
                (b'M', 30 | 40) => {
                    let speed = self.modes.spindle.clamp(0.0, self.profile.spindle);
                    if self.tool != Kind::Mill {
                        return Err(Trouble::CannotDo);
                    }
                    self.after(Then::Spin(if code == 30 { speed } else { -speed }));
                }
                (b'M', 50) => self.after(Then::Spin(0.0)),
                (b'M', 60) => {
                    let tool = line.number(b'T').unwrap_or(0.0).clamp(0.0, 999.0) as u16;
                    self.after(Then::Wait(Reason::Tool(tool)));
                    return Ok(());
                }
                (b'M', 70 | 80) => self.coolant = true,
                (b'M', 90) => self.coolant = false,
                (b'M', 730) => {
                    if let Some(minutes) = line.number(b'R') {
                        self.minutes_left = Some(minutes.clamp(0.0, 60_000.0) as u16);
                    }
                    return Ok(());
                }
                (b'M', 820) => self.modes.relative_e = false,
                (b'M', 830) => self.modes.relative_e = true,
                (b'M', 1040 | 1090 | 1400 | 1900) => {
                    let to = number(b'S')?.or(line.number(b'R')).unwrap_or(0.0) as f32;
                    let which = match line.number(b'T') {
                        _ if code >= 1400 => BED,
                        None => self.nozzle(),
                        Some(tool) => match self.nozzle_of(tool.max(0.0) as usize) {
                            Some(which) => which,
                            // There is none. That may be off.
                            None => return (to <= 0.0).then_some(()).ok_or(Trouble::CannotDo),
                        },
                    };
                    self.heat_later(which, to)?;
                    if matches!(code, 1090 | 1900) && to > 0.0 {
                        self.after(Then::Heat(which));
                    }
                    return Ok(());
                }
                (b'M', 1060 | 1070)
                    if line.number(b'P').is_some_and(|p| p >= 1.0)
                        && self.profile.more.numbers != [None; FAN_NUMBERS] =>
                {
                    let numbers = &self.profile.more.numbers;
                    let which = line.number(b'P').map_or(0, |p| p as usize);
                    let Some(Some(fan)) = numbers.get(which).copied() else {
                        return Ok(());
                    };
                    let of = |letter: u8| line.number(letter).map(|value| value as f32);
                    let is_under = code == 1060 && b"ABC".map(of) != [None; 3];
                    if line.has(b'R') && is_under {
                        let how = [of(b'A').unwrap_or(255.0), of(b'B').unwrap_or(0.0)];
                        let how = [how[0].clamp(0.0, 255.0), how[1], of(b'C').unwrap_or(0.0)];
                        self.change(Change::Air(air::Say::UnderBed(fan, how)));
                    } else if line.has(b'R') {
                        self.change(Change::Air(air::Say::Itself(fan)));
                    } else if code == 1070 || line.has(b'S') {
                        let to = of(b'S').filter(|_| code == 1060).unwrap_or(0.0);
                        let to = (to / 255.0).clamp(0.0, 1.0);
                        self.change(Change::Extra(fan, Set::To([to, 0.0, 0.0, 0.0], 0)));
                    }
                    let ramp = b"NG".map(of);
                    if code == 1060 && ramp != [None; 2] {
                        let [least, slope] = ramp;
                        let least = least.map(|least| least.clamp(0.0, 255.0));
                        self.change(Change::Air(air::Say::Ramp(least, slope)));
                    }
                    return Ok(());
                }
                // How warm the chamber is to be at most, and waiting for that.
                (b'M', 1410 | 1910) if self.profile.more.air.is_some() => {
                    let air = self.profile.more.air;
                    let to = b"SRC".map(|l| line.number(l).map(|to| to as f32));
                    let [at_least, there, at_most] = to;
                    let Some(to) = at_least.or(there).or(at_most) else {
                        return Ok(());
                    };
                    let to = to.clamp(0.0, air.map_or(0.0, |air| air.most));
                    self.change(Change::Air(air::Say::Target(to)));
                    if code == 1910 && to > 0.0 {
                        let slack = 3.0;
                        let least = if at_most.is_some() {
                            f32::MIN
                        } else {
                            to - slack
                        };
                        let most = if at_least.is_some() {
                            f32::MAX
                        } else {
                            to + slack
                        };
                        let sensor = air.map_or(0, |air| usize::from(air.sensor));
                        self.after(Then::HeatWithin(sensor, least, most));
                    }
                    return Ok(());
                }
                (b'M', 1470 | 1480) if self.profile.more.air.is_some() => {
                    self.change(Change::Air(air::Say::Filters(code == 1470)));
                    return Ok(());
                }
                (b'M', 1060 | 1070) => {
                    let to = match number(b'S')? {
                        _ if code == 1070 => 0.0,
                        Some(value) if strict && value < 0.0 => return Err(Trouble::CannotDo),
                        Some(value) => (value as f32 / 255.0).clamp(0.0, 1.0),
                        None => 1.0,
                    };
                    self.change(Change::Fan(to));
                    return Ok(());
                }
                (b'M', 2010) if self.profile.more.prusa => {
                    let both = b"XY".map(|l| line.number(l).map(|to| to as f32));
                    if let Some(most) = both[0].or(both[1]) {
                        self.modes.swiftest = both[1].map_or(most, |y| y.min(most)).max(1.0);
                        let pace = self.engine.pace();
                        self.engine.set_pace(Pace {
                            accel: pace.accel.min(self.modes.swiftest),
                            ..pace
                        });
                    }
                    return Ok(());
                }
                (b'M', 3020) if self.profile.more.prusa => {
                    // Never colder than plastic of any kind is soft.
                    if let Some(to) = line.number(b'S') {
                        self.modes.coldest = (to as f32).max(140.0);
                    }
                    return Ok(());
                }
                (b'M', 5910) if self.profile.more.jumps.is_some() => {
                    if let Some(on) = line.number(b'S') {
                        self.modes.jumps = Some(on > 0.0);
                    } else if line.has(b'R') {
                        self.modes.jumps = None;
                    }
                    return Ok(());
                }
                // Only the filament's motor.
                (b'M', 840 | 180)
                    if self.profile.more.prusa
                        && line.has(b'E')
                        && !b"XYZ".iter().any(|letter| line.has(*letter)) =>
                {
                    self.after(Then::Limp(E as u8, true));
                    return Ok(());
                }
                (b'M', 2040) => {
                    // As Klipper has it: the lower one if there are two.
                    let two = over(b'P')?.zip(over(b'T')?);
                    let accel = over(b'S')?.or(two.map(|(p, t)| p.min(t)));
                    let pace = self.engine.pace();
                    let most = self.modes.swiftest;
                    self.engine.set_pace(Pace {
                        accel: accel.map_or(pace.accel, |accel| (accel as f32).min(most)),
                        ..pace
                    });
                    return Ok(());
                }
                (b'M', 2210) => {
                    let percent = number(b'S')?.unwrap_or(100.0);
                    if !(percent > 0.0 && percent <= 1000.0) {
                        return Err(Trouble::CannotDo);
                    }
                    self.modes.flow = percent / 100.0;
                    return Ok(());
                }
                (b'M', 2200) => {
                    let percent = over(b'S')?.unwrap_or(100.0);
                    self.speed = (percent as f32 / 100.0).clamp(0.1, 3.0);
                    return Ok(());
                }
                (b'M', 180 | 840) if self.may_let_go() => {
                    self.after(Then::LetGo);
                    return Ok(());
                }
                (b'M', 4000) => {
                    self.after(Then::Nothing);
                    return Ok(());
                }
                (b'M', 6000) => {
                    self.after(Then::Wait(Reason::Filament));
                    return Ok(());
                }
                (b'M', 1120) if !self.is_reading() => {
                    self.stop(Fault::Pressed);
                    return Ok(());
                }
                // Anything else does no harm to leave out.
                (b'M', _) => return Ok(()),
                _ => {}
            }
        }
        if let Some(motion) = motion {
            for letter in *b"XYZE" {
                number(letter)?;
            }
            over(b'F')?;
            self.modes.motion = motion;
        }
        let goes = b"XYZE".map(|l| line.number(l).is_some());
        // A full circle need not name an axis.
        let round = self.modes.motion >= 2 && line.has(b'I') | line.has(b'J');
        if goes != [false; 4] || motion.is_some() && round || self.has_axes(line) {
            self.go(line, scale, machine_zero)?;
        }
        Ok(())
    }

    /// What a laser is to have now, as a share of its full power.
    fn power(&self) -> f32 {
        match self.profile.laser {
            Some(laser) if self.tool == Kind::Laser => {
                (self.modes.spindle / laser.scale).clamp(0.0, 1.0)
            }
            _ => 0.0,
        }
    }

    /// What it does on the way of the next line. `G0` goes there in the dark.
    fn beam(&self) -> Beam {
        let power = self.power();
        match self.modes.lights {
            _ if self.modes.motion == 0 || power == 0.0 => Beam::Off,
            Lights::No => Beam::Off,
            Lights::Steady => Beam::Steady(power),
            Lights::Even => Beam::Even(power, self.modes.feed),
        }
    }

    /// Waits for so many milliseconds from now on, as the pulses have it.
    fn waits(&self, ms: u32) -> Hold {
        Hold::Until(self.moments, ms, false)
    }

    /// Switches the motors off as soon as everything rests. What has a switch has to home again.
    fn let_go(&mut self) {
        self.loose = true;
        self.limp = 0;
        self.straight = false;
        if self.is_delta() {
            self.part();
        }
        self.homed = self.profile.known();
    }

    /// Whether its motors may be switched off by a job, or because nobody is there. Not if a
    /// person would have to push it to its place again. A mill or a laser may have a zero that
    /// somebody has taken pains with.
    fn may_let_go(&self) -> bool {
        self.tool == Kind::Printer && self.profile.by_hand() == [false; 3]
    }

    /// Does something once every move queued so far is done.
    fn after(&mut self, then: Then) {
        if self.is_reading() {
            // It has all been done, and only where that left the head matters.
            match then {
                Then::Home(axes) => self.has_homed(axes),
                Then::Stands(at, _) => {
                    if let Some(returning) = &mut self.returning {
                        let ends = returning.end.iter_mut().zip(at);
                        ends.for_each(|(end, at)| *end = at.unwrap_or(*end));
                    }
                }
                Then::Until(until) => {
                    if let (Some(returning), None) = (&mut self.returning, until.ends) {
                        let ends = returning.end.iter_mut().zip(until.by);
                        ends.for_each(|(end, by)| *end += by);
                    }
                }
                // Which print head is in use, and what goes by it.
                Then::Activate(_)
                | Then::Sync(..)
                | Then::Ride(..)
                | Then::Regear
                | Then::SaveRiders(_) => {
                    self.then(then);
                }
                Then::RestoreRiders(mark, _) => self.then(Then::RestoreRiders(mark, None)),
                Then::Manual(manual) => self.was_moved(manual),
                Then::Axis(line, axis) => self.axis_on(line.into(), axis),
                _ => {}
            }
            return;
        }
        self.hold = Some(Hold::Moves(then));
    }

    /// Once an axis of a printer has homed, `G92` is forgotten for it, and what
    /// `SET_GCODE_OFFSET` said is not. A belt's zero is wherever it is.
    fn zero_from_offset(&mut self, axes: [bool; 3]) {
        if self.tool == Kind::Printer {
            let known = self.profile.known();
            for i in (0..3).filter(|&i| axes[i] && !known[i]) {
                self.zero[i] = self.modes.offset[i];
            }
        }
    }

    fn check_homed(&self) -> Result<(), Trouble> {
        if self.homed == [true; 3] || self.is_reading() {
            Ok(())
        } else {
            Err(Trouble::NotHomed)
        }
    }

    /// Where a line goes, in the machine.
    fn target(&self, line: &Line, scale: f64, machine_zero: bool) -> [f64; 3] {
        let mut to = self.said_end();
        for i in 0..3 {
            if let Some(value) = line.number(b'X' + i as u8) {
                let value = value * scale;
                to[i] = if self.modes.relative {
                    to[i] + value
                } else if machine_zero {
                    value
                } else {
                    value + f64::from(self.zero[i])
                };
            }
        }
        to
    }

    fn go(&mut self, line: &Line, scale: f64, machine_zero: bool) -> Result<(), Trouble> {
        let to = self.target(line, scale, machine_zero);
        let mut extrude = 0.0;
        if let Some(value) = line.number(b'E') {
            let value = value * scale;
            // As with Klipper, everything is relative after `G91`, and after `G90` filament
            // is what `M82` or `M83` last said.
            let e = if self.modes.relative_e || self.modes.relative {
                self.modes.e + value
            } else {
                value
            };
            extrude = ((e - self.modes.e) * self.modes.flow) as f32;
            self.modes.e = e;
        }
        if self.modes.motion < 2 {
            self.axes_go(line, scale)?;
        }
        let to = self.allowed(to, extrude, self.modes.motion < 2)?;
        let feed = self.modes.feed * self.speed;
        let beam = self.beam();
        match self.modes.motion {
            // Mills go as fast as they can when they are not cutting.
            0 if self.tool != Kind::Printer => {
                self.make(to, extrude, self.profile.engine.limits.speed, beam)
            }
            0 | 1 => self.make(to, extrude, feed, beam),
            clockwise_or_not => {
                let to = to.map(|to| to as f32);
                self.go_round(line, scale, clockwise_or_not == 2, to, extrude, feed)
            }
        }
    }

    /// Where the head goes for a move there, if it may go at all. `straight`: it is a line.
    fn allowed(&self, to: [f64; 3], extrude: f32, straight: bool) -> Result<[f64; 3], Trouble> {
        // A needle that turns has nothing to do with filament.
        let turns = self.tool == Kind::Needle && self.profile.turns;
        let pushes = self.tool == Kind::Printer && !self.profile.more.headless;
        if extrude != 0.0 && !pushes && !turns {
            return Err(Trouble::CannotDo);
        }
        if extrude != 0.0 && !turns && !self.is_warm() && !self.is_reading() {
            return Err(Trouble::Cold);
        }
        let from = self.said_end();
        let [ratio, little, longest] = self.profile.more.pushes;
        // Most machines have no such limits, and lines come thick and fast.
        let is_limited = ratio < f32::MAX || longest < f32::MAX;
        if is_limited && extrude != 0.0 && self.tool == Kind::Printer {
            let by = [0, 1, 2].map(|i| (to[i] - from[i]) as f32);
            let far = sqrtf(by.iter().map(|by| by * by).sum());
            let is_alone = extrude < 0.0 || straight && by[..2] == [0.0; 2];
            let is_too_much = match is_alone {
                true => fabsf(extrude) > longest,
                // An arc is longer than what is straight to its end.
                false => straight && extrude > ratio * far && extrude > little,
            };
            if is_too_much {
                return Err(Trouble::TooMuch);
            }
        }
        // As with Klipper only what moves has to know where it is. A delta's three do together.
        let round = self.round();
        let moves = [0, 1, 2].map(|i| to[i] != from[i] || !straight && round[..2].contains(&i));
        if self.is_delta() && moves.contains(&true) || (0..3).any(|i| moves[i] && !self.homed[i]) {
            self.check_homed()?;
        }
        // What slicers have printers do before and after a print counts on Marlin,
        // which goes no further than it can. That does no harm as long as nothing is
        // laid down on the way.
        if self.tool == Kind::Printer && extrude <= 0.0 && straight {
            let near = self.bend.goes(to).map(|to| to as f32);
            if !self.engine.reaches(near) && !self.bend.is_inside() {
                let near = self.engine.nearest(near).map(f64::from);
                return Ok(self.bend.unbent(near));
            }
        }
        Ok(to)
    }

    /// In a machine that is closed what has been made may run into the lid, or the filament's tube, if the bed goes up
    /// again by much, to make something else beside it. Somebody has to have a look, once in a job.
    fn minds_ceiling(&mut self, to: f32) -> bool {
        let (Some(most), Some(laid)) = (self.profile.more.ceiling, self.laid) else {
            return false;
        };
        let runs = self.job && self.state == State::Running && !self.is_beside();
        let minds = runs && !self.may_go_down && laid[1][2] - to > most;
        self.may_go_down |= minds;
        minds
    }

    /// A move of the job. What it has to say before is said first, and what is left out of it is
    /// not made.
    fn make(&mut self, to: [f64; 3], extrude: f32, speed: f32, beam: Beam) -> Result<(), Trouble> {
        let from = self.said_end();
        // It has not said so after all.
        if self.measures && extrude > 0.0 && from[..2] != to[..2] && !self.is_beside() {
            self.measures = false;
            self.pending = Some(Pending {
                to,
                extrude,
                speed,
                beam,
            });
            self.after(Then::Level);
            return Ok(());
        }
        if self.minds_ceiling(to[2] as f32) {
            self.pending = Some(Pending {
                to,
                extrude,
                speed,
                beam,
            });
            self.after(Then::Wait(Reason::Ceiling));
            return Ok(());
        }
        let mut extrude = extrude;
        if !self.is_reading() {
            let pending = Pending {
                to,
                extrude,
                speed,
                beam,
            };
            if self.pushes_first(pending)? {
                return Ok(());
            }
            extrude = self.pushes_back(extrude).1;
        }
        let height = to[2] - f64::from(self.zero[2]);
        if let Some(says) = self.bend.tower_says(from, to, height, extrude) {
            let text = says.text();
            match (self.names.has(command(text)), self.is_reading()) {
                (true, _) if self.script.is_on => return Err(Trouble::Macro),
                (true, _) => self.call(text),
                (false, _) => self.obey_text(text),
            }
            if !self.is_reading() {
                self.pending = Some(Pending {
                    to,
                    extrude,
                    speed,
                    beam,
                });
                return Ok(());
            }
        }
        if let Some(config) = &self.profile.more.swelling
            && self.swells.is_on
            && from[..2] != to[..2]
        {
            let step = 1.0 / self.profile.engine.machine.steppers[2].steps_per_mm;
            self.bend.set_lifts(self.swells.lift(config, to[2], step));
        }
        match self.bend.take(to, f64::from(extrude)) {
            Some((to, extrude)) => {
                // There and back again is not quite the same place. An axis that stays has to, or
                // filament alone would be a move of next to no length with all of it.
                let end = self.exact_end();
                let to = [0, 1, 2].map(|i| match fabs(to[i] - end[i]) < SAME {
                    true => end[i],
                    false => to[i],
                });
                self.bend.went(to);
                self.push_exactly(to, extrude as f32, speed, beam)
            }
            None => Ok(()),
        }
    }

    /// The same for a place that is not as exact. An axis that stays where it is does so
    /// exactly.
    fn make_near(
        &mut self,
        to: [f32; 3],
        extrude: f32,
        speed: f32,
        beam: Beam,
    ) -> Result<(), Trouble> {
        let end = self.said_end();
        let to = [0, 1, 2].map(|i| match to[i] == end[i] as f32 {
            true => end[i],
            false => f64::from(to[i]),
        });
        self.make(to, extrude, speed, beam)
    }

    /// Leaves out what is left of an object.
    fn leave_out(&mut self, object: Object) -> bool {
        let machine = self.exact_end();
        self.bend.leave_out(object, self.fed_from, machine)
    }

    fn push(&mut self, to: [f32; 3], extrude: f32, speed: f32, beam: Beam) -> Result<(), Trouble> {
        // An axis that stays where it is does so exactly.
        let end = self.exact_end();
        let to = [0, 1, 2].map(|i| match to[i] == end[i] as f32 {
            true => end[i],
            false => f64::from(to[i]),
        });
        self.push_exactly(to, extrude, speed, beam)
    }

    fn push_exactly(
        &mut self,
        exact: [f64; 3],
        extrude: f32,
        speed: f32,
        beam: Beam,
    ) -> Result<(), Trouble> {
        let to = exact.map(|to| to as f32);
        if extrude > 0.0 && self.job && !self.is_beside() {
            let from = self.end();
            self.note_layer(from, to);
            // What it pushes without going anywhere falls down if there is nothing under it, as at the switch of
            // Z, and is not as high as that.
            let top = self.laid.map_or(0.0, |laid| laid[1][2]);
            let falls = from == to && self.profile.belt.is_none() && to[2] > top + FALLS;
            if !falls {
                let laid = self.laid.get_or_insert([from; 2]);
                for i in 0..3 {
                    laid[0][i] = laid[0][i].min(from[i]).min(to[i]);
                    laid[1][i] = laid[1][i].max(from[i]).max(to[i]);
                }
            }
        }
        if self.is_reading() {
            self.was_there(to, extrude);
            return Ok(());
        }
        self.notes_pull(extrude);
        let wanted = Move {
            to,
            extrude,
            speed,
            beam,
            mark: self.fed_from,
        };
        let done = match self.is_beside() {
            true => self.engine.push_aside(wanted),
            false => {
                self.carry_axes();
                self.engine.push_exactly(wanted, exact)
            }
        };
        match done {
            Ok(()) => Ok(()),
            Err(Refused::OutOfBounds) => Err(Trouble::OutOfBounds),
            Err(Refused::Nonsense | Refused::Full) => Err(Trouble::CannotDo),
        }
    }

    // ---- Arcs ----

    /// Whether an axis that has found its place stays there, where its switch closed, as with Klipper, whose macros
    /// count on that. The switches of what cuts are for when it goes too far as well, so it goes off them.
    fn stays_there(&self) -> bool {
        self.tool == Kind::Printer
    }

    /// The axes of [`Arc::axes`], as the job has it now. Which way round is clockwise in the plane of X and
    /// Z Klipper has the other way round than every mill.
    fn round(&self) -> [usize; 3] {
        match (self.modes.plane, self.tool) {
            (18, Kind::Printer) => [0, 2, 1],
            (18, _) => [2, 0, 1],
            (19, _) => [1, 2, 0],
            _ => [0, 1, 2],
        }
    }

    fn go_round(
        &mut self,
        line: &Line,
        scale: f64,
        clockwise: bool,
        end: [f32; 3],
        extrude: f32,
        speed: f32,
    ) -> Result<(), Trouble> {
        use core::f32::consts::TAU;
        let axes = self.round();
        let [a, b, along] = axes;
        let at = self.said_end().map(|at| at as f32);
        let offset = |letter| line.number(letter).map(|v| (v * scale) as f32);
        let centre = if let Some(radius) = offset(b'R') {
            let (dx, dy) = (end[a] - at[a], end[b] - at[b]);
            let apart = sqrtf(dx * dx + dy * dy);
            if apart == 0.0 || fabsf(radius) < 0.5 * apart - 0.01 {
                return Err(Trouble::CannotDo);
            }
            let height = sqrtf((radius * radius - 0.25 * apart * apart).max(0.0));
            // A negative radius asks for the long way round.
            let side = if clockwise == (radius > 0.0) {
                -height
            } else {
                height
            };
            [
                at[a] + 0.5 * dx - side * dy / apart,
                at[b] + 0.5 * dy + side * dx / apart,
            ]
        } else {
            [
                at[a] + offset(b'I' + a as u8).unwrap_or(0.0),
                at[b] + offset(b'I' + b as u8).unwrap_or(0.0),
            ]
        };
        let from = [at[a] - centre[0], at[b] - centre[1]];
        let to = [end[a] - centre[0], end[b] - centre[1]];
        let radius = sqrtf(from[0] * from[0] + from[1] * from[1]);
        let end_radius = sqrtf(to[0] * to[0] + to[1] * to[1]);
        if radius < 0.001 || fabsf(radius - end_radius) > 0.1 + 0.001 * radius {
            return Err(Trouble::CannotDo);
        }
        let angle = atan2f(from[1], from[0]);
        let mut sweep = atan2f(to[1], to[0]) - angle;
        if clockwise {
            while sweep >= -1e-5 {
                sweep -= TAU;
            }
        } else {
            while sweep <= 1e-5 {
                sweep += TAU;
            }
        }
        let long = radius * fabsf(sweep);
        let far = sqrtf(long * long + (end[along] - at[along]) * (end[along] - at[along]));
        if self.tool == Kind::Printer && extrude > self.profile.more.pushes[0] * far {
            return Err(Trouble::TooMuch);
        }
        if self.is_reading() {
            // Halfway round first, as it does not come to where it was in one go.
            let (sin, cos) = sincosf(angle + 0.5 * sweep);
            let mut half = [0.0; 3];
            half[a] = centre[0] + radius * cos;
            half[b] = centre[1] + radius * sin;
            half[along] = 0.5 * (at[along] + end[along]);
            self.make_near(half, 0.5 * extrude, speed, Beam::Off)?;
            return self.make_near(end, 0.5 * extrude, speed, Beam::Off);
        }
        let piece = 2.0 * acosf((1.0 - ARC_ERROR / radius).clamp(-1.0, 1.0));
        let pieces = ceilf(fabsf(sweep) / piece).clamp(4.0, 10_000.0) as u32;
        self.arc = Some(Arc {
            axes,
            centre,
            radius,
            from: angle,
            sweep,
            pieces,
            done: 0,
            start: at[along],
            end,
            extrude: extrude / pieces as f32,
            speed,
            beam: self.beam(),
        });
        Ok(())
    }

    fn go_on_round(&mut self) -> bool {
        let Some(mut arc) = self.arc else {
            return false;
        };
        if self.engine.is_full() && !self.is_beside() {
            return false;
        }
        arc.done += 1;
        let share = arc.done as f32 / arc.pieces as f32;
        let to = if arc.done == arc.pieces {
            arc.end
        } else {
            let (sin, cos) = sincosf(arc.from + arc.sweep * share);
            let [a, b, along] = arc.axes;
            let mut to = [0.0; 3];
            to[a] = arc.centre[0] + arc.radius * cos;
            to[b] = arc.centre[1] + arc.radius * sin;
            to[along] = arc.start + (arc.end[along] - arc.start) * share;
            to
        };
        self.arc = (arc.done < arc.pieces).then_some(arc);
        if let Err(trouble) = self.make_near(to, arc.extrude, arc.speed, arc.beam) {
            self.fail(trouble);
        }
        true
    }

    // ---- Fan and heat, in step with the head ----

    /// Lines are read well before the head gets there, so what is not a move
    /// waits until it does.
    fn change(&mut self, change: Change) {
        if self.is_reading() {
            // The nozzle, the bed and the part's fan are known. What it had everything else do
            // is found out like this.
            match change {
                Change::Extra(at, set) => self.extras.set(at.into(), set),
                Change::Heat(which, to) => {
                    match (0..EXTRUDERS).find(|i| self.nozzle_of(*i) == Some(which)) {
                        // They get warm when it is their turn.
                        Some(head) => {
                            if let Some(returning) = &mut self.returning {
                                returning.said[head] = to;
                            }
                        }
                        None if which != BED => {
                            let _ = self.heat(which, to);
                        }
                        None => {}
                    }
                }
                _ => {}
            }
            return;
        }
        if self.changes_waiting == CHANGES {
            // More in one line than there is room for: the oldest is a little early.
            self.next_change();
        }
        self.changes[self.changes_waiting] = (self.fed_from, change);
        self.changes_waiting += 1;
    }

    fn next_change(&mut self) {
        match self.changes[0].1 {
            Change::Fan(to) => self.fan = to,
            Change::Blow(on) => self.coolant = on,
            Change::Air(say) => self.climate.say(say),
            // Looked at when it was read.
            Change::Heat(which, to) => {
                let _ = self.heat(which, to);
            }
            Change::Extra(at, set) => {
                self.climate.by_hand(at.into());
                self.extras.set(at.into(), set);
            }
            Change::Drive(drive) => self.say_drive(drive),
        }
        self.changes.rotate_left(1);
        self.changes_waiting -= 1;
    }

    fn make_changes(&mut self) {
        while self.changes_waiting > 0 && (self.engine.mark() > self.changes[0].0 || self.rests()) {
            self.next_change();
        }
    }

    // ---- Going on after the power has gone ----

    /// Where the job is, if it could go on from there after a restart: a print, once
    /// something of it is on the bed. `None` also while it does something in between that is
    /// of no use to know, so the last one counts.
    ///
    /// What is on a belt cannot: the head would have to go through it to find its place.
    pub fn place(&self) -> Option<Place> {
        if self.state == State::Idle {
            return self.put;
        }
        let goes = matches!(
            self.state,
            State::Running | State::Pausing | State::Waiting(_) | State::Resuming | State::Errand
        );
        let wanted = |i: usize| match self.reheat[i] {
            0.0 => self.heaters[i].map_or(0.0, |heater| heater.target()),
            again => again,
        };
        let heat = [self.nozzle(), BED].map(wanted);
        let begun = self.laying > self.ahead(self.laying, &self.lines, 1);
        // Nobody can say how much of a job is done that goes round in circles.
        let can = self.job
            && goes
            && !self.looped
            && self.returning.is_none()
            && self.can_return()
            && begun
            && self.marks[0] > 0
            && heat[NOZZLE] >= self.profile.coldest;
        // What lies on the bed by the time that all is made which has been read.
        let (Some(made), true) = (self.laid, can) else {
            return None;
        };
        let (z, end) = (self.engine.position()[2], self.engine.end()[2]);
        let stands = self.cut.stands;
        let is_aside = matches!(self.state, State::Waiting(_))
            && self.aside.is_some()
            && (z > end + NEAR || stands.is_some());
        Some(Place {
            at: self.marks[0]
                .min(self.around.unwrap_or(self.len))
                .min(self.len),
            len: self.len,
            heat,
            head: self.train.extruder,
            heads: core::array::from_fn(|i| self.nozzle_of(i).map_or(0.0, wanted)),
            feeds: self.feeds[0].map(|feeds| Feeds {
                first: self.opened,
                ..feeds
            }),
            fan: self.fan,
            speed: self.speed,
            zero: self.zero_before,
            mesh: self.engine.mesh().map(|mesh| *mesh.bed()),
            made,
            z: z.min(end),
            raised: if is_aside { z - end } else { 0.0 },
            stands,
            left_out: self.bend.out(),
        })
    }

    fn can_return(&self) -> bool {
        // Where the head is without a switch nobody can say with a print in the way.
        self.tool == Kind::Printer
            && self.profile.belt.is_none()
            // Nor which way a bed was turned.
            && !self.turns_bed()
            && self.profile.by_hand() == [false; 3]
    }

    /// Goes back to where a job was when the power went, with what it had made still on the
    /// bed. The job has to be fed again, from its beginning.
    ///
    /// It reads the job up to there, warms the bed and then the nozzle, which may have
    /// stuck, and only then moves: up, and to the switches that it can get to. Where Z's is
    /// at the bed, a person shows it how high the print is ([`Reason::Height`]). Next to
    /// the print it fills the nozzle, and waits ([`Reason::Returned`]) until it is told to
    /// go on with [`Command::Resume`].
    pub fn return_to(&mut self, place: &Place) -> Result<(), Refusal> {
        if self.state != State::Idle || !self.engine.is_done() {
            return Err(Refusal::Busy);
        }
        self.take(Kind::Printer)?;
        self.is_measured(Command::Start(place.len))?;
        let can_be = |i: usize, to: f32| to == 0.0 || self.heaters[i].is_some_and(|h| h.can_be(to));
        let mut heads = place.heads.iter().enumerate();
        let hot = heads.all(|(i, to)| match self.nozzle_of(i) {
            Some(heater) => can_be(heater, *to),
            None => *to == 0.0,
        });
        let sound = self.can_return()
            && self
                .head(place.head.into())
                .is_some_and(|(_, coldest)| place.heat[NOZZLE] >= coldest)
            && place.feeds.is_none_or(|feeds| self.has_feeds(&feeds))
            && (1..=place.len).contains(&place.at)
            && (0.0..=1.0).contains(&place.fan)
            && (0.1..=3.0).contains(&place.speed)
            && place.stands.is_none_or(f32::is_finite)
            && place.zero.iter().all(|z| z.is_finite());
        if !sound {
            return Err(Refusal::CannotDo);
        }
        let nozzle = self.nozzle_of(place.head.into());
        let hot = hot && nozzle.is_none_or(|nozzle| can_be(nozzle, place.heat[NOZZLE]));
        if !(hot && can_be(BED, place.heat[BED])) {
            return Err(Refusal::TooHot);
        }
        // It may have been put aside meanwhile, and still know where it is.
        let put = self
            .put
            .filter(|put| put.at == place.at && self.homed[0] && self.homed[1]);
        if put.is_none() || self.homed != [true; 3] {
            // It was measured before the power went, and nothing since.
            self.unfollow();
            self.mesh = place.mesh.and_then(|bed| self.shape_bed(&bed, None).ok());
        }
        self.zero = place.zero;
        // That of the last job may have been another, and this one opens as if it were made.
        let opens = place.feeds.is_some_and(|feeds| feeds.opens);
        self.feeds[1] = place.feeds.map(|feeds| Feeds {
            opens: false,
            ..feeds
        });
        self.begin(place.len);
        if let Some(feeds) = &mut self.feeds[0] {
            feeds.opens = opens;
        }
        self.engine.set_mark(place.at);
        self.returning = Some(Returning {
            place: *place,
            step: Back::Read,
            parks: false,
            put: put.map(|put| put.raised),
            crashed: false,
            bare: self.is_bare(),
            end: [0.0; 3],
            laid: None,
            fed: 0.0,
            furthest: 0.0,
            said: [0.0; EXTRUDERS],
            riders: self.riders(),
        });
        self.has_homed([true; 3]);
        self.state = State::Returning;
        self.open();
        Ok(())
    }

    /// Takes the nozzle off a print that the power has cut short, if it is still at least
    /// `warm` °C and so has not stuck: the filament back, straight up, to the switches that it
    /// can get to, and next to the print, where it cools. Nothing gets warm for it. After that
    /// [`Self::return_to`] can go on from there.
    pub fn put_aside(&mut self, place: &Place, warm: f32) -> Result<(), Refusal> {
        if self.state != State::Idle || !self.engine.is_done() {
            return Err(Refusal::Busy);
        }
        self.take(Kind::Printer)?;
        self.is_measured(Command::Start(place.len))?;
        self.has_boards(Command::Start(place.len))?;
        let [low, high] = place.made;
        let sound = place.z.is_finite() && low.iter().chain(&high).all(|v| v.is_finite());
        if !self.can_return() || place.raised != 0.0 || !sound {
            return Err(Refusal::CannotDo);
        }
        self.activate(place.head).map_err(|_| Refusal::CannotDo)?;
        // Less would tear at the print, whatever somebody wants.
        let colder = place.heat[NOZZLE] - warm.max(self.profile.coldest);
        // Another nozzle may be as low as that one. If it was too cold for its filament before, it
        // cannot have stuck.
        let is_warm = |(i, to): (usize, &f32)| {
            let Some((heater, coldest)) = self.head(i).filter(|(_, coldest)| to >= coldest) else {
                return i != usize::from(place.head);
            };
            let least = (to - colder).max(coldest);
            self.heaters[heater].is_some_and(|h| h.now() >= least)
        };
        if !place.heads.iter().enumerate().all(is_warm) {
            return Err(Refusal::Cold);
        }
        let up = self.goes_up(place);
        if !self.is_delta() && place.z + up < high[2] + NEAR {
            return Err(Refusal::OutOfBounds);
        }
        self.unfollow();
        self.mesh = place.mesh.and_then(|bed| self.shape_bed(&bed, None).ok());
        self.laid = Some(place.made);
        self.returning = Some(Returning {
            place: *place,
            step: Back::Grip,
            parks: true,
            put: None,
            crashed: false,
            bare: false,
            end: [0.0; 3],
            laid: None,
            fed: 0.0,
            furthest: 0.0,
            said: [0.0; EXTRUDERS],
            riders: self.riders(),
        });
        self.since = self.now;
        self.state = State::Returning;
        Ok(())
    }

    /// How far up the head has to go to be over all that is on the bed.
    fn goes_up(&self, place: &Place) -> f32 {
        let up = (place.made[1][2] - place.z).max(0.0) + self.profile.lift;
        up.min(self.profile.engine.limits.max[2] - place.z)
    }

    /// The filament goes back, wherever the head is.
    fn pull_here(&mut self, by: f32) {
        let _ = self.engine.push_anywhere(Move {
            to: self.engine.end(),
            extrude: -by,
            speed: PULL_SPEED,
            mark: self.engine.mark(),
            beam: Beam::Off,
        });
        self.engine.go();
    }

    /// Puts the head aside. It hurries, as the nozzle gets colder all the while.
    fn park_on(&mut self, mut now: Returning) -> bool {
        if !self.engine.is_still() {
            return false;
        }
        let place = now.place;
        now.step = match now.step {
            Back::Crash => match self.is_loose() {
                None => return false,
                Some(z) => {
                    now.place.z = z;
                    if !now.bare {
                        self.pull_here(self.profile.retract);
                    }
                    Back::Pull
                }
            },
            Back::Grip => {
                if self.now.wrapping_sub(self.since) < GRIPS {
                    return false;
                }
                self.pull_here(self.profile.retract);
                Back::Pull
            }
            Back::Pull if !self.is_delta() => {
                let [x, y, _] = self.engine.end();
                self.engine.set_position([x, y, place.z]);
                self.move_up(place.z + NEAR, 2.0);
                self.move_up(place.z + self.goes_up(&place), 10.0);
                match now.bare {
                    true => Back::Bare,
                    false => Back::Up,
                }
            }
            Back::Bare => {
                self.state = State::Waiting(Reason::Nozzle);
                self.since = self.now;
                return false;
            }
            // A delta goes straight up to its switches all by itself.
            Back::Pull | Back::Up => {
                self.returning = Some(Returning {
                    step: Back::Home,
                    ..now
                });
                let z = self.is_delta() || self.profile.home[2].at_max;
                self.home([true, true, z], false);
                return true;
            }
            Back::Home => {
                let [x, y, z] = self.engine.end();
                let z = match self.is_delta() {
                    true => place.made[1][2] + self.profile.lift,
                    false => z,
                };
                if let Some(side) = self.beside([x, y, z]) {
                    let _ = self.push_quietly(side, 100.0);
                    self.engine.go();
                }
                Back::Beside
            }
            _ => {
                self.put = Some(Place {
                    raised: self.goes_up(&place),
                    stands: None,
                    ..place
                });
                self.returning = None;
                self.state = State::Idle;
                self.since = self.now;
                return now.crashed && self.reads_again(&place, now.bare);
            }
        };
        self.returning = Some(now);
        true
    }

    /// Whether a job is only read, to know where it was.
    fn is_reading(&self) -> bool {
        self.returning.is_some_and(|r| r.step == Back::Read)
    }

    /// Where the job has the head after all that has been read.
    fn end(&self) -> [f32; 3] {
        match &self.returning {
            Some(returning) if returning.step == Back::Read => returning.end,
            _ if self.is_beside() => self.engine.held_at(),
            _ => self.engine.end(),
        }
    }

    /// The same, as exactly as the job said it.
    fn exact_end(&self) -> [f64; 3] {
        if self.is_beside() {
            return self.engine.held_at().map(f64::from);
        }
        match self.is_reading() {
            true => self.end().map(f64::from),
            false => self.engine.exact_end(),
        }
    }

    /// Where the job is after all that has been read, as it says that itself: what is left out
    /// of it, and axes that are not square, make that another place than the machine's.
    fn said_end(&self) -> [f64; 3] {
        self.bend.said(self.exact_end())
    }

    /// Where these axes were after they homed.
    fn has_homed(&mut self, axes: [bool; 3]) {
        let rest = self.profile.home.map(|home| match home.at_max {
            true => home.at - home.back_off,
            false => home.at + home.back_off,
        });
        let Some(returning) = &mut self.returning else {
            return;
        };
        let kinematics = &self.profile.engine.machine.kinematics;
        if kinematics.hangs().is_some() {
            returning.end = kinematics.head(rest).unwrap_or(returning.end);
            return;
        }
        for i in (0..3).filter(|&i| axes[i]) {
            returning.end[i] = rest[i];
        }
        self.has_ridden_home(axes);
    }

    /// A move that was made before the power went.
    fn was_there(&mut self, to: [f32; 3], extrude: f32) {
        let Some(returning) = &mut self.returning else {
            return;
        };
        if extrude > 0.0 && to[..2] != returning.end[..2] {
            returning.laid = Some(to);
        }
        returning.end = to;
        returning.fed += f64::from(extrude);
        returning.furthest = returning.furthest.max(returning.fed);
        let back = (returning.furthest - returning.fed) as f32;
        if back <= PULLS {
            self.pull = self.pull.max(back);
        }
    }

    /// Leaves out what somebody has left out by now, before the power went.
    fn leave_out_again(&mut self) {
        let Some(returning) = &self.returning else {
            return;
        };
        let now = self.fed_from;
        for (object, at) in returning.place.left_out.into_iter().flatten() {
            if at <= now {
                let machine = self.exact_end();
                self.bend.leave_out(object, at, machine);
            }
        }
    }

    /// Reads a few more lines of what is done. Whether there is more to do at once.
    fn read_on(&mut self, to: u32) -> bool {
        let mut lines = 0;
        while self.fed_from < to || self.script.is_on || self.ends.is_some() {
            if let Some(more) = self.script_on() {
                lines += 1;
                if !more || self.state != State::Returning || lines == 8 {
                    return more;
                }
                continue;
            }
            if self.fed_from == self.fed_to {
                return false;
            }
            if self.line_len == 0 {
                self.leave_out_again();
            }
            let byte = self.fed[self.fed_from as usize % FED];
            self.fed_from += 1;
            if byte != b'\n' {
                if self.line_len < LINE {
                    self.line[self.line_len] = byte;
                    self.line_len += 1;
                }
                continue;
            }
            self.read_line();
            lines += 1;
            if self.state != State::Returning || lines == 8 {
                return true;
            }
        }
        if self.line_len > 0 {
            self.read_line();
        }
        true
    }

    fn return_on(&mut self) -> bool {
        let Some(mut now) = self.returning else {
            self.state = State::Idle;
            return false;
        };
        if now.parks {
            return self.park_on(now);
        }
        if now.step == Back::Read {
            let more = self.read_on(now.place.at);
            let is_through = self.fed_from >= now.place.at && !self.script.is_on;
            if !is_through || self.ends.is_some() || self.state != State::Returning {
                return more;
            }
            now = self.returning.unwrap_or(now);
            self.used_before = self.engine.position()[E] - now.fed as f32;
            (self.speed, self.fan) = (now.place.speed, 0.0);
            // If the power went while another print head took over, this one may have been told to
            // cool already.
            let head = usize::from(self.train.extruder);
            let was = now.place.heads[head];
            now.place.heat[NOZZLE] = match was >= self.profile.coldest {
                true => was,
                false => now.said[head],
            };
            now.place.heads[head] = now.place.heat[NOZZLE];
            if now.place.heat[NOZZLE] < self.profile.coldest {
                self.fail(Trouble::CannotDo);
                return true;
            }
            now.riders = self.stand_as_they_are(now.riders);
            self.own_stand();
            let _ = self.heat(BED, now.place.heat[BED]);
            now.step = Back::Bed;
            self.returning = Some(now);
            return true;
        }
        if let (Some(Hold::Moves(then)), true) = (self.hold, self.engine.is_still()) {
            // The carriages, one after the other.
            self.hold = None;
            self.then(then);
            return true;
        }
        // It is known how high the head is even if the first line of the print was not done.
        let laid = now.laid.or(now.place.stands.map(|_| now.end));
        let (Some(laid), true) = (laid, self.engine.is_still()) else {
            if laid.is_none() {
                // There is nothing to go on with.
                self.fail(Trouble::CannotDo);
            }
            return false;
        };
        if now.step == Back::Take {
            return self.take_nozzle();
        }
        let warm = |which: usize| self.heaters[which].is_none_or(|h| h.is_ready());
        let all_warm = || (0..EXTRUDERS).filter_map(|i| self.nozzle_of(i)).all(warm);
        // Over everything that is there, also what was made before.
        let top = self.laid.map_or(laid[2], |all| all[1][2].max(laid[2]));
        let highest = self.profile.engine.limits.max[2];
        now.step = match now.step {
            Back::Crash | Back::Read | Back::Bed => {
                if !warm(BED) {
                    return false;
                }
                // It has not stuck to anything if it is still hot.
                let less = if now.crashed { 0.0 } else { LETS_GO };
                let heads = now.place.heads.into_iter().enumerate();
                for (i, print) in heads.filter(|_| !now.bare) {
                    if let Some((heater, coldest)) = self.head(i) {
                        // What was that cold does not stick, and holds nothing.
                        let to = match print >= coldest {
                            true => (print - less).max(coldest + SURELY).min(print),
                            false => print,
                        };
                        let _ = self.heat(heater, to);
                    }
                }
                Back::Free
            }
            Back::Free => {
                if !all_warm() {
                    return false;
                }
                if now.place.stands.is_some() && now.put.is_none() {
                    // The filament is back already, and it has not stuck.
                    let back = (now.furthest - now.fed) as f32;
                    let back = if back <= PULLS { back } else { 0.0 };
                    self.back = [self.pulls().max(back), back];
                    self.since = self.now;
                    now.step = Back::Grip;
                    self.returning = Some(now);
                    return true;
                }
                if let Some(raised) = now.put {
                    // It has let go already, with the filament back. All that is left is to
                    // find out how high the print is, if that is not known.
                    let back = (now.furthest - now.fed) as f32;
                    let back = if back <= PULLS { back } else { 0.0 };
                    self.back = [back + self.profile.retract, back];
                    if self.homed != [true; 3] {
                        let [x, y, _] = self.engine.end();
                        self.engine.set_position([x, y, laid[2] + raised]);
                    }
                    now.step = Back::Home;
                    self.returning = Some(now);
                    return true;
                }
                self.since = self.now;
                Back::Grip
            }
            Back::Grip => {
                if self.now.wrapping_sub(self.since) < GRIPS {
                    return false;
                }
                let up = (top + self.profile.lift).min(highest);
                if !self.is_delta() && up < laid[2] + 1.5 * NEAR {
                    self.fail(Trouble::OutOfBounds);
                    return true;
                }
                // First of all the filament goes back as far as in a pause, so that nothing
                // drips on the print until the nozzle is beside it.
                if now.place.stands.is_some() {
                    now.step = Back::Pull;
                    self.returning = Some(now);
                    return true;
                }
                let back = (now.furthest - now.fed) as f32;
                self.back = [if back <= PULLS { back } else { 0.0 }; 2];
                let pull = self.pulls();
                let by = pull - self.back[0];
                if by > 0.0 && self.is_warm() {
                    self.back[0] = pull;
                    self.pull_here(by);
                }
                Back::Pull
            }
            Back::Pull => {
                if self.is_delta() {
                    // That goes straight up all by itself.
                    self.returning = Some(Returning {
                        step: Back::Home,
                        ..now
                    });
                    self.home([true; 3], false);
                    return true;
                }
                let up = (top + self.profile.lift).min(highest);
                // Wherever it stopped, it was no lower than what it had laid down.
                let [x, y, _] = self.engine.end();
                let from = now.place.stands.unwrap_or(laid[2]);
                self.engine.set_position([x, y, from]);
                self.move_up(from + NEAR, 2.0);
                self.move_up(up, 10.0);
                Back::Up
            }
            Back::Up => {
                self.returning = Some(Returning {
                    step: Back::Home,
                    ..now
                });
                self.home([true, true, self.profile.home[2].at_max], false);
                return true;
            }
            Back::Home => {
                if now.place.stands.is_some() {
                    // Nobody has to show it how high the print is.
                    self.homed[2] = true;
                    self.follow_as_before();
                }
                if let Err(trouble) = self.ride_back(&now.riders) {
                    self.fail(trouble);
                    return true;
                }
                match self.names.has(TAKES) {
                    true => Back::Take,
                    false => Back::Ride,
                }
            }
            Back::Take | Back::Bare => return false,
            Back::Ride if self.homed == [true; 3] => Back::Beside,
            Back::Ride => {
                // A nozzle that was only taken now is cold.
                if !all_warm() {
                    return false;
                }
                let up = self.engine.end()[2];
                let _ = self.push_quietly([laid[0], laid[1], up], 100.0);
                self.move_up(laid[2] + NEAR, 10.0);
                Back::Height
            }
            Back::Height => {
                self.reason = Reason::Height;
                self.state = State::Waiting(self.reason);
                self.since = self.now;
                return false;
            }
            Back::Beside => {
                // It may have stuck again meanwhile.
                if !all_warm() {
                    return false;
                }
                let [x, y, _] = self.engine.end();
                self.engine.hold_elsewhere(now.end);
                self.aside = Some(now.end);
                let up = [1.0, 0.5, 0.2, 0.0]
                    .map(|share| (top.max(now.end[2]) + share * self.profile.lift).min(highest))
                    .into_iter()
                    .find(|z| {
                        self.engine.reaches([x, y, *z])
                            && self.engine.reaches([now.end[0], now.end[1], *z])
                    })
                    .unwrap_or(highest);
                self.step_aside([x, y, up], 0.0, 25.0);
                let side = self.beside([now.end[0], now.end[1], up]);
                if let Some(side) = side {
                    self.step_aside(side, 0.0, 150.0);
                }
                for (i, to) in now.place.heads.into_iter().enumerate() {
                    if let Some(heater) = self.nozzle_of(i) {
                        let _ = self.heat(heater, to);
                    }
                }
                // Over the print is no place for it to drip.
                if side.is_some() {
                    Back::Fill
                } else {
                    Back::Filled
                }
            }
            Back::Fill => {
                if !self.is_hot() {
                    return false;
                }
                let back = core::mem::take(&mut self.back[0]);
                let fills = if now.crashed { 0.0 } else { FILLS.0 };
                self.step_aside(self.engine.held_at(), back + fills, FILLS.1);
                Back::Filled
            }
            Back::Filled => {
                if !self.is_hot() {
                    return false;
                }
                self.pull_back();
                self.fan = now.place.fan;
                self.marks = [now.place.at; 2];
                self.returning = None;
                self.reason = match now.crashed {
                    true => Reason::Crashed,
                    false => Reason::Returned,
                };
                self.crashes.goes_on = match now.crashed {
                    true => self.crashes.count < crash::CRASHES_MOST,
                    // Nothing is left to be seen to.
                    false => now.place.stands.is_some(),
                };
                // It waits once the filament is back.
                (self.parked, self.state) = (true, State::Pausing);
                return true;
            }
        };
        self.returning = Some(now);
        true
    }

    /// Whether there is no nozzle in the head, as far as that says so.
    fn is_bare(&self) -> bool {
        let says = self.profile.more.nozzle;
        says.is_some_and(|which| self.buttons >> which & 1 == 0)
    }

    /// Runs [`TAKES`], like something that is typed, and with X and Y where they are at home.
    fn take_nozzle(&mut self) -> bool {
        if !self.engine.is_done() {
            return false;
        }
        self.kept = Some(Kept {
            reason: Reason::Nozzle,
            modes: self.modes,
            zero: self.zero,
            pace: self.engine.pace(),
            ends: self.ends.take(),
        });
        (self.modes.relative, self.modes.relative_e) = (false, false);
        (self.modes.inches, self.modes.motion) = (false, 0);
        self.before = self.stands_now();
        (self.failed, self.takes) = (false, true);
        self.state = State::Errand;
        (self.calling, self.called) = (true, 0);
        self.call(TAKES);
        true
    }

    /// A move that lays nothing down and is no part of the job.
    fn push_quietly(&mut self, to: [f32; 3], speed: f32) -> Result<(), Refused> {
        self.engine.push_anywhere(Move {
            to,
            extrude: 0.0,
            speed,
            mark: self.engine.mark(),
            beam: Beam::Off,
        })
    }

    /// Heats again what went off as the machine waited for long.
    fn warm_again(&mut self) {
        self.bed_rests = 0.0;
        for which in 0..HEATERS {
            let to = core::mem::take(&mut self.reheat[which]);
            if to > 0.0 {
                let _ = self.heat(which, to);
            }
        }
    }

    /// Takes the nozzle a little up or down over the print.
    fn trim_over_print(&mut self, by: f32) -> Result<(), Refusal> {
        let laid = self.returning.and_then(|r| r.laid);
        let laid = laid.ok_or(Refusal::Nothing)?;
        if !self.engine.is_done() {
            return Err(Refusal::Busy);
        }
        self.since = self.now;
        self.warm_again();
        // It may have stuck.
        if !self.is_warm() {
            return Err(Refusal::Cold);
        }
        if by.is_nan() || fabsf(by) > 1.0 {
            return Err(Refusal::CannotDo);
        }
        let to = self.engine.end()[2] + by;
        // It may have been held up when the power went, and so be that much higher than it
        // thinks.
        let held = self.returning.map_or(0.0, |r| r.place.raised);
        let lowest = laid[2] - self.profile.lift - held - BELOW;
        if !(lowest..=self.profile.engine.limits.max[2]).contains(&to) {
            return Err(Refusal::OutOfBounds);
        }
        self.move_up(to, 2.0);
        Ok(())
    }

    /// The nozzle touches a sheet on what was laid down last, so it is known how high it is.
    fn touches(&mut self, sheet: f32) -> Result<(), Refusal> {
        if self.state != State::Waiting(Reason::Height) {
            return Err(Refusal::Nothing);
        }
        if !self.engine.is_done() {
            return Err(Refusal::Busy);
        }
        if !(0.0..=1.0).contains(&sheet) {
            return Err(Refusal::CannotDo);
        }
        let Some(returning) = &mut self.returning else {
            return Err(Refusal::Nothing);
        };
        let laid = returning.laid.ok_or(Refusal::Nothing)?;
        returning.step = Back::Beside;
        if let Some(mesh) = self.mesh.take() {
            self.engine.set_mesh(Some(mesh));
        }
        let [x, y, _] = self.engine.end();
        self.engine.set_position([x, y, laid[2] + sheet]);
        self.homed[2] = true;
        self.warm_again();
        self.state = State::Returning;
        Ok(())
    }

    // ---- Homing and probing ----

    fn home(&mut self, mut axes: [bool; 3], job: bool) {
        self.as_a_whole();
        let mut step = HomeStep::Next;
        if let Some(hangs) = self.profile.engine.machine.kinematics.hangs() {
            axes = self.home_with(axes);
            if (0..3).any(|i| hangs[i] && axes[i]) {
                step = HomeStep::Together;
            }
        } else if self.profile.hop[0] > 0.0
            && !self.profile.by_hand()[self.profile.up()]
            && !core::mem::take(&mut self.stays_low)
        {
            step = HomeStep::Hop;
        }
        let z = axes[2];
        for (axis, known) in axes.iter_mut().zip(self.profile.known()) {
            // A belt begins wherever it is, and what does not move is there.
            *axis &= !known;
        }
        if self.turns_bed() {
            // Only how far out it is says anything. Which way that is counts from where it is then.
            axes = [axes[0] || axes[1], false, axes[2]];
        }
        for (axis, by_hand) in axes.iter_mut().zip(self.profile.by_hand()) {
            *axis &= !by_hand;
        }
        self.lifts_anew = axes[2];
        self.prepared = false;
        self.homing = Some(Homing {
            axes,
            z,
            axis: 0,
            step,
            group: 0,
            riders: 0,
            turned: None,
            back: None,
            job,
            here: job && self.script.is_on && self.names.overrides,
        });
        self.state = State::Homing;
    }

    /// All axes that home if those are told to: of those that hang from each other all or none.
    fn home_with(&self, axes: [bool; 3]) -> [bool; 3] {
        let hangs = self.profile.engine.machine.kinematics.hangs();
        let hangs = hangs.unwrap_or([false; 3]);
        match axes == [false; 3] || (0..3).any(|i| hangs[i] && axes[i]) {
            true => [0, 1, 2].map(|i| axes[i] || axes == [false; 3] || hangs[i]),
            false => axes,
        }
    }

    fn is_delta(&self) -> bool {
        self.profile.engine.machine.kinematics.hangs().is_some()
    }

    /// Whether each motor by itself is another matter than X, Y and Z.
    fn is_curved(&self) -> bool {
        self.profile.engine.machine.kinematics.is_curved()
    }

    /// Whether the head only goes in and out, and the bed turns.
    fn turns_bed(&self) -> bool {
        matches!(self.profile.engine.machine.kinematics, Kinematics::Polar(_))
    }

    /// From here on X, Y and Z are a delta's carriages, until all of it has homed.
    /// The machine rests.
    fn part(&mut self) {
        let hangs = self.profile.engine.machine.kinematics.hangs();
        let hangs = hangs.unwrap_or([true; 3]);
        self.homed = [0, 1, 2].map(|i| self.homed[i] && !hangs[i]);
        if !self.apart {
            self.unfollow();
            let [a, b, c, _] = self.engine.motors();
            self.engine.set_apart(true);
            self.engine.set_position([a, b, c]);
            self.apart = true;
        }
    }

    /// X, Y and Z are those of the head again, on a machine that does not hang from its carriages:
    /// where it is is said afterwards. The machine rests.
    fn as_a_whole(&mut self) {
        if self.apart && !self.is_delta() {
            self.engine.set_apart(false);
            self.apart = false;
            // How high it is a bed that turns has nothing to do with.
            let z = if self.turns_bed() {
                self.engine.end()[2]
            } else {
                0.0
            };
            let x = if self.turns_bed() { 1.0 } else { 0.0 };
            self.engine.set_position([x, 0.0, z]);
        }
    }

    /// Where the bed was measured last, how high it is there, by Y and then by X, and another number each time that this
    /// is something new.
    pub fn bed_measured(&self) -> Option<(u16, Bed, &[f32])> {
        let mesh = self.engine.mesh().or(self.mesh.as_ref())?;
        let heights = self.heights.get(..mesh.bed().places())?;
        Some((self.meshed, *mesh.bed(), heights))
    }

    /// Room for how high it was, for what a [`Place`] says of it: to be filled before [`Self::return_to`] and
    /// [`Self::put_aside`].
    pub fn bed_heights(&mut self) -> &mut [f32] {
        &mut self.heights
    }

    /// Makes something of what was measured, for the engine to follow. It must not follow anything now.
    fn shape_bed(&mut self, bed: &Bed, zero: Option<[f32; 2]>) -> Result<Mesh, Trouble> {
        let count = bed.count.map(usize::from);
        let places = self.heights.get_mut(..bed.places());
        if !places.is_some_and(|heights| spots::fill(heights, count)) {
            return Err(Trouble::Uneven);
        }
        let shaped = self.engine.shape_bed(bed, zero, &mut self.heights);
        let mesh = shaped.map_err(|crooked| match crooked {
            Crooked::Nonsense => Trouble::Uneven,
            Crooked::Fades | Crooked::Target => Trouble::Fades,
        })?;
        self.meshed = self.meshed.wrapping_add(1);
        Ok(mesh)
    }

    /// `BED_MESH_OFFSET`. The machine rests.
    fn shift_mesh(&mut self, by: [Option<f32>; 3]) {
        self.shifted = by != [Some(0.0); 3];
        let follows = self.engine.mesh().is_some();
        self.unfollow();
        if let Some(mesh) = &mut self.mesh {
            mesh.shift(by);
        }
        if let Some(mesh) = self.mesh.take_if(|_| follows) {
            self.engine.set_mesh(Some(mesh));
        }
    }

    /// Goes there as it would without a job: [`Then::Go`]. The machine rests.
    fn go_by_hand(&mut self, by: [Option<f32>; 3], speed: f32) -> Result<(), Trouble> {
        let limits = self.profile.engine.limits;
        for (i, _) in by.iter().enumerate().filter(|(_, to)| to.is_some()) {
            if !self.homed[i] || self.apart {
                return Err(Trouble::NotHomed);
            }
        }
        let follows = self.engine.mesh().is_some();
        self.unfollow();
        self.hold = Some(Hold::Moves(Then::Gone(follows)));
        let end = self.engine.end();
        let to = [0, 1, 2].map(|i| by[i].unwrap_or(end[i]));
        // Down to where the nozzle touches the bed, wherever that is, as in the app.
        let mut inside = to;
        let up = self.profile.up();
        if to[up] < limits.min[up] && to[up] >= limits.min[up] - BELOW {
            inside[up] = limits.min[up];
        }
        if !self.engine.reaches(inside) {
            return Err(Trouble::OutOfBounds);
        }
        let there = self.engine.push_anywhere(Move {
            to,
            extrude: 0.0,
            speed,
            beam: Beam::Off,
            mark: self.engine.mark(),
        });
        self.engine.go();
        there.map_err(|_| Trouble::OutOfBounds)
    }

    /// Goes on without regard to the bed being uneven, and remembers it. The machine
    /// rests.
    fn unfollow(&mut self) {
        if let Some(mesh) = self.engine.mesh() {
            self.mesh = Some(*mesh);
            self.engine.set_mesh(None);
        }
    }

    /// What is on a belt begins at zero, wherever that is: it has no end.
    fn belt_starts_here(&mut self) {
        if self.profile.belt.is_some() {
            let [x, y, _] = self.engine.end();
            self.engine.set_position([x, y, 0.0]);
            self.zero[2] = 0.0;
        }
    }

    /// Moves Z to a height, inside the machine or not, or Y over a belt.
    fn move_up(&mut self, height: f32, speed: f32) {
        let mut to = self.engine.end();
        to[self.profile.up()] = height;
        let _ = self.engine.push_anywhere(Move {
            to,
            extrude: 0.0,
            speed,
            beam: Beam::Off,
            mark: self.engine.mark(),
        });
        self.engine.go();
    }

    /// Has the probe's pin go out or in. Whether it is there: always, if it has none.
    fn set_pin(&mut self, out: bool) -> bool {
        if let Some(each) = self
            .profile
            .more
            .prepares
            .filter(|_| self.tool != Kind::Mill)
        {
            // Once for all, it stays ready until the end.
            return !out && !each || self.prepare(out);
        }
        if !self.profile.probe.is_some_and(|probe| probe.pin) {
            return true;
        }
        let (now, pressed) = (self.now, self.probe_says());
        match self.pin.as_mut().map(|pin| pin.wants(now, out, pressed)) {
            None | Some(pin::Is::There) => true,
            Some(pin::Is::Coming) => false,
            Some(pin::Is::Broken) => {
                self.pin_fails = true;
                false
            }
        }
    }

    fn pin_goes_in(&mut self) {
        if let Some(pin) = &mut self.pin {
            pin.goes_in(self.now);
        }
    }

    /// Whether the probe says that something pushes it.
    fn probe_says(&self) -> bool {
        match self.profile.probe {
            Some(probe) if probe.homes => self.is_pressed(self.profile.up(), Feels::Switch),
            _ => self.felt,
        }
    }

    /// Has the probe's own lines gone through: those that come before it feels something, or
    /// those after. Whether that is done.
    fn prepare(&mut self, out: bool) -> bool {
        if self.profile.more.prepares.is_none() || self.prepared == out {
            return true;
        }
        let left = self.script.left();
        self.within = Some((out, self.engine.end(), left.is_some()));
        // What a macro has said that is not read yet comes back after that.
        let digits = left.unwrap_or(0);
        let mut line = *b"PROBE_PREPARE OUT=0 INSIDE=0 LEFT=0000";
        line[18] += u8::from(out);
        line[27] += u8::from(left.is_some());
        for (i, power) in [1000, 100, 10, 1].into_iter().enumerate() {
            line[34 + i] += (digits / power % 10) as u8;
        }
        self.call(&line);
        false
    }

    /// They are.
    fn is_prepared(&mut self) -> Result<(), Trouble> {
        let Some((out, from, inside)) = self.within else {
            return Err(Trouble::Unreadable);
        };
        // It would feel another place than it should.
        if (0..3).any(|i| fabsf(self.engine.end()[i] - from[i]) > 0.01) {
            return Err(Trouble::CannotDo);
        }
        (self.within, self.prepared) = (None, out);
        if !inside {
            self.script.forget();
        }
        Ok(())
    }

    /// Everything has homed: goes on with the job, or rests.
    fn homed_all(&mut self, job: bool) {
        self.homing = None;
        let z = core::mem::take(&mut self.lifts_anew);
        if z {
            self.swells.homed();
            self.bend.set_lifts(0.0);
        }
        let kinematics = &self.profile.engine.machine.kinematics;
        let hangs = kinematics.hangs().unwrap_or([false; 3]);
        if self.apart
            && (0..3).all(|i| self.homed[i] || !hangs[i])
            && let Some(head) = kinematics.head(self.engine.end())
        {
            self.engine.set_apart(false);
            self.engine.set_position(head);
            self.apart = false;
        }
        if self.homed == [true; 3]
            && self.follows_bed()
            && self.engine.mesh().is_none()
            && let Some(mesh) = self.mesh.take()
        {
            self.engine.set_mesh(Some(mesh));
        }
        if z && job && self.job && self.returning.is_none() && self.look_for_sheet() {
            return;
        }
        self.homed_on(job);
    }

    /// The nozzle goes down where there is only a hole without a sheet, if there is such a place.
    fn look_for_sheet(&mut self) -> bool {
        let how = self.profile.probe.map(|probe| How::usual(probe.samples));
        let (Some(at), Some(how), [true, true, true]) = (self.profile.more.sheet, how, self.homed)
        else {
            return false;
        };
        self.feel(Purpose::Sheet(at), how, true)
    }

    /// To where the way to that place is free, if not from everywhere.
    fn by_the_sheet(&mut self, across: f32) {
        if let Some([x, y]) = self.profile.more.sheet_from {
            let [.., z] = self.engine.end();
            let _ = self.push([x, y, z], 0.0, across, Beam::Off);
        }
    }

    /// The job goes on after homing.
    fn homed_on(&mut self, job: bool) {
        // Once after it is switched on, before the first thing is made.
        let measured = self.engine.mesh().is_some() || self.homed != [true; 3];
        let wants = job && self.job && !measured && self.follows_bed();
        let wants = wants && self.returning.is_none();
        if wants && self.can_measure() && self.will_measure() {
            self.measures = true;
        } else if wants && self.level(true) {
            return;
        }
        self.go_on(job);
    }

    fn go_on(&mut self, job: bool) {
        self.bend.moved();
        self.since = self.now;
        self.state = if job {
            match self.job && self.returning.is_none() {
                true => State::Running,
                false => State::Errand,
            }
        } else if self.returning.is_some() {
            State::Returning
        } else if self.job {
            State::Waiting(self.reason)
        } else {
            State::Idle
        };
    }

    /// The head is here, somebody says: `SET_KINEMATIC_POSITION`. The machine rests.
    fn stands_at(&mut self, at: [Option<f32>; 3], homed: [Option<bool>; 3]) {
        let mut end = self.engine.end();
        if self.apart {
            // Of a delta it takes all three to know where any of it is.
            if self.is_delta() && homed != [Some(true); 3] {
                return;
            }
            self.engine.set_apart(false);
            (self.apart, end) = (false, [0.0; 3]);
        }
        for i in 0..3 {
            end[i] = at[i].unwrap_or(end[i]);
            self.homed[i] = homed[i].unwrap_or(self.homed[i]);
        }
        if self.is_delta() && self.homed != [true; 3] {
            self.part();
            return;
        }
        self.engine.set_position(end);
        self.bend.moved();
    }

    /// Goes on with one motor by itself. The machine rests.
    fn force_on(&mut self) {
        let Some(mut now) = self.force else { return };
        let line = self.line_of(now.motor);
        let towers = self.is_curved() && line < 3 && !self.apart;
        if let Some(own) = self.own_line(now.motor) {
            return self.force_own(own, now);
        }
        if now.moves {
            self.driven = self.all_together();
            if towers {
                self.engine.set_apart(false);
            }
            self.engine.set_position(now.from);
            if let Some(mesh) = self.mesh.take().filter(|_| now.follows) {
                self.engine.set_mesh(Some(mesh));
            }
            let pace = self.engine.pace();
            self.engine.set_pace(Pace {
                accel: now.paces,
                ..pace
            });
            now.moves = false;
            self.force = (now.left > 0).then_some(now);
            if now.left > 0 {
                self.hold = Some(self.waits(BUZZ.3[usize::from(now.left.is_multiple_of(2))]));
                self.force = Some(Force {
                    by: -now.by,
                    left: now.left - 1,
                    ..now
                });
            }
            return;
        }
        now.follows = self.engine.mesh().is_some();
        self.unfollow();
        if line > E {
            // Those hold still while the first ones go by themselves.
            self.as_a_whole();
        }
        self.drive_only(line, 1 << now.motor);
        if line != E && self.profile.engine.machine.more.iter().any(Option::is_some) {
            // Others that go by the same axes are not in the first lines.
            let feeds = self.line_mask(E) | self.own_mask();
            self.driven.on = self.driven.on & feeds | 1 << now.motor;
        }
        now.from = self.engine.end();
        let mut to = now.from;
        if towers {
            let [a, b, c, _] = self.engine.motors();
            self.engine.set_apart(true);
            to = [a, b, c];
            self.engine.set_position(to);
        }
        let (mut extrude, mut speed) = (0.0, now.speed);
        if line == E {
            extrude = now.by;
        } else if towers {
            to[line] += now.by;
        } else {
            // One by itself may move the head along two axes at once.
            let machine = &self.profile.engine.machine;
            let own = line.checked_sub(AXES).and_then(|more| machine.more[more]);
            let goes = match own.map(|line| line.goes) {
                None | Some(Goes::Alone) => machine.kinematics.alone(line),
                // The others are let go of, so any way that takes it as far is right.
                Some(Goes::By(share)) => {
                    let by = share.of();
                    let square: f32 = by.iter().map(|by| by * by).sum();
                    by.map(|by| if square > 0.0 { by / square } else { 0.0 })
                }
                // Straight away from its winch.
                Some(Goes::Cable(anchor)) => {
                    let out = [0, 1, 2].map(|i| now.from[i] - anchor[i]);
                    let far = sqrtf(out.iter().map(|out| out * out).sum());
                    out.map(|out| out / far.max(1.0))
                }
            };
            for (to, goes) in to.iter_mut().zip(goes) {
                *to += goes * now.by;
            }
            speed *= libm::sqrtf(goes.iter().map(|goes| goes * goes).sum());
        }
        let pace = self.engine.pace();
        now.paces = pace.accel;
        if now.accel > 0.0 {
            self.engine.set_pace(Pace {
                accel: now.accel,
                ..pace
            });
        }
        let pushed = self.engine.push_anywhere(Move {
            to,
            extrude,
            speed,
            beam: Beam::Off,
            mark: self.engine.mark(),
        });
        now.moves = true;
        self.force = Some(now);
        self.loose = false;
        self.hold = Some(Hold::Moves(Then::Nothing));
        if pushed.is_err() {
            self.fail(Trouble::CannotDo);
        }
    }

    /// The same for a motor that has a line of its own.
    fn force_own(&mut self, line: usize, mut now: Force) {
        if now.moves {
            // Nobody takes any notice.
            self.engine.set_alone(line, now.from[0]);
            now.moves = false;
            self.force = (now.left > 0).then_some(Force {
                by: -now.by,
                left: now.left.saturating_sub(1),
                ..now
            });
            if now.left > 0 {
                self.hold = Some(self.waits(BUZZ.3[usize::from(now.left.is_multiple_of(2))]));
            }
            return;
        }
        now.moves = self.engine.is_there(line);
        self.force = None;
        if now.moves {
            now.from[0] = self.engine.alone()[line];
            self.engine.go_alone(line, now.by, now.speed, now.accel);
            self.engine.set_off();
        }
        self.hold = Some(Hold::Alone(Then::Force(now)));
    }

    /// Whether there is anything at which the boards stop its motors by themselves.
    fn stops_itself(&self) -> bool {
        self.profile.home.iter().any(|home| home.stalls) || self.profile.more.presses.is_some()
    }

    /// Where a nozzle that has just been pushed let go as it went up again: see
    /// [`Self::rises`]. Nothing in it if it was not pushed, or that does not show. `taps` if a coil
    /// says so, and by how much less fast it is to swing for each millimetre then.
    fn eased(&mut self, axis: usize, lift: [f32; 2], taps: Option<f32>) -> Option<Option<f32>> {
        let pushed = self.seek.take().is_some_and(|seek| seek.hit.is_some());
        if !pushed && !self.rise.is_on() {
            return Some(None);
        }
        self.rises(axis, lift, taps)
    }

    /// If its motors have stopped by themselves, that is where they are, and not where they were
    /// to go.
    fn stopped_there(&mut self, axis: usize) {
        if core::mem::take(&mut self.halted)
            && let Some(hit) = self.seek.and_then(|seek| seek.hit)
        {
            let mut at = self.engine.end();
            at[axis] = hit;
            self.engine.set_position(at);
        }
        self.arms = None;
    }

    /// Whether one of those is pressed that belong to what hangs from each other: another axis may rest at its own.
    fn hung_pressed(&self, pressed: [bool; 3]) -> bool {
        let hangs = self.profile.engine.machine.kinematics.hangs();
        let hangs = hangs.unwrap_or([true; 3]);
        (0..3).any(|i| hangs[i] && pressed[i])
    }

    /// Goes towards (`away` false) or away from an axis's switch.
    fn home_move(&mut self, axis: usize, by: f32, speed: f32) {
        let mut to = self.engine.end();
        to[axis] += by;
        // Within reach, unless the profile is absurd; then nothing moves and the
        // switch is not found.
        let _ = self.engine.push_anywhere(Move {
            to,
            extrude: 0.0,
            speed,
            beam: Beam::Off,
            mark: self.engine.mark(),
        });
        self.engine.go();
    }

    fn home_on(&mut self) -> bool {
        let Some(mut homing) = self.homing else {
            self.state = State::Idle;
            return false;
        };
        if !self.engine.is_done() || self.ahead > 0 {
            return false;
        }
        let axis = homing.axis;
        self.stopped_there(axis);
        let stalls = self.profile.home[axis].stalls;
        self.arms = match homing.step {
            HomeStep::Seek | HomeStep::Touch if stalls => Some(axis as u8),
            _ => None,
        };
        if self.stops_itself() && self.armed != Some(self.arms) {
            return false;
        }
        // With a pin, it is in while the head goes anywhere, and out to feel.
        let up = self.profile.up();
        let feels = axis == up && self.profile.probe.is_some_and(|probe| probe.homes);
        let ready = match homing.step {
            HomeStep::Seek | HomeStep::Touch if feels => {
                if self.anew && !self.prepare(false) {
                    return false;
                }
                self.anew = false;
                self.set_pin(true)
            }
            HomeStep::Next | HomeStep::GoOver => {
                self.set_pin(false) && (self.tool == Kind::Mill || self.prepare(false))
            }
            _ => true,
        };
        if !ready {
            if core::mem::take(&mut self.pin_fails) {
                self.stop(Fault::Pin);
            }
            return false;
        }
        let mut config = self.profile.home[axis];
        let towards = if config.at_max { 1.0 } else { -1.0 };
        let more = self.switched(axis, 1).is_some();
        if more {
            // Each motor touches by itself after that.
            config.back_off = config.back_off.max(1.0);
        }
        let pressed = self.is_pressed(axis, Feels::Line);
        let load = |probe: &Probe| probe.weighs && probe.eddy.is_none();
        let load = self.profile.probe.filter(|probe| feels && load(probe));
        let hit = match load.filter(|_| homing.step == HomeStep::Off) {
            Some(probe) => match self.eased(up, probe.samples.lift, None) {
                None => return false,
                Some(hit) => Some(hit),
            },
            None => {
                // Of several motors with a switch each the first is the one that counts.
                if homing.step == HomeStep::Off
                    && homing.group == 0
                    && homing.turned.is_none()
                    && let Some(hit) = self.seek.and_then(|seek| seek.hit)
                {
                    match self.turned(&homing, hit) {
                        None => return false,
                        Some(Err(fault)) => {
                            self.stop(fault);
                            return false;
                        }
                        Some(Ok(by)) => homing.turned = Some(by),
                    }
                }
                self.seek.take().map(|seek| seek.hit)
            }
        };
        let turned = homing.turned.unwrap_or(0.0);
        let mut fail = false;
        let [hop, hop_speed, over_speed] = self.profile.hop;
        homing.step = match homing.step {
            HomeStep::Hop => {
                let by = match self.homed[up] {
                    true => hop - self.engine.end()[up],
                    false => hop,
                };
                if by > 0.0 {
                    self.home_move(up, by, hop_speed);
                }
                HomeStep::Next
            }
            HomeStep::Stay => {
                let mut to = self.engine.end();
                if up == 1
                    && self.homed[0]
                    && let Some(place) = self.profile.home_z_over
                {
                    to[..2].copy_from_slice(&place);
                }
                to[up] = to[up].max(hop);
                let speed = if up == 1 { over_speed } else { hop_speed };
                let _ = self.push(to, 0.0, speed, Beam::Off);
                if let Some(back) = homing.back.take() {
                    to[..2].copy_from_slice(&back);
                    let _ = self.push(to, 0.0, over_speed, Beam::Off);
                }
                self.engine.go();
                (homing.z, homing.axis) = (false, 0);
                HomeStep::Next
            }
            HomeStep::Together => {
                self.part();
                if !self.hung_pressed(self.pressed) {
                    self.seek = Some(Seek {
                        axis: 0,
                        feels: Feels::Any,
                        speed: config.fast,
                        from: self.engine.end()[0],
                        hit: None,
                    });
                    // From wherever it hangs to past the top.
                    let limits = &self.profile.engine.limits;
                    let all = 1.2 * (limits.max[2] - limits.min[2]) + 50.0;
                    let hangs = self.profile.engine.machine.kinematics.hangs();
                    let hangs = hangs.unwrap_or([true; 3]);
                    let end = self.engine.end();
                    let to = [0, 1, 2].map(|i| end[i] + if hangs[i] { all } else { 0.0 });
                    let many = hangs.iter().filter(|hangs| **hangs).count() as f32;
                    let _ = self.engine.push_anywhere(Move {
                        to,
                        extrude: 0.0,
                        // Along all of them at once.
                        speed: config.fast * sqrtf(many),
                        beam: Beam::Off,
                        mark: self.engine.mark(),
                    });
                    self.engine.go();
                    HomeStep::Arrived
                } else {
                    HomeStep::Next
                }
            }
            HomeStep::Arrived => {
                fail = hit.flatten().is_none();
                HomeStep::Next
            }
            HomeStep::Next => {
                let next = self
                    .profile
                    .home_order
                    .into_iter()
                    .find(|&axis| homing.axes[axis]);
                let Some(axis) = next else {
                    // With several on an axis the first is in use again.
                    self.ride_first();
                    let more = hop > 0.0 || homing.back.is_some();
                    if homing.z && self.homed[up] && more && !self.apart {
                        homing.step = HomeStep::Stay;
                        self.homing = Some(homing);
                        return true;
                    }
                    self.homed_all(homing.job);
                    return true;
                };
                if axis == up {
                    self.unfollow();
                }
                homing.axis = axis;
                homing.turned = None;
                self.homed[axis] = false;
                if axis == 0 && self.turns_bed() {
                    self.homed[1] = false;
                    let [_, _, z] = self.engine.end();
                    // Straight in and out. If its switch is pressed it is there.
                    let at = self.profile.home[0].at;
                    self.engine.set_position([at.max(1.0), 0.0, z]);
                }
                // Of several carriages each homes by itself, and it ends with the first.
                let which = self.homes_as(axis, homing.riders);
                homing.axes[axis] = false;
                if let Some(which) = which {
                    let _ = self.ride(which, Rides::First);
                    homing.riders += 1;
                    homing.axes[axis] = self.homes_as(axis, homing.riders).is_some();
                }
                if !homing.axes[axis] {
                    homing.riders = 0;
                }
                if axis == 2 && self.profile.home_z_over.is_some() && !homing.here {
                    HomeStep::GoOver
                } else {
                    HomeStep::Free
                }
            }
            HomeStep::GoOver => {
                if !(self.homed[0] && self.homed[1]) {
                    // Without them the head could be anywhere. Home them first.
                    homing.axes = [!self.homed[0], !self.homed[1], true];
                    HomeStep::Next
                } else {
                    let [x, y] = self.profile.home_z_over.unwrap_or_default();
                    let end = self.engine.end();
                    let speed = if over_speed > 0.0 { over_speed } else { 100.0 };
                    let _ = self.push([x, y, end[2]], 0.0, speed, Beam::Off);
                    if self.profile.more.goes_back {
                        homing.back = Some([end[0], end[1]]);
                    }
                    self.engine.go();
                    HomeStep::Free
                }
            }
            HomeStep::Free => {
                if pressed {
                    let by = if config.back_off == 0.0 {
                        5.0
                    } else {
                        config.back_off
                    };
                    self.home_move(axis, -towards * 2.0 * by, config.fast);
                }
                HomeStep::Seek
            }
            HomeStep::Seek => {
                if axis == 0 && self.turns_bed() {
                    // As far from there as it can be, which is never beyond the middle.
                    let [x, _, z] = self.engine.end();
                    let far = 1.1 * self.profile.engine.limits.max[0] + 10.0;
                    let from = match (x == config.at.max(1.0), config.at_max) {
                        // It has just gone away from its switch.
                        (false, _) => x,
                        (true, true) => 0.0,
                        (true, false) => config.at + far,
                    };
                    self.engine.set_position([from, 0.0, z]);
                }
                // Still pressed after backing off: it is stuck.
                fail = pressed;
                let limits = &self.profile.engine.limits;
                let kinematics = &self.profile.engine.machine.kinematics;
                let hangs = kinematics.hangs().is_some_and(|hangs| hangs[axis]);
                let all = match kinematics {
                    // Alone, a carriage goes no further than it can have hung below
                    // the others, or a broken switch tears the arms off.
                    _ if hangs => 1.2 * kinematics.spread(limits) + 10.0,
                    Kinematics::Polar(_) if axis == 0 => 1.1 * limits.max[0] + 10.0,
                    _ => 1.1 * (limits.max[axis] - limits.min[axis]) + 10.0,
                };
                self.seek = Some(Seek {
                    axis,
                    feels: Feels::Line,
                    speed: towards * config.fast,
                    from: self.engine.end()[axis],
                    hit: None,
                });
                homing.group = 0;
                self.home_move(axis, towards * all, config.fast);
                // As with Klipper it goes back and touches again only if it has somewhere to go.
                match config.back_off == 0.0 {
                    true => HomeStep::Off,
                    false => HomeStep::Back,
                }
            }
            HomeStep::Back => {
                // From where the switch closed: slowing down took it further.
                match hit.flatten() {
                    Some(hit) => {
                        let past = self.engine.end()[axis] - hit;
                        if axis == 0 && self.turns_bed() {
                            // Where it has begun from was a guess, and it may be nearer to that than
                            // it goes back now. Beyond the middle is no place, so it counts from one
                            // that is far enough from there.
                            let [_, _, z] = self.engine.end();
                            let from = config.at + if config.at_max { 0.0 } else { 50.0 };
                            self.engine.set_position([from + past, 0.0, z]);
                        }
                        self.home_move(axis, -towards * config.back_off - past, config.back_speed);
                    }
                    None => fail = true,
                }
                HomeStep::Touch
            }
            HomeStep::Touch => {
                let mut feels = Feels::Switch;
                let mut all = 2.0 * config.back_off;
                if more && let Some((motors, its)) = self.switched(axis, homing.group.into()) {
                    self.drive_only(self.line_on(axis), motors);
                    feels = its;
                    all += ASKEW;
                }
                fail = self.is_pressed(axis, feels);
                self.seek = Some(Seek {
                    axis,
                    feels,
                    speed: towards * config.slow,
                    from: self.engine.end()[axis],
                    hit: None,
                });
                self.home_move(axis, towards * all, config.slow);
                HomeStep::Off
            }
            HomeStep::Off if more => {
                if let Some(Some(hit)) = hit {
                    let past = self.engine.end()[axis] - hit;
                    self.home_move(axis, -towards * config.back_off - past, config.back_speed);
                } else {
                    fail = true;
                }
                homing.group += 1;
                match self.switched(axis, homing.group.into()) {
                    Some(_) => HomeStep::Touch,
                    None => HomeStep::Even,
                }
            }
            HomeStep::Even => {
                self.driven = self.all_together();
                let mut at = self.engine.end();
                at[axis] = config.at + turned - towards * config.back_off;
                self.engine.set_position(at);
                self.homed[axis] = true;
                if self.stays_there() {
                    self.home_move(axis, towards * config.back_off, config.back_speed);
                }
                HomeStep::Next
            }
            HomeStep::Off => {
                if let Some(Some(hit)) = hit {
                    let mut at = self.engine.end();
                    at[axis] = config.at + turned + (self.engine.position()[axis] - hit);
                    self.engine.set_position(at);
                    self.homed[axis] = true;
                    if axis == 0 && self.turns_bed() {
                        self.homed[1] = true;
                    }
                    let off = if self.stays_there() {
                        0.0
                    } else {
                        config.back_off
                    };
                    let away = off + towards * (at[axis] - config.at);
                    if away != 0.0 {
                        self.home_move(axis, -towards * away, config.back_speed);
                    }
                } else {
                    fail = true;
                }
                HomeStep::Next
            }
        };
        let each = self.profile.more.prepares == Some(true);
        self.anew = each && matches!(homing.step, HomeStep::Touch);
        self.homing = Some(homing);
        if fail {
            self.stop(Fault::Switch(axis));
            return false;
        }
        true
    }

    // ---- Measuring the bed ----

    /// Starts measuring how flat the bed is. Whether it can.
    fn level(&mut self, job: bool) -> bool {
        let (Some(bed), Some(probe)) = (self.profile.bed, self.profile.probe) else {
            return false;
        };
        let back = self.engine.end();
        let purpose = Purpose::Mesh(bed.stepped());
        let feels = self.feel(purpose, How::usual(probe.samples), job);
        // The job knows nothing of it, and goes on from where it was.
        if let (true, Some(leveling)) = (job, &mut self.leveling) {
            leveling.back = Some(back);
        }
        feels
    }

    /// What feels: the probe, or on a mill the tool itself, by the wire that a touch plate is on.
    /// There what is high is seen from where it was touched off.
    fn feeler(&self) -> Option<Probe> {
        match self.tool {
            Kind::Mill => Some(Probe {
                offset: [0.0; 2],
                height: self.zero[2],
                // It pushes as far as it goes before it is still.
                speed: 1.0,
                pin: false,
                homes: false,
                samples: Samples::USUAL,
                weighs: false,
                is_known: true,
                eddy: None,
            }),
            _ => self.profile.probe,
        }
    }

    /// Feels the bed for something. `false` if nothing can.
    fn feel(&mut self, purpose: Purpose, how: How, job: bool) -> bool {
        let hears = matches!(purpose, Purpose::Heard(_)) || matches!(how.way, Way::Tap(_));
        if self.feeler().is_none() || !hears && self.is_blind() {
            return false;
        }
        self.unfollow();
        if let Purpose::Mesh(_) = purpose {
            self.measures = false;
            self.mesh = None;
            self.heights.fill(f32::NAN);
        }
        self.prepared = false;
        self.wiped = 0;
        self.listen.begin();
        self.leveling = Some(Leveling {
            purpose,
            how,
            seen: [0.0; SAMPLES],
            sample: 0,
            tries: 0,
            place: 0,
            spot: Spot::default(),
            sum: (0.0, 0),
            rests: None,
            step: LevelStep::Go,
            height: [f32::NAN; MESH],
            back: None,
            job,
        });
        self.state = State::Homing;
        true
    }

    /// Where the probe has to be next. Nothing once all of it is done.
    fn place_to_feel(&self, now: &Leveling) -> Option<[f32; 2]> {
        let feeler = self.feeler_for(&now.how);
        // Of these the settings say where the nozzle is.
        let of = |places: &[Option<[f32; 2]>]| {
            let [x, y] = (*places.get(now.place)?)?;
            let [dx, dy] = feeler?.offset;
            Some([x + dx, y + dy])
        };
        match &now.purpose {
            Purpose::Mesh(bed) => Some(self.grid(bed).from(now.spot)?.1),
            Purpose::Here([x, y, _])
            | Purpose::Heard([x, y, _])
            | Purpose::Accuracy([x, y, _], _) => {
                let probe = feeler?;
                let place = [x + probe.offset[0], y + probe.offset[1]];
                (now.place == 0).then_some(place)
            }
            Purpose::Sheet(at) => (now.place == 0).then_some(*at),
            Purpose::Clean([x, y], [across, along]) => {
                let (i, k) = (
                    now.place % usize::from(*across),
                    now.place / usize::from(*across),
                );
                let there = [x - WIPES * i as f32, y + WIPES * k as f32];
                (k < usize::from(*along)).then_some(there)
            }
            Purpose::Screws(..) => of(&self.profile.more.screws),
            Purpose::Tilt => of(&self.profile.more.tilts),
            Purpose::Gantry(_) => of(&self.profile.more.gantry.as_ref()?.1),
            // Twice with the nozzle itself, and then with the probe at the same place.
            Purpose::Offset(_) => {
                let ([x, y], [dx, dy]) =
                    (self.profile.more.presses?.pad, self.profile.probe?.offset);
                match now.place {
                    0 | 1 => Some([x + dx, y + dy]),
                    2 => Some([x, y]),
                    _ => None,
                }
            }
        }
    }

    /// Whether that is less than all of the bed: good for this job only.
    fn is_part(&self, bed: &BedArea) -> bool {
        let Some(all) = self.profile.bed else {
            return true;
        };
        // Klipper has its last places up to so much before where they are said to be.
        let more = |i: usize| 1.0 + 0.01 * bed.count[i] as f32;
        (0..2).any(|i| bed.min[i] > all.min[i] + more(i) || bed.max[i] < all.max[i] - more(i))
    }

    /// The places of a grid.
    fn grid<'a>(&'a self, bed: &'a BedArea) -> Grid<'a> {
        Grid {
            bed,
            faults: &self.profile.more.faults,
        }
    }

    /// It is so high at the place where it feels now, or nobody knows. That one is done.
    fn saw(&mut self, now: &mut Leveling, height: f32) {
        let Purpose::Mesh(bed) = now.purpose else {
            if let Some(to) = now.height.get_mut(now.place) {
                *to = height;
            }
            now.place += 1;
            return;
        };
        let grid = self.grid(&bed);
        let Some((cell, height)) = now.saw(grid, height) else {
            return;
        };
        match cell == bed.count[0] * bed.count[1] {
            true => now.height[0] = height,
            false => {
                let index = grid.index(cell);
                self.heights[index] = height;
            }
        }
    }

    fn level_on(&mut self) -> bool {
        let feeler = |now: &Leveling| self.feeler_for(&now.how);
        let (Some(mut now), Some(probe)) = (self.leveling, self.leveling.as_ref().and_then(feeler))
        else {
            self.leveling = None;
            self.go_on(false);
            return false;
        };
        let sweeps = match now.how.way {
            Way::Sweep(long) if now.step == LevelStep::Feel => Some(long),
            _ => None,
        };
        if sweeps.is_none() && !self.engine.is_done() || self.ahead > 0 {
            return false;
        }
        let taps = match now.how.way {
            Way::Tap(most) => Some(most),
            _ => None,
        };
        let samples = now.how.samples;
        let [height, across] = match now.purpose {
            Purpose::Mesh(bed) => bed.across,
            Purpose::Screws(..) => self.profile.more.across[0],
            Purpose::Clean(..) => {
                let across = self.profile.bed.map_or(50.0, |bed| bed.across[1]);
                [WIPE_LIFT, across]
            }
            Purpose::Tilt => self.profile.more.across[1],
            Purpose::Gantry(_) => {
                let gantry = self.profile.more.gantry;
                gantry.map_or([5.0, 50.0], |(gantry, _)| gantry.across)
            }
            Purpose::Offset(_) => {
                let presses = self.profile.more.presses;
                presses.map_or([10.0, 50.0], |presses| [presses.hop[0], presses.across])
            }
            _ => self.profile.bed.map_or([5.0, 50.0], |bed| bed.across),
        };
        let height = now.how.high.unwrap_or(height);
        let up = self.profile.up();
        let above = match now.how.way {
            // The coil is as high as it is to be.
            Way::Scan(_) | Way::Sweep(_) => height,
            _ => height.max(probe.height + 1.0),
        };
        let Some(place) = self.place_to_feel(&now) else {
            if !self.engine.is_done() {
                return false;
            }
            if !self.prepare(false) {
                return false;
            }
            self.leveling = None;
            return self.felt_all(&now, &probe);
        };
        if let Some(long) = sweeps {
            let Some(found) = self.sweeps(&now, &probe, [above, across], long) else {
                return false;
            };
            let Some(found) = found else {
                return self.felt_nothing(now.job);
            };
            self.saw(&mut now, found + self.twists(place));
            self.leveling = Some(now);
            return true;
        }
        match now.step {
            LevelStep::Go if matches!(now.how.way, Way::Sweep(_)) => {
                self.move_up(above, 10.0f32.max(samples.lift[1]));
                now.step = LevelStep::Feel;
            }
            LevelStep::Go => {
                let mut to = self.engine.end();
                for i in 0..up {
                    to[i] = place[i] - probe.offset[i];
                }
                to[up] = above;
                let again = now.sample > 0;
                let here = matches!(
                    now.purpose,
                    Purpose::Here(_) | Purpose::Heard(_) | Purpose::Accuracy(..)
                );
                if here || again || self.engine.reaches(to) {
                    let stays = again && self.profile.pin().is_some_and(|pin| !pin.stows);
                    if !stays && !self.set_pin(false) {
                        return self.pin_failed(now.job);
                    }
                    if again && probe.weighs && (probe.eddy.is_none() || taps.is_some()) {
                        // It is up already.
                    } else if again {
                        let from = self.engine.end()[up];
                        self.move_up(from + samples.lift[0], samples.lift[1]);
                    } else if !here {
                        self.move_up(above, 10.0f32.max(samples.lift[1]));
                        if let Purpose::Sheet(_) = now.purpose {
                            self.by_the_sheet(across);
                        }
                        let _ = self.push(to, 0.0, across, Beam::Off);
                    }
                    now.step = LevelStep::Feel;
                } else if !matches!(now.purpose, Purpose::Mesh(_)) {
                    self.leveling = None;
                    self.follow_as_before();
                    self.go_on(now.job);
                    self.fail(Trouble::OutOfBounds);
                    return true;
                } else {
                    // Out of reach: as its neighbour.
                    self.saw(&mut now, f32::NAN);
                }
            }
            // It listens from here.
            LevelStep::Feel if matches!(now.how.way, Way::Scan(_)) => {
                now.step = LevelStep::Note;
            }
            LevelStep::Feel => {
                let [accel, rests] = self.lands;
                let since = *now.rests.get_or_insert(self.now);
                self.leveling = Some(now);
                if self.now.wrapping_sub(since) < (rests * 1000.0) as u32 {
                    return false;
                }
                let presses = self.profile.more.presses;
                let presses = presses.filter(|_| now.presses());
                if presses.is_none() && !self.set_pin(true) {
                    return self.pin_failed(now.job);
                }
                if presses.is_none() && !probe.weighs && self.probe_says() {
                    return self.felt_wrong(now.job, Trouble::Pressed);
                }
                // The board has to know first that it is to stop the motors.
                self.arms = match probe.weighs {
                    true if taps.is_some() => Some(TAPS),
                    true if presses.is_none() => Some(TOUCHES),
                    _ => presses.map(|_| PRESSED),
                };
                if self.stops_itself() && self.armed != Some(self.arms) {
                    return false;
                }
                let below = match self.tool {
                    _ if matches!(now.purpose, Purpose::Sheet(_)) => NO_SHEET,
                    Kind::Mill => BELOW_STOCK,
                    _ => BELOW,
                };
                let (feels, to, speed) = match (presses, probe.homes) {
                    (Some(presses), _) => {
                        let low = self.profile.engine.limits.min[up];
                        (Feels::Pressed, low, presses.speed)
                    }
                    (_, true) => (Feels::Switch, probe.height - below, probe.speed),
                    (_, false) => (Feels::Probe, probe.height - below, probe.speed),
                };
                self.seek = Some(Seek {
                    axis: up,
                    feels,
                    speed: -speed,
                    from: self.engine.end()[up],
                    hit: None,
                });
                let pace = self.engine.pace();
                if accel > 0.0 {
                    let accel = accel.min(pace.accel);
                    self.engine.set_pace(Pace { accel, ..pace });
                }
                self.move_up(to, speed);
                self.engine.set_pace(pace);
                (now.step, now.rests) = (LevelStep::Note, None);
            }
            LevelStep::Note => {
                self.stopped_there(up);
                if self.stops_itself() && self.armed != Some(None) {
                    return false;
                }
                let pushed = probe.weighs
                    && probe.eddy.is_none()
                    && (self.rise.is_on() || self.seek.is_some_and(|seek| seek.hit.is_some()));
                let hit = match probe.eddy {
                    _ if !probe.weighs || now.presses() => {
                        Some(self.seek.take().and_then(|seek| seek.hit))
                    }
                    Some(_) if taps.is_none() => self.heard_there(up, &now.how, &probe),
                    eddy => {
                        let hit = self.eased(up, samples.lift, taps);
                        let more = eddy.map_or(0.0, |eddy| eddy.offset);
                        hit.map(|hit| hit.map(|hit| hit - more))
                    }
                };
                let Some(hit) = hit else {
                    return false;
                };
                if let (Purpose::Clean(_, [across, along]), true) = (now.purpose, pushed) {
                    let was = now.seen[0];
                    let is_level = |hit: f32| self.wiped == 0 || fabsf(hit - was) < LEVEL;
                    let is_clean = hit.is_some_and(is_level) && self.clear >= CLEAR;
                    self.wiped = if is_clean { self.wiped + 1 } else { 0 };
                    now.seen[0] = hit.unwrap_or(0.0);
                    now.place += 1;
                    if self.wiped >= WIPED {
                        now.height[0] = 0.0;
                        now.place = usize::from(across) * usize::from(along);
                    }
                    self.move_up(above, 10.0f32.max(samples.lift[1]));
                    now.step = LevelStep::Go;
                    self.leveling = Some(now);
                    return true;
                }
                if hit.is_none() && pushed && now.tries < samples.retries.max(UNCLEAR) {
                    // Something hangs on the nozzle, or it was shaken.
                    now.tries += 1;
                    now.step = LevelStep::Go;
                    let from = self.engine.end()[up];
                    self.move_up(from.max(above), 10.0f32.max(samples.lift[1]));
                    self.leveling = Some(now);
                    return true;
                }
                if let (Purpose::Sheet(_), None) = (now.purpose, hit) {
                    // What hangs on the nozzle may have kept it from it.
                    now.tries += 1;
                    now.step = LevelStep::Go;
                    self.move_up(above, 10.0f32.max(samples.lift[1]));
                    self.leveling = Some(now);
                    if now.tries == LOOKS_FOR_SHEET {
                        self.by_the_sheet(across);
                        self.leveling = None;
                        self.follow_as_before();
                        self.go_on(now.job);
                        self.sheet = true;
                        self.pause(Reason::Sheet);
                    }
                    return true;
                }
                let Some(hit) = hit else {
                    // The clip is off, or this is not where the stock is. Or a coil could not make
                    // out what it has heard.
                    if self.tool == Kind::Mill || probe.eddy.is_some() && !now.presses() {
                        return self.felt_nothing(now.job);
                    }
                    self.stop(Fault::Switch(up));
                    return false;
                };
                now.seen[usize::from(now.sample)] = hit - probe.height;
                now.sample += 1;
                now.step = LevelStep::Go;
                let (count, tolerance) = match now.purpose {
                    Purpose::Accuracy(_, count) => (count, f32::INFINITY),
                    Purpose::Offset(_) if now.place < 2 => {
                        let samples = self.profile.more.presses.map_or(samples, |p| p.samples);
                        (samples.count, samples.tolerance)
                    }
                    _ => (samples.count, samples.tolerance),
                };
                let seen = &mut now.seen[..usize::from(now.sample)];
                seen.sort_unstable_by(f32::total_cmp);
                let len = seen.len();
                if seen[len - 1] - seen[0] > tolerance {
                    if now.tries >= samples.retries {
                        self.leveling = None;
                        self.follow_as_before();
                        self.go_on(now.job);
                        match now.job {
                            true => self.fail(Trouble::Unsteady),
                            false => self.trouble = Some(Trouble::Unsteady),
                        }
                        return false;
                    }
                    (now.tries, now.sample) = (now.tries + 1, 0);
                    // Up again, but not across.
                    let from = self.engine.end()[up];
                    self.move_up(from + samples.lift[0], samples.lift[1]);
                } else if now.sample >= count {
                    let mut height = match samples.median {
                        true if len % 2 == 1 => seen[len / 2],
                        true => (seen[len / 2 - 1] + seen[len / 2]) / 2.0,
                        false => seen.iter().sum::<f32>() / len as f32,
                    };
                    // The nozzle itself feels what the pad does.
                    if !matches!(now.purpose, Purpose::Offset(_)) {
                        let [x, y, _] = self.engine.end();
                        height += self.twists([x + probe.offset[0], y + probe.offset[1]]);
                    }
                    match now.purpose {
                        // It stays where it touches.
                        Purpose::Here(_) | Purpose::Heard(_) => {}
                        Purpose::Accuracy(..) => {
                            let from = self.engine.end()[up];
                            self.move_up(from + samples.lift[0], samples.lift[1]);
                        }
                        _ => self.move_up(above, 10.0f32.max(samples.lift[1])),
                    }
                    (now.sample, now.tries) = (0, 0);
                    self.saw(&mut now, height);
                }
            }
        }
        self.leveling = Some(now);
        true
    }

    /// The probe's pin is not yet where it should be, or will never be.
    fn pin_failed(&mut self, job: bool) -> bool {
        core::mem::take(&mut self.pin_fails) && self.felt_wrong(job, Trouble::Pin)
    }

    /// Nothing was felt, but that is no reason to stop all of the machine.
    fn felt_nothing(&mut self, job: bool) -> bool {
        self.felt_wrong(job, Trouble::NoTouch)
    }

    fn felt_wrong(&mut self, job: bool, trouble: Trouble) -> bool {
        self.leveling = None;
        self.follow_as_before();
        self.go_on(job);
        self.fail(trouble);
        true
    }

    /// Where the bed is by what a coil is heard to do as it stands still. `None` until that is known,
    /// and then nothing if it never got there, or was out of sight.
    fn heard_there(&mut self, up: usize, how: &How, probe: &Probe) -> Option<Option<f32>> {
        let long = match how.way {
            Way::Scan(long) => long,
            _ if !self.listen.is_on() && self.seek.take().and_then(|seek| seek.hit).is_none() => {
                return Some(None);
            }
            _ => eddy::LISTENS,
        };
        let found = self.still(long)?;
        let at = self.engine.end()[up];
        Some(found.map(|[hertz, height, off]| {
            self.listen.told = [at, hertz, off];
            at - height + probe.height
        }))
    }

    /// Has the nozzle go so much higher from now on than it is told: `SET_GCODE_OFFSET Z=`.
    fn set_off(&mut self, to: f32) {
        let by = to - core::mem::replace(&mut self.modes.offset[2], to);
        self.zero[2] += by;
    }

    /// How much higher the bed is there than the probe says, as the gantry is twisted.
    fn twists(&self, at: [f32; 2]) -> f32 {
        let twists = self.profile.more.twists.iter().zip(at);
        twists
            .map(|(twist, at)| twist.map_or(0.0, |twist| twist.at(at)))
            .sum()
    }

    /// Goes by how uneven the bed is, if it did until it was looked at for something else.
    fn follow_as_before(&mut self) {
        if self.homed == [true; 3]
            && self.follows_bed()
            && let Some(mesh) = self.mesh.take()
        {
            self.engine.set_mesh(Some(mesh));
        }
    }

    /// The bed has been felt everywhere. Whether there is more to do at once.
    fn felt_all(&mut self, now: &Leveling, probe: &Probe) -> bool {
        let first = now.height[0];
        match now.purpose {
            Purpose::Mesh(bed) => {
                let places = bed.count[0] * bed.count[1];
                let zero = match bed.zero {
                    // It was felt by itself, beside the others.
                    Some(_) if first.is_finite() => {
                        let felt = self.heights.iter_mut().take(places);
                        felt.for_each(|height| *height -= first);
                        None
                    }
                    Some(zero) => Some(zero),
                    None if probe.homes || self.tool == Kind::Mill => None,
                    // Where zero is the switches say, and not how high the probe is:
                    // that is only good for how uneven the bed is, seen from its
                    // middle.
                    None => {
                        let limits = &self.profile.engine.limits;
                        Some([0, 1].map(|i| (limits.min[i] + limits.max[i]) / 2.0))
                    }
                };
                match self.shape_bed(&bed.bed(), zero) {
                    Ok(mesh) => self.engine.set_mesh(Some(mesh)),
                    Err(Trouble::Fades) => return self.felt_wrong(now.job, Trouble::Fades),
                    Err(_) => {
                        // More than a centimetre out, or nothing was felt at all.
                        self.stop(Fault::Switch(2));
                        return false;
                    }
                }
                self.partial = self.is_part(&bed);
                let known = || self.heights[..places].iter().copied();
                let [low, high] = [
                    known().fold(f32::MAX, f32::min),
                    known().fold(f32::MIN, f32::max),
                ];
                let is_uneven = self
                    .profile
                    .more
                    .uneven
                    .is_some_and(|most| high - low >= most);
                if let Some(back) = now.back {
                    let up = self.profile.up();
                    let mut over = back;
                    over[up] = over[up].max(self.engine.end()[up]);
                    let _ = self.push(over, 0.0, bed.across[1], Beam::Off);
                    let _ = self.push(back, 0.0, bed.across[1], Beam::Off);
                }
                self.go_on(now.job);
                if is_uneven && now.job && self.state == State::Running {
                    self.pause(Reason::Uneven);
                }
                return true;
            }
            Purpose::Sheet(_) => {
                if self.profile.more.sheet_from.is_some() {
                    self.move_up(probe.height + 3.0, 10.0);
                    self.by_the_sheet(self.profile.bed.map_or(50.0, |bed| bed.across[1]));
                }
                self.follow_as_before();
                self.homed_on(now.job);
                return true;
            }
            Purpose::Clean(..) => {
                if now.height[0].is_nan() {
                    self.go_on(now.job);
                    if now.job {
                        self.pause(Reason::Dirty);
                    }
                    return false;
                }
            }
            Purpose::Here([x, y, _]) => {
                let at = [x + probe.offset[0], y + probe.offset[1], first];
                self.tell(Told::Probe(at));
            }
            Purpose::Heard(_) => self.tell(Told::Heard(self.listen.told)),
            Purpose::Accuracy(_, count) => {
                let seen = &now.seen[..usize::from(count).min(SAMPLES)];
                let len = seen.len();
                let average = seen.iter().sum::<f32>() / len as f32;
                let off = seen
                    .iter()
                    .map(|z| (z - average) * (z - average))
                    .sum::<f32>();
                self.tell(Told::Accuracy([
                    seen[len - 1],
                    seen[0],
                    average,
                    match len % 2 {
                        1 => seen[len / 2],
                        _ => (seen[len / 2 - 1] + seen[len / 2]) / 2.0,
                    },
                    sqrtf(off / len as f32),
                ]));
            }
            Purpose::Screws(most, way) => {
                let screws = self.profile.more.screws;
                let heights: [Option<f32>; SCREWS] =
                    core::array::from_fn(|i| screws[i].map(|_| now.height[i]));
                let known = || heights.iter().flatten().copied().filter(|h| h.is_finite());
                // The one that the others are turned to.
                let base = match way {
                    0 => first,
                    1 => known().fold(f32::MIN, f32::max),
                    _ => known().fold(f32::MAX, f32::min),
                };
                self.tell(Told::Screws(heights, base));
                if known().any(|height| fabsf(height - base) > most) {
                    self.follow_as_before();
                    self.go_on(now.job);
                    self.fail(Trouble::Uneven);
                    return true;
                }
            }
            Purpose::Gantry(tries) => {
                let Some((gantry, points)) = self.profile.more.gantry else {
                    return false;
                };
                let [dx, dy] = probe.offset;
                let mut places = [[0.0; 3]; TILTS];
                let mut count = 0;
                for (i, (to, at)) in places.iter_mut().zip(points.iter().flatten()).enumerate() {
                    *to = [at[0] + dx, at[1] + dy, now.height[i]];
                    count += 1;
                }
                self.how_felt = now.how;
                if let Err(trouble) = self.adjust(&gantry, &places[..count], tries, now.job) {
                    self.follow_as_before();
                    self.go_on(now.job);
                    self.fail(trouble);
                }
                return true;
            }
            Purpose::Offset(adjust) => {
                let Some(presses) = self.profile.more.presses else {
                    return false;
                };
                let [a, b, probed, ..] = now.height;
                // The way there from where the probe felt it, less what the pad has over the bed.
                let off = (a + b) / 2.0 - probed - presses.thick + adjust + probe.height;
                self.set_off(libm::roundf(off * 1000.0) / 1000.0);
                self.tell(Told::Offset(self.modes.offset[2]));
                let [x, y] = presses.middle;
                let up = self.engine.end()[2];
                let _ = self.push([x, y, up], 0.0, presses.across, Beam::Off);
                self.engine.go();
            }
            Purpose::Tilt => {
                let places = self.profile.more.tilts.iter().flatten().enumerate();
                let [dx, dy] = probe.offset;
                let places = places.map(|(i, [x, y])| [x + dx, y + dy, now.height[i]]);
                match plane(places.filter(|[_, _, z]| z.is_finite())) {
                    Some(tilt) => {
                        self.tilt = tilt;
                        self.bend.set_tilt(tilt);
                        self.tell(Told::Tilt(tilt.map(|v| v as f32)));
                    }
                    None => {
                        self.follow_as_before();
                        self.go_on(now.job);
                        self.fail(Trouble::CannotDo);
                        return true;
                    }
                }
            }
        }
        self.follow_as_before();
        self.go_on(now.job);
        true
    }

    fn tell(&mut self, told: Told) {
        (self.told, self.tells) = (told, self.tells.wrapping_add(1));
    }

    fn probe(&mut self, axis: usize, to: f32, speed: f32) {
        let mut end = self.engine.end();
        let from = end[axis];
        let direction = if to < from { -1.0 } else { 1.0 };
        end[axis] = to;
        if let Err(trouble) = self.push(end, 0.0, speed, Beam::Off) {
            self.touch_off = None;
            if matches!(self.state, State::Running | State::Errand) {
                self.fail(trouble);
            }
            return;
        }
        self.engine.go();
        self.seek = Some(Seek {
            axis,
            feels: Feels::Probe,
            speed: direction * speed,
            from,
            hit: None,
        });
        self.hold = Some(Hold::Probe);
    }

    /// Sees whether a probe has touched. Returns whether there is more to do.
    fn probed(&mut self) -> bool {
        if !self.engine.is_done() {
            return false;
        }
        self.hold = None;
        let Some(seek) = self.seek.take() else {
            return true;
        };
        let plate = self.touch_off.take();
        match (seek.hit, plate) {
            (Some(hit), Some(plate)) => {
                self.zero[seek.axis] = hit - plate;
                // Off the plate, so that it can be taken away.
                let mut up = self.engine.end();
                up[seek.axis] = (hit + 5.0).min(self.profile.engine.limits.max[seek.axis]);
                let _ = self.push(up, 0.0, 10.0, Beam::Off);
                self.engine.go();
            }
            (Some(hit), None) => {
                // The job goes on from where it touched.
                let mut at = self.engine.end();
                at[seek.axis] = hit;
                let _ = self.push(at, 0.0, 5.0, Beam::Off);
            }
            (None, None) if matches!(self.state, State::Running | State::Errand) => {
                self.fail(Trouble::NoTouch);
            }
            (None, _) => {}
        }
        true
    }

    // ---- Time ----

    /// How many milliseconds further ahead than the pins everything may be rendered, if no motor
    /// is on this chip: what has to go over wires to another board has that much more time for
    /// it. Not while it homes or touches something, so that it stops soon.
    pub fn set_far(&mut self, far: u8) {
        self.far = far;
    }

    /// How many milliseconds further ahead what [`Self::render`] has rendered last is. It is told
    /// to render a millisecond at a time then.
    pub fn is_ahead(&self) -> u32 {
        self.ahead.into()
    }

    /// Fills `out` with pulses: words for the pins, one a microsecond, a
    /// multiple of [`hs_motion::SLOTS_PER_SAMPLE`] at a time. While it
    /// [`Self::is_seeking`], no more than a millisecond at once, so that the
    /// switches are read often.
    pub fn render(&mut self, out: &mut (impl hs_motion::Out + ?Sized), inputs: Inputs) {
        if self.engine.rests() {
            if !self.looks() {
                self.ahead = self.ahead.max(self.far);
            } else if self.ahead > 0 {
                // What was rendered before is over first.
                self.ahead -= 1;
                out.clear();
                return;
            }
        }
        self.pressed = inputs.home;
        self.pressed_too = (0..MORE_MOTORS).fold(0, |all, i| all | u16::from(inputs.more[i]) << i);
        self.buttons = (0..BUTTONS).fold(0, |all, i| all | u8::from(inputs.buttons[i]) << i);
        self.felt = inputs.probe;
        self.armed = inputs.armed;
        self.measured = inputs.shakes;
        self.phasing.seen = inputs.phased.filter(|_| self.profile.more.phase.is_some());
        self.guard();
        self.look_for_nozzle();
        if let Some(late) = inputs.crash {
            self.crashed(late);
        }
        (self.open, self.uncooled) = (inputs.open, inputs.uncooled);
        self.see_to_door();
        self.hears_rounds(inputs.rounds);
        self.see_to_power(inputs.rounds);
        if self.tool == Kind::Laser {
            self.keep_in();
        }
        // Where the ends are nobody knows yet, but this is one.
        if let Some(turning) = &mut self.turning
            && turning.axis < 3
        {
            let before = core::mem::replace(&mut turning.pressed, inputs.home);
            let looks = turning.found == Found::Looking;
            let newly = (0..3).any(|i| inputs.home[i] && !before[i]);
            if looks && inputs.home[turning.axis] {
                self.is_there();
            } else if newly {
                self.stop_turning();
            }
        }
        if let Some(mut seek) = self.seek
            && seek.hit.is_none()
        {
            // Another carriage of an axis has a switch of its own.
            let own = match self.rides_other(seek.axis) {
                Some(motor) if seek.axis < 2 => inputs.more_late[motor],
                _ => inputs.late[seek.axis],
            };
            let (pressed, late) = match seek.feels {
                Feels::Probe => (inputs.probe, inputs.late[3]),
                Feels::Switch => (self.is_pressed(seek.axis, Feels::Switch), own),
                Feels::Not(_) => (self.is_pressed(seek.axis, seek.feels), 0.0),
                Feels::Pressed => inputs.presses,
                Feels::Held(motor) => {
                    let motor = usize::from(motor);
                    (inputs.home[motor], inputs.late[motor])
                }
                // What weighs says so as a switch of Z's own does.
                Feels::Side => {
                    let up = self.profile.up();
                    (inputs.home[up], inputs.late[up])
                }
                Feels::Any => (self.hung_pressed(inputs.home), 0.0),
                // How late is no matter: it is touched again.
                Feels::Line => (self.is_pressed(seek.axis, Feels::Line), own),
                Feels::Own(motor) => {
                    let motor = usize::from(motor);
                    (inputs.more[motor], inputs.more_late[motor])
                }
            };
            if pressed {
                // A probe's pin goes in by itself when it touches. One that is to stay out does until the
                // same place has been felt often enough.
                let stays = self.profile.pin().is_some_and(|pin| !pin.stows)
                    && self
                        .leveling
                        .is_some_and(|now| now.sample + 1 < now.how.samples.count);
                if seek.axis == 2 && !stays {
                    self.pin_goes_in();
                }
                // It may not go as fast as it was asked to.
                let limits = &self.profile.engine.limits;
                let fastest = limits.axis_speed[seek.axis].min(limits.speed);
                let speed = seek.speed.clamp(-fastest, fastest);
                let accel = limits.axis_accel[seek.axis];
                // It may still have been getting there.
                let at = self.engine.position()[seek.axis];
                let behind = since(
                    (at - seek.from) * speed.signum(),
                    speed.abs().max(1e-3),
                    accel.min(self.engine.pace().accel),
                    self.engine.lag() + self.delay + late,
                );
                seek.hit = Some(at - behind * speed.signum());
                self.seek = Some(seek);
                self.halted = self.arms.is_some();
                self.engine.brake(accel);
            }
        }
        self.stop_at_switch();
        self.seen |= !inputs.no_filament;
        self.feels(inputs.feels, self.engine.place());
        self.hall = inputs.hall;
        self.see_to_jumps(inputs.jumped);
        if self.wheel.0 != inputs.wheel {
            let turns = self.wheel.1.wrapping_add(1);
            self.wheel = (inputs.wheel, turns, self.engine.place()[E]);
        }
        if self.state == State::Running && self.tool == Kind::Printer {
            self.follow();
        }
        self.engine.render(out);
        if self.limp != 0 {
            self.wake_up(out);
        }
        let samples = out.samples();
        self.moments = self.moments.wrapping_add(samples as u32);
        if let Some(weighed) = inputs.weighs {
            self.weighs(&weighed);
        }
        if self.rise.is_on() {
            let at = self.engine.position()[self.profile.up()];
            self.rise.note(self.moments, at);
        }
        self.connected = match self.engine.lights() {
            true => (self.connected + samples as f32 / SAMPLE_HZ as f32).min(1.0),
            false => 0.0,
        };
    }

    /// Filament that does not go although it is pushed shows in how hard the nozzle is pushed: that jumps again and
    /// again. As Prusa's `EMotorStallDetector` has it, two of those do not count, and each is forgotten after two seconds.
    fn see_to_jumps(&mut self, jumped: Option<f32>) {
        let Some(usual) = self.profile.more.jumps else {
            return;
        };
        const FORGETS: u32 = 2000 * MOMENTS;
        const EVERY: u32 = 20 * MOMENTS;
        let took = self.moments.wrapping_sub(self.went.0);
        if took >= EVERY {
            let at = self.engine.place()[E];
            let speed = millimetres(at - self.went.1) / took as f32 * (1000 * MOMENTS) as f32;
            self.went = (self.moments, at);
            let runs = self.state == State::Running && self.modes.jumps.unwrap_or(usual);
            if !runs || self.leveling.is_some() || speed < 0.5 {
                // What it says after this may still be from before.
                (self.pushes, self.jumps) = (None, [None; 2]);
            } else if self.pushes.is_none() {
                self.pushes = Some(self.moments);
            }
        }
        let (Some(since), Some(ago)) = (self.pushes, jumped) else {
            return;
        };
        let when = self
            .moments
            .wrapping_sub((ago.clamp(0.0, 10.0) * 1000.0) as u32 * MOMENTS);
        if when.wrapping_sub(since) as i32 <= 0 {
            return;
        }
        for one in &mut self.jumps {
            *one = one.filter(|one| when.wrapping_sub(*one) < FORGETS);
        }
        match self.jumps.iter_mut().find(|one| one.is_none()) {
            Some(room) => *room = Some(when),
            None => {
                self.jumps = [None; 2];
                self.pause(Reason::Stuck);
            }
        }
    }

    /// Whether its door is open, if it has one that says so.
    fn is_door_open(&self) -> bool {
        self.profile.more.door && self.buttons >> DOOR & 1 == 0
    }

    /// With the door open nothing moves. A job goes on by itself once it is shut.
    fn see_to_door(&mut self) {
        if !self.profile.more.door || matches!(self.boards, Boards::Missing(..)) {
            return;
        }
        let is_open = self.is_door_open();
        match self.state {
            State::Running | State::Resuming if is_open && self.job => self.pause(Reason::Door),
            State::Waiting(Reason::Door) if !is_open => {
                let _ = self.command(Command::Resume);
            }
            State::Idle | State::Homing | State::Errand
                if is_open && !self.job && !self.engine.is_still() =>
            {
                self.stop(Fault::Door);
            }
            _ => {}
        }
    }

    /// Whether a laser's lid is open, whichever tool works.
    fn is_open(&self) -> bool {
        self.open && self.profile.laser.is_some_and(|laser| laser.lid)
    }

    fn is_uncooled(&self) -> bool {
        self.uncooled && self.profile.laser.is_some_and(|laser| laser.cooling)
    }

    /// Refuses what would light a laser that is open or not cooled.
    fn is_shut(&self) -> Result<(), Refusal> {
        if self.tool != Kind::Laser {
            Ok(())
        } else if self.is_open() {
            Err(Refusal::Open)
        } else if self.is_uncooled() {
            Err(Refusal::Uncooled)
        } else {
            Ok(())
        }
    }

    /// Puts a laser's beam out as soon as its lid is open or its cooling gone, and has the job
    /// wait. It stays out until a person has the job go on, also if the lid is shut again.
    fn keep_in(&mut self) {
        match self.is_shut() {
            Err(Refusal::Open) => self.kept_in = Some(Reason::Lid),
            Err(_) => self.kept_in = Some(Reason::Cooling),
            Ok(()) => {}
        }
        if self.kept_in.is_some() || (!self.job && !self.may_light()) {
            self.engine.set_dark(true);
        }
        let Some(why) = self.kept_in.filter(|_| self.job) else {
            return;
        };
        match self.state {
            State::Running | State::Resuming => self.pause(why),
            State::Pausing => self.reason = why,
            // Homing, say: as soon as that is over.
            _ => {}
        }
    }

    /// Whether a laser may have what it lights with, to be asked after every
    /// [`Self::render`]: for a pin of its own, which has nothing to do with the pulses. So
    /// it takes two that are wrong for light where there should be none. It is so during a
    /// job, until its last light has left the pins.
    pub fn may_light(&self) -> bool {
        let works = matches!(
            self.state,
            State::Running | State::Pausing | State::Resuming | State::Homing
        );
        self.tool == Kind::Laser
            && !self.engine.is_dark()
            // What is still to be played may be the extruder's.
            && self.connected > self.delay
            && !matches!(self.state, State::Stopped(_))
            && ((self.job && works) || self.engine.out_for() < self.delay + 0.002)
    }

    /// Which of X, Y and Z is looked for by what its motor feels, if any is. The boards of the
    /// machine's own that its motors are on stop them by themselves then, and say so in
    /// [`Inputs::armed`] once that is so, and once it no longer is.
    pub fn arms(&self) -> Option<u8> {
        match self.hold {
            Some(Hold::Asks(Want::Tap(_), _)) if self.got.is_none() => Some(TOUCHES),
            _ => self.arms,
        }
    }

    /// The motors that somebody has switched off by themselves, `SET_STEPPER_ENABLE`, and that
    /// have not had to move since, as bits like those of [`Driven`].
    pub fn limp(&self) -> u16 {
        self.limp
    }

    /// Motors that have to move hold again.
    fn wake_up(&mut self, made: &(impl hs_motion::Out + ?Sized)) {
        let machine = &self.profile.engine.machine;
        let more = machine.more.map(|line| line.map(|line| line.stepper));
        let all = machine.steppers.into_iter().map(Some).chain(more);
        for (line, stepper) in all.enumerate() {
            let Some(stepper) = stepper else { continue };
            let step = 1 << stepper.step_bit;
            let all = self.line_mask(line) & self.driven.on & self.limp;
            if all != 0 && made.steps(step) {
                self.limp &= !all;
            }
        }
    }

    /// Whether the motors make what was rendered last. They do not if they have stopped by
    /// themselves, until everybody knows where they are.
    pub fn counts(&self) -> bool {
        !self.halted
    }

    /// Whether what switches say matters now, or to what it does next.
    fn looks(&self) -> bool {
        self.state == State::Homing
            || self.seek.is_some()
            || self.rise.is_on()
            || self.turning.is_some()
            || self.until.is_some_and(|until| until.ends.is_some())
            || self.returning.is_some_and(|r| r.step == Back::Crash)
    }

    /// Whether it is looking for a switch, or stops if there is one.
    pub fn is_seeking(&self) -> bool {
        self.seek.is_some()
            || self.rise.is_on()
            || self.listens()
            || (self.turning.is_some() && !self.engine.is_done())
    }

    /// To be called ten times a second ([`TICK_MS`]) with the time in
    /// milliseconds, which may wrap round, and what the nozzle's and the bed's
    /// sensors read, °C. Says what to do with everything that is not a motor.
    pub fn tick(&mut self, now: u32, readings: [Option<f32>; SENSORS]) -> Outputs {
        self.now = now;
        // One that is new on a machine that has been on for long has not been idle for
        // that long: what was asked of it before this counts from now.
        if core::mem::take(&mut self.fresh) {
            self.since = now;
        }
        self.gone = match core::mem::take(&mut self.seen) {
            true => 0,
            false => self.gone.saturating_add(1),
        };
        let is_none = self.feels_none();
        if is_none && self.tool == Kind::Printer && self.state == State::Running {
            self.pause_soon(Reason::RanOut);
        }
        self.see_to_thickness();
        let pressed = self.probe_says();
        if let Some(pin) = &mut self.pin {
            // Whoever wants it anywhere is told if it does not get there.
            let _ = pin.goes_on(self.now, pressed);
        }
        let looked = self.look_in == 0;
        if looked {
            self.look_in = LOOK_EVERY;
            self.look(readings);
        }
        self.look_in -= 1;
        if matches!(self.state, State::Stopped(_)) {
            self.power = [0.0; HEATERS];
        }
        let hushed = self.hushed();
        for (i, (power, heater)) in self.power.iter_mut().zip(&self.heaters).enumerate() {
            // Off is at once, not at the next look.
            if hushed >> i & 1 != 0 && heater.as_ref().is_some_and(|h| !h.is_tuning())
                || heater.is_none_or(|h| h.target() == 0.0)
            {
                *power = 0.0;
            }
        }
        if self.heaters.iter().flatten().any(Heater::is_tuning) {
            self.since = now;
        }
        // What a job says of it is for that job.
        let idle = match self.job {
            true => self.modes.idle,
            false => self.profile.idle,
        };
        let (waited, idle) = (
            now.wrapping_sub(self.since),
            (idle.min(IDLE) * 1000.0) as u32,
        );
        let is_late = waited >= idle;
        let bed_rests = if waited >= idle + BED_WAITS {
            0.0
        } else {
            self.bed_rests
        };
        self.tired = is_late && self.state == State::Idle;
        if is_late {
            match self.state {
                State::Idle => {
                    let bed = self.heaters[BED].map_or(0.0, |bed| bed.target());
                    let rests = bed_rests.min(bed);
                    if rests > 0.0 {
                        self.fan = 0.0;
                        for which in 0..HEATERS {
                            let to = if which == BED { rests } else { 0.0 };
                            if let Some(heater) = &mut self.heaters[which]
                                && heater.target() > to
                            {
                                heater.set(to);
                            }
                        }
                    } else {
                        // Nobody has to say it again to have it stay off.
                        let was = self.bed_rests;
                        self.all_off();
                        self.bed_rests = was;
                    }
                    // Its motors have held for long enough. A nozzle that has gone out of the
                    // way of a print which is to go on stays there.
                    if self.engine.is_done() {
                        self.turning = None;
                        let only = !self.profile.tools.is_mixed();
                        if only && self.may_let_go() && self.put.is_none() && !self.loose {
                            self.let_go();
                        }
                    }
                }
                State::Waiting(_) => {
                    let heaters = self.heaters.iter_mut().zip(&mut self.reheat);
                    for (i, (heater, reheat)) in heaters.enumerate() {
                        let rest = if i == BED { bed_rests } else { 0.0 };
                        // What rests already is no hotter than that.
                        if let Some(heater) = heater
                            && heater.target() > rest
                        {
                            // A bed that has rested was hotter before.
                            *reheat = reheat.max(heater.target());
                            heater.set(rest);
                        }
                    }
                }
                _ => {}
            }
        }
        self.make_changes();
        self.loose &= self.engine.is_still();
        let is_laser = self.tool == Kind::Laser;
        if self.job && is_laser {
            self.burnt = Some(now);
        }
        self.burnt = self.burnt.filter(|burnt| now.wrapping_sub(*burnt) < FUMES);
        let [fan, own] = &mut self.fans;
        let wanted = if is_laser { 0.0 } else { self.fan };
        let nozzle = self.profile.nozzle_fan;
        let warm = self.heaters[NOZZLE].is_some_and(|h| h.target() > 0.0 || h.now() > nozzle.above);
        let is_hot =
            self.heaters[NOZZLE].is_some_and(|h| h.now() > self.profile.more.fan_in_heat[0]);
        let wanted = match is_hot {
            true => wanted.min(self.profile.more.fan_in_heat[1]),
            false => wanted,
        };
        let fan = fan.step(wanted, TICK_MS);
        let is_stopped = matches!(self.state, State::Stopped(_));
        let cools = match nozzle.fan.stopped.filter(|_| is_stopped) {
            Some(speed) => speed,
            None if warm => nozzle.speed,
            None => 0.0,
        };
        let nozzle_fan = own.step(cools, TICK_MS);
        let air = is_laser && self.coolant && !matches!(self.state, State::Waiting(_));
        let around = self.around(looked);
        self.see_to_air(&around);
        let climate = &self.climate;
        let slots = self
            .extras
            .tick(&self.profile.extras, TICK_MS, &around, &self.power, |i| {
                climate.wants(i)
            });
        self.see_to_fans([fan, nozzle_fan]);
        let [fan, nozzle_fan] = match self.cut.last {
            Some(_) => [0.0; 2],
            None => [fan, nozzle_fan],
        };
        let told = |which: usize| {
            let on = self.heaters[which].filter(|_| self.power[which] > 0.0);
            on.map_or(0.0, |heater| heater.target())
        };
        Outputs {
            heat: [self.power[NOZZLE], self.power[BED]],
            bed: told(BED),
            nozzle: told(NOZZLE),
            slots,
            fan,
            nozzle_fan,
            air: match is_laser {
                true if air => 1.0,
                true => self.fan,
                false => 0.0,
            },
            exhaust: self.burnt.is_some(),
            spindle: self.spindle,
            coolant: self.coolant,
            pin_says: self.pin.and_then(|pin| pin.says()),
            busy: self.job,
        }
    }

    /// The chamber.
    fn see_to_air(&mut self, around: &Around) {
        let config = self.profile.more.air;
        if config.is_none() && self.profile.more.numbers == [None; FAN_NUMBERS] {
            return;
        }
        let nozzles = (0..EXTRUDERS).filter_map(|i| self.nozzle_of(i));
        let now = air::Now {
            chamber: config.map_or(0.0, |air| around.temps[usize::from(air.sensor)]),
            bed: [around.temps[BED], around.targets[BED]],
            nozzle: nozzles.fold(0.0, |most: f32, i| most.max(around.temps[i])),
            job: self.job,
            fumes: self.fumes,
        };
        let before = self.climate.hot;
        self.climate.tick(config.as_ref(), &now);
        if self.climate.hot == Hot::FarTooHot {
            if before != Hot::FarTooHot && self.job && self.state != State::Cancelling {
                self.cancel();
            }
            // Whatever somebody asks for: it stays off until that is over.
            self.reheat = [0.0; HEATERS];
            for heater in self.heaters.iter_mut().flatten() {
                heater.set(0.0);
            }
            self.power = [0.0; HEATERS];
        }
    }

    /// Whether the fans turn that should. `own` is what the part's and the nozzle's own get.
    fn see_to_fans(&mut self, own: [f32; 2]) {
        if self.turns == [UNKNOWN; FANS] {
            return;
        }
        let mut shares = [0.0; FANS];
        shares[..2].copy_from_slice(&own);
        for (i, share) in shares[2..].iter_mut().enumerate() {
            *share = self.extras.gets(i);
        }
        let sure = self.profile.more.sure;
        let Some(found @ 0..=1) = self.turning_fans.tick(&shares, &self.turns, sure) else {
            return;
        };
        if self.job && matches!(self.state, State::Running | State::Homing) {
            self.pause_soon(Reason::Still(found as u8));
        }
        if found == 1 {
            let nozzle = self.nozzle();
            // It is hot again when somebody has it go on.
            if let Some(heater) = &mut self.heaters[nozzle] {
                let was = heater.target();
                heater.set(0.0);
                if self.job && was > 0.0 {
                    self.reheat[nozzle] = was;
                }
            }
        }
    }

    /// Says how fast the fans turn that say so: [`UNKNOWN`], or one more than so many turns a minute.
    pub fn set_turns(&mut self, turns: &[u16; FANS]) {
        self.turns = *turns;
    }

    /// The heaters that are to be off now, as bits: `[homing_heaters]`.
    fn hushed(&self) -> u16 {
        if self.cut.last.is_some() {
            // All that there still is, is for the motors.
            return u16::MAX;
        }
        let (Some([heaters, motors]), Some(seek)) = (self.profile.more.hushes, &self.seek) else {
            return 0;
        };
        let pulls = self.profile.pulls(seek.axis);
        if u16::from(pulls) & motors != 0 {
            heaters
        } else {
            0
        }
    }

    /// Looks at the heaters, every [`HEAT_STEP`].
    fn look(&mut self, mut readings: [Option<f32>; SENSORS]) {
        for combined in self.profile.more.combined.iter().flatten() {
            readings[usize::from(combined.at)] = combined.reads(&readings);
        }
        if let Some(config) = &self.profile.more.swelling
            && let Some(temp) = readings[usize::from(config.sensor)].filter(|temp| !temp.is_nan())
        {
            self.swells.read(config, temp, HEAT_STEP);
        }
        if let Some(bed) = readings[BED].filter(|bed| *bed > 0.0) {
            // Prusa's: some 150 s for 60 °C, and ten minutes for 100.
            let step =
                (0.06 + (100.0 - bed) * 0.0015).max(0.0) * HEAT_STEP * self.profile.more.soaks[0];
            self.soaked = match self.soaked < 0.0 {
                true if bed < ROOM => bed,
                true => ROOM + (bed - ROOM) * 0.7,
                false => self.soaked + (bed - self.soaked).clamp(-step, step),
            };
        }
        let ranges = self.extras.ranges(&self.profile.extras);
        let hushed = self.hushed();
        for i in 0..SENSORS {
            // It has not said anything yet: nobody knows how warm that is, and it gets no power.
            if readings[i].is_some_and(f32::is_nan) {
                if let Some(power) = self.power.get_mut(i) {
                    *power = 0.0;
                }
                continue;
            }
            let Some(Some(heater)) = self.heaters.get_mut(i) else {
                let Some([low, high]) = ranges[i] else {
                    continue;
                };
                let (times, all) = &mut self.odd[i];
                match readings[i].filter(|temp| (low..=high).contains(temp)) {
                    Some(temp) => {
                        self.temps[i] = temp;
                        *all += u16::from(*times > 0);
                        *times = 0;
                    }
                    // Its board has not said yet.
                    None if matches!(self.boards, Boards::Missing(..)) => {}
                    // As with a heater.
                    None => *times = times.saturating_add(1),
                }
                if *times == 4 && !matches!(self.state, State::Stopped(_)) {
                    let fault = match readings[i] {
                        Some(temp) if temp > high => HeatFault::TooHot,
                        _ => HeatFault::Sensor,
                    };
                    self.stop(Fault::Heat(i, fault));
                }
                continue;
            };
            // Nobody knows yet how hot it is, and it cannot be on.
            if matches!(self.boards, Boards::Missing(..)) && readings[i].is_none() {
                self.power[i] = 0.0;
                continue;
            }
            let is_off = hushed >> i & 1 != 0 && !heater.is_tuning();
            match if is_off {
                heater.step_off(readings[i])
            } else {
                heater.step(readings[i])
            } {
                Ok(power) => self.power[i] = power,
                Err(fault) => {
                    self.power[i] = 0.0;
                    if !matches!(self.state, State::Stopped(_)) {
                        self.stop(Fault::Heat(i, fault));
                    }
                }
            }
        }
    }
}

/// By which name a command of Klipper's means a state.
fn mark(words: &Words<'_>) -> u64 {
    match words.value("NAME") {
        Some(name) => name.mark(),
        None => 0,
    }
}

/// Whether a line that makes no sense as G-code is one that Klipper passes over, too: an `M`
/// that nobody knows, with anything behind it.
fn is_passed_over(text: &[u8]) -> bool {
    const KNOWN: [&[u8]; 14] = [
        b"104", b"106", b"107", b"109", b"140", b"190", b"204", b"220", b"221", b"3", b"4", b"5",
        b"6", b"400",
    ];
    let Some((b'M' | b'm', rest)) = text.split_first() else {
        return false;
    };
    let end = rest.iter().position(|b| !b.is_ascii_digit());
    let code = &rest[..end.unwrap_or(rest.len())];
    !code.is_empty() && !KNOWN.contains(&code)
}

/// How the bed leans, as the settings say.
fn tilt_of(profile: &Profile) -> [f64; 3] {
    profile.more.tilt.unwrap_or_default().map(f64::from)
}

/// How the probe feels for something, if a line says otherwise than the settings.
fn how_often(probe: &Probe, words: &Words<'_>) -> Result<How, Trouble> {
    let within = |key, range: RangeInclusive<f32>| -> Result<Option<f32>, Trouble> {
        let number = words.number(key).map_err(|_| Trouble::Unreadable)?;
        let number = number.map(|number| number as f32);
        match number.is_none_or(|number| range.contains(&number)) {
            true => Ok(number),
            false => Err(Trouble::CannotDo),
        }
    };
    let high = within("HORIZONTAL_MOVE_Z", 0.1..=100.0)?;
    let speed = within("PROBE_SPEED", 0.01..=1000.0)?.map(|speed| speed.min(10.0));
    let is = |way| words.value("METHOD").is_some_and(|how| how.is(way));
    let long = match within("SAMPLE_TIME", 0.01..=0.25)? {
        Some(time) => 1000.0 * time,
        None => eddy::LISTENS,
    };
    let (way, usual) = match probe.eddy {
        Some(eddy) if is("tap") => {
            let most = within("TAP_THRESHOLD", 0.0..=1e9)?.unwrap_or(eddy.threshold);
            if most <= 0.0 {
                return Err(Trouble::CannotDo);
            }
            let usual = Samples {
                lift: [4.0, 5.0],
                ..Samples::USUAL
            };
            (Way::Tap(most), usual)
        }
        Some(_) if is("scan") || is("rapid_scan") => {
            let way = match is("scan") {
                true => Way::Scan(long),
                false => Way::Sweep(long),
            };
            return Ok(How {
                way,
                high,
                ..How::usual(Samples {
                    lift: probe.samples.lift,
                    ..Samples::USUAL
                })
            });
        }
        None if probe.weighs => {
            let press = [
                within("TRIGGER_FORCE", 10.0..=250.0)?,
                within("FORCE_SAFETY_LIMIT", 100.0..=10_000.0)?,
                within("TARE_TIME", 0.01..=1.0)?,
            ];
            let press = press.map(Option::unwrap_or_default);
            (Way::Press(press), probe.samples)
        }
        _ => (Way::Usual, probe.samples),
    };
    let count = within("SAMPLES", 1.0..=SAMPLES as f32)?;
    let retries = within("SAMPLES_TOLERANCE_RETRIES", 0.0..=255.0)?;
    let median = words.value("SAMPLES_RESULT");
    let samples = Samples {
        count: count.map_or(usual.count, |count| count as u8),
        lift: [
            within("SAMPLE_RETRACT_DIST", 0.01..=100.0)?.unwrap_or(usual.lift[0]),
            within("LIFT_SPEED", 0.01..=1000.0)?.unwrap_or(usual.lift[1]),
        ],
        tolerance: within("SAMPLES_TOLERANCE", 0.0..=100.0)?.unwrap_or(usual.tolerance),
        retries: retries.map_or(usual.retries, |count| count as u8),
        median: median.map_or(usual.median, |value| value.is("median")),
    };
    Ok(How {
        samples,
        speed,
        high,
        way,
    })
}

/// The part of the bed that a `BED_MESH_CALIBRATE` is about.
pub fn bed_part(bed: BedArea, line: &str) -> Option<BedArea> {
    let words = Words::read(line.as_bytes())?;
    Some(part_of(bed, &words).ok()?.stepped())
}

fn part_of(bed: BedArea, words: &Words<'_>) -> Result<BedArea, Trouble> {
    let pair = |key: &str| -> Result<Option<[f32; 2]>, Trouble> {
        let Some(value) = words.value(key) else {
            return Ok(None);
        };
        let pair = value.numbers::<2>().or_else(|| {
            let one = value.number().ok()?;
            Some([one; 2])
        });
        let pair = pair.ok_or(Trouble::Unreadable)?;
        Ok(Some(pair.map(|number| number as f32)))
    };
    let mut area = bed;
    let mut count = pair("PROBE_COUNT")?;
    if let Some([radius, _]) = pair("MESH_RADIUS")? {
        let middle = pair("MESH_ORIGIN")?.unwrap_or([0.0; 2]);
        area.round = Some(radius);
        area.min = middle.map(|middle| middle - radius);
        area.max = middle.map(|middle| middle + radius);
        count = pair("ROUND_PROBE_COUNT")?.or(count);
    }
    if words.value("MESH_MIN").is_some() {
        area.round = None;
    }
    area.min = pair("MESH_MIN")?.unwrap_or(area.min);
    area.max = pair("MESH_MAX")?.unwrap_or(area.max);
    if let Some(mut count) = count {
        if bed.count[1] == 1 {
            // As many as asked for in the one row that a belt has.
            count[1] = 3.0;
        }
        let least = if area.round.is_some() { 3.0 } else { 2.0 };
        if count.iter().any(|count| *count < least) || !crate::config::fits(count) {
            return Err(Trouble::CannotDo);
        }
        area.count = count.map(|count| count as usize);
    }
    if bed.count[1] == 1 {
        (area.count[1], area.min[1], area.max[1]) = (1, bed.min[1], bed.min[1]);
    }
    if let Some(more) = pair("MESH_PPS")? {
        area.curve.between = more.map(|more| more.clamp(0.0, 50.0) as u8);
    }
    let tension = pair("BICUBIC_TENSION")?.map(|[tension, _]| tension);
    match words.value("ALGORITHM") {
        None => {}
        Some(way) if way.is("bicubic") => {
            area.curve.tension = tension.or(area.curve.tension).or(Some(0.2));
        }
        Some(way) if way.is("lagrange") => area.curve.tension = None,
        Some(_) => return Err(Trouble::CannotDo),
    }
    if let Some([height, _]) = pair("HORIZONTAL_MOVE_Z")?.or(pair("HORIZONTAL_MOVE_Y")?) {
        area.across[0] = height.max(1.0);
    }
    match (0..area.count[1].min(2)).all(|i| area.max[i] - area.min[i] >= 1.0) {
        true => Ok(area),
        false => Err(Trouble::CannotDo),
    }
}
