// SPDX-License-Identifier: AGPL-3.0-or-later

//! Boards of a printer's own, which are Klipper's code for boards (`tools/own-board`), at the
//! other end of a CAN bus or of serial wires that are not there either. Everything takes as long
//! on them as on real ones, and on a bus one frame goes at a time.

use crate::front::Front;
use crate::prusa::{Prusa, made_out};
use hs_boards::{At, Boards, Chip, Frame, Is, Moves, Program, Wires, Wiring, Words};
use hs_cnc::{
    BUTTONS, Colour, Does, FIRST_SWITCHES, FilamentSensor, HEATERS, Heeds, Inputs, MORE_MOTORS,
    MOTORS, Outputs, Settings,
};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Arc;

/// Ticks a second of a board's clock, as it says.
const HERTZ: f64 = 64e6;
/// From this pin on it is no pin, but what a motor is that goes by currents: `board.c`.
const FINE: u8 = 200;
/// What it is called, whose name is none: Klipper makes that out of the chip's own number.
pub const UUID: &str = "ef8cf24c2b30";
/// And the second, whose name is `mainboard`.
pub const MAIN_UUID: &str = "d13b37b7eca8";
/// Frames that the chip keeps to be sent.
const SENDS: usize = 4;
/// Bits of a frame but for its data, with some that have to be put in between.
const AROUND: u32 = 55;
/// How fast a coil swings that is so high over the bed, in Hz: the shape is as of BTT's.
pub fn swings(high: f64) -> f64 {
    3_000_000.0 + 80_000.0 * (-high / 1.2).exp()
}

/// What a load cell counts when nothing pushes on the nozzle.
const RESTS: f64 = 473_299.0;

/// The load cells of a board, the one that feels the bed first.
fn scales_of(board: &hs_boards::Wired) -> impl Iterator<Item = &hs_boards::Cell> {
    let first = board.cell.iter().filter_map(|is| match is {
        Is::Load(cell) => Some(cell),
        Is::Coil(_) => None,
    });
    first.chain(&board.balances)
}
/// Bits a second over USB, as far as anything of that is noticed here.
const USB: u32 = 6_000_000;
/// Which of `hs_cnc::PAIRED` is not taken for an LM75.
const HTU21D: u8 = 1;
/// What a converter reads for ground and for all of the supply of sensors that have one of their
/// own.
const SCALED: [f32; 2] = [45.0, 3920.0];

/// Where the boards are, if they were built.
pub fn built() -> Option<PathBuf> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/own-board");
    let path = std::env::var("OWN_BOARD").unwrap_or(root.into());
    let path = PathBuf::from(path);
    path.join("can").exists().then_some(path)
}

/// The number of a pin.
fn number(name: &str) -> u8 {
    if name == "ADC_TEMPERATURE" {
        return 127;
    }
    let (port, pin) = name[1..].split_at(1);
    (port.as_bytes()[0] - b'A') * 16 + pin.parse::<u8>().expect("a pin")
}

/// What is on a pin that switches something.
#[derive(Clone, Copy, Debug, PartialEq)]
enum On {
    /// The step and the direction of this one of the board's motors.
    Step(usize),
    Dir(usize),
    /// What this one of its jobs does.
    Job(usize),
    /// What switches this one of its motors on.
    Enable(usize),
    /// What says that a pin is to say how fast this fan turns.
    Select(usize),
    /// What holds the head of an INDX in reset.
    Head,
}

/// A pin that switches something.
struct Out {
    pin: u8,
    inverted: bool,
    what: On,
    is: bool,
    /// For how many ticks it was on, and since when it is.
    lit: u64,
    since: Option<u64>,
}

/// What one has said in a while: frames, when which pin changed and to what, and what is for what hangs behind it.
type Said = (Vec<Frame>, Vec<(u64, u8, u8)>, Vec<u8>);

/// One board.
struct Own {
    process: Child,
    to: ChildStdin,
    from: ChildStdout,
    at: At,
    /// How much faster its clock is than it says, and when that began, in microseconds: from
    /// zero, as on a chip that is switched on. It wraps round after a minute.
    drift: f64,
    begun: f64,
    /// It has just started anew.
    anew: bool,
    /// How far it has got, in its ticks.
    until: u64,
    outs: Vec<Out>,
    /// Which sensors its converter reads.
    sensors: Vec<usize>,
    /// And the wires that buttons share, by the names of their pins.
    ladders: Vec<(String, usize)>,
    /// What is at its front.
    front: Option<Front>,
    /// What chips on two wires were told that only listen.
    notes: Option<PathBuf>,
    inputs: [u64; 2],
    analog: [u16; 8],
    held: u16,
    /// How much each of its drivers gives its motor, from 0 to 31.
    gives: [u8; 8],
    /// Where in a round of its magnets each has its motor, of 1024.
    rounds: [u16; 8],
    /// Where in a round each driver has its motor that goes by currents, and the low half of where that is next.
    places: [(Option<u16>, u8); 8],
    /// What its accelerometer has measured, if it has one.
    shook: Option<Vec<[i16; 3]>>,
    /// What its load cells count, the one that feels the bed first: a millisecond ago, and now.
    weighs: [[f64; 2]; 4],
    /// What hangs behind it, if anything does.
    prusa: Option<Prusa>,
    /// What it has said, and is still to go over the bus or its wire.
    says: VecDeque<Frame>,
    /// When its wire is free again, there and back.
    busy: [f64; 2],
    /// What goes to it over that.
    hears: VecDeque<(f64, Frame)>,
    comes: VecDeque<(f64, Frame)>,
    list: Vec<u8>,
}

/// The boards, the ways to them, and what this chip knows of them.
pub struct Sim {
    /// This chip's end.
    pub boards: Boards,
    wiring: Arc<Wiring>,
    settings: Box<Settings>,
    own: Vec<Own>,
    /// Bits a second that the bus really has.
    pub rate: u32,
    sends: VecDeque<Frame>,
    comes: VecDeque<Frame>,
    /// Whether the cables are in, and whether what drives motors has power.
    pub plugged: bool,
    /// See `plugged`.
    pub powered: bool,
    /// What the other channel of a load cell's chip says.
    pub second: i32,
    /// Whether the nozzle's sensor is in.
    pub sensor_in: bool,
    /// The nozzle's sensor if that is another one than the settings say.
    pub other_sensor: Option<hs_cnc::Thermistor>,
    /// How much faster a coil swings as it is warmer, or slower, in Hz.
    pub warmer: f64,
    /// What is on each of its load cells, in grams, how much somebody taps the nozzle, and what
    /// they count for a gram.
    pub on: [f64; hs_cnc::SCALES],
    /// See `on`.
    pub taps: f64,
    /// See `on`.
    pub per_gram: f64,
    heeds: Heeds,
    /// Whether an accelerometer or a load cell that is wired to one is there, and says anything.
    pub has_accelerometer: bool,
    /// Whether those are there that say by two wires how warm it is.
    pub paired_in: bool,
    /// Whether somebody knows what firmware it has that heats the bed from the mains.
    pub knows_firmware: bool,
    /// How fast fans turn that say so with pulses, in turns a minute: `hs_cnc::FANS`.
    pub turns: [f32; hs_cnc::FANS],
    /// What the pins that measure how thick filament is have of their supply.
    pub thick: [f32; 2],
    turned: [f32; hs_cnc::FANS],
    /// Every how manyth frame gets lost, if any do.
    pub loses: Option<u32>,
    frames: u32,
    /// What one of them has not got that it would need.
    pub lacks: Option<String>,
    /// Steps that every motor has made, by which of the machine's it is: forwards less backwards,
    /// and all.
    pub steps: [(i64, u64); MOTORS],
    /// What they have done in this millisecond: at which microsecond, which one, and whether
    /// forwards.
    pub took: Vec<(u32, u8, bool)>,
    /// The same of what went by currents: where in a round it is, from 0 to 1, and by how many steps it went for that.
    pub went: Vec<(u32, u8, Option<f64>, f64)>,
    /// What each one's direction is at.
    dirs: [bool; MOTORS],
    /// The most frames that waited here at once.
    pub waited: usize,
    /// How much of the time the bus has been busy, at most, in any tenth of a second.
    pub busiest: f64,
    /// For how long what waited for a serial wire kept that busy, at most, in milliseconds.
    pub backlog: f64,
    /// All of that, and how many tenths of a second.
    pub busy: (f64, f64),
    used: f64,
}

impl Sim {
    /// What chips of a board that only listen were told by two wires: a line for each time, with
    /// their address first.
    pub fn told(&self, board: usize) -> String {
        let notes = self.own[board].notes.as_ref();
        notes.map_or(String::new(), |path| {
            std::fs::read_to_string(path).expect("it writes that down")
        })
    }

    /// Where in a round of its magnets each driver on a board has its motor, of 1024.
    pub fn rounds(&self, board: usize) -> [u16; 8] {
        self.own[board].rounds
    }

    /// How much each driver on a board gives its motor, from 0 to 31, in the order of its
    /// motors.
    pub fn gives(&self, board: usize) -> [u8; 8] {
        self.own[board].gives
    }

    /// The boards of a machine that is set up like this, and has been on for `ms` milliseconds.
    pub fn new(path: &Path, settings: &Settings, wiring: Wiring, ms: u32) -> Self {
        let wiring = Arc::new(wiring);
        let own = wiring.boards.iter().map(|board| Own::new(path, board, ms));
        Self {
            own: own.collect(),
            boards: Boards::new(&wiring, u64::from(ms) * 1000),
            wiring,
            settings: Box::new(*settings),
            rate: 1_000_000,
            sends: VecDeque::new(),
            comes: VecDeque::new(),
            plugged: true,
            powered: true,
            second: 0,
            sensor_in: true,
            other_sensor: None,
            warmer: 0.0,
            on: [0.0; hs_cnc::SCALES],
            taps: 0.0,
            per_gram: 52.083,
            heeds: Heeds::default(),
            has_accelerometer: true,
            paired_in: true,
            knows_firmware: true,
            turns: [3000.0; hs_cnc::FANS],
            thick: [0.5; 2],
            turned: [0.0; hs_cnc::FANS],
            loses: None,
            frames: 0,
            lacks: None,
            steps: [(0, 0); MOTORS],
            took: Vec::new(),
            went: Vec::new(),
            dirs: [false; MOTORS],
            waited: 0,
            busiest: 0.0,
            busy: (0.0, 0.0),
            backlog: 0.0,
            used: 0.0,
        }
    }

    /// This chip starts anew, and the boards do not.
    pub fn forget(&mut self, now: u32) {
        self.boards = Boards::new(&self.wiring, u64::from(now) * 1000);
        self.sends.clear();
        self.comes.clear();
    }

    /// What is at the front of one of them.
    pub fn front(&mut self) -> Option<&mut Front> {
        self.own.iter_mut().find_map(|own| own.front.as_mut())
    }

    /// See [`Self::prusa`].
    pub fn behind(&self) -> Option<&Prusa> {
        self.own.iter().find_map(|own| own.prusa.as_ref())
    }

    /// What hangs behind one of them.
    pub fn prusa(&mut self) -> Option<&mut Prusa> {
        self.own.iter_mut().find_map(|own| own.prusa.as_mut())
    }

    /// The switches and the sensors, as they are at the moment; and what is known of them here.
    /// `at_end` is for which of X, Y and Z the head has been stopped by the machine's end.
    pub(crate) fn look(
        &mut self,
        ms: u32,
        inputs: &mut Inputs,
        temps: [f32; HEATERS],
        at_end: [bool; 3],
    ) {
        let closes = self.settings.closes;
        let more = self.settings.profile.closes_more();
        let probe_is_z = self.settings.profile.probe_is_z();
        let mut home = inputs.home;
        let mut probe = inputs.probe;
        if probe_is_z {
            probe = home[2];
            home[2] = false;
        }
        let pressed = [
            home[0],
            home[1],
            home[2],
            probe,
            match self.settings.profile.sensor {
                FilamentSensor::Wheel(_) => inputs.wheel,
                _ => !inputs.no_filament,
            },
            inputs.presses.0,
        ];
        for (own, board) in self.own.iter_mut().zip(&self.wiring.boards) {
            let mut sensors = own.sensors.iter().enumerate();
            let mut known: Vec<&str> = Vec::new();
            for (_, k) in &own.ladders {
                // Nobody presses.
                own.analog[*k] = 4095;
            }
            for job in &board.jobs {
                if job.pin.name.contains(':') && job.converter.is_none() {
                    continue;
                }
                match job.does {
                    Does::Feels(at) if let Some(ohms) = job.ohms => {
                        if !known.contains(&&*job.pin.name) {
                            known.push(&job.pin.name);
                            sensors.next();
                        }
                        let button = usize::from(at) - FIRST_SWITCHES - MORE_MOTORS;
                        if inputs.buttons[button] {
                            let is = (ohms.is[0] + ohms.is[1]) / 2.0;
                            let share = is / (is + ohms.pullup);
                            let mut all = own.ladders.iter();
                            let on = all.find(|(pin, _)| *pin == job.pin.name);
                            own.analog[on.expect("it is there").1] = (share * 4095.0) as u16;
                        }
                    }
                    Does::Gauges(which) => {
                        if let Some((k, _)) = sensors.next() {
                            own.analog[k] = (self.thick[usize::from(which)] * 4095.0) as u16;
                        }
                    }
                    Does::Reads(..) if let Some(converter) = &job.converter => {
                        let Some((k, at)) = sensors.next() else {
                            continue;
                        };
                        let share = job.sensor.share_at(temps[*at]);
                        let is = (share / converter.how.share).round() as u16;
                        own.analog[k] = if converter.how.is_short { is << 4 } else { is };
                    }
                    Does::Turns(fan, pulses) => {
                        let fan = usize::from(fan);
                        let selects = |out: &&Out| out.what == On::Select(fan);
                        let is_it = own.outs.iter().find(selects);
                        if is_it.is_some_and(|out| out.is == out.inverted) {
                            continue;
                        }
                        let turned = &mut self.turned[fan];
                        *turned = (*turned + self.turns[fan] / 60_000.0).fract();
                        let high = (*turned * 2.0 * f32::from(pulses)) as u32 % 2;
                        let pin = number(&job.pin.name);
                        let to = &mut own.inputs[usize::from(pin / 64)];
                        *to = *to & !(1 << (pin % 64)) | u64::from(high) << (pin % 64);
                    }
                    Does::Feels(at) if let Some(range) = job.range => {
                        let pressed =
                            match usize::from(at).checked_sub(FIRST_SWITCHES + MORE_MOTORS) {
                                Some(button) => inputs.buttons[button],
                                None => pressed[usize::from(at)],
                            };
                        let share = if pressed { range[1] / 2.0 } else { 0.5 };
                        if let Some((k, _)) = sensors.next() {
                            own.analog[k] = (share * 4095.0) as u16;
                        }
                    }
                    Does::Feels(at) => {
                        let i = usize::from(at);
                        if board.stalls.get(i).is_some_and(Option::is_some) {
                            continue;
                        }
                        let (pressed, closes) = match i.checked_sub(FIRST_SWITCHES) {
                            None if i == 3 && probe_is_z => (pressed[3], closes[2]),
                            None => (pressed[i], closes[i]),
                            Some(more_of) => (
                                match more_of.checked_sub(MORE_MOTORS) {
                                    Some(button) if button < BUTTONS => inputs.buttons[button],
                                    Some(feeler) => inputs.feels[feeler - BUTTONS],
                                    None => inputs.more[more_of],
                                },
                                more[more_of],
                            ),
                        };
                        let pin = number(&job.pin.name);
                        let bit = 1 << (pin % 64);
                        let to = &mut own.inputs[usize::from(pin / 64)];
                        let low = pressed == closes;
                        *to = *to & !bit | if low { 0 } else { bit };
                    }
                    Does::Reads(..) => {
                        // What it is measured by, if that is not the board's own supply.
                        let ends = match job.scaled {
                            Some(_) => {
                                for end in [SCALED[1], SCALED[0]] {
                                    if let Some((k, _)) = sensors.next() {
                                        own.analog[k] = end as u16;
                                    }
                                }
                                SCALED
                            }
                            None => [0.0, 4095.0],
                        };
                        let Some((k, at)) = sensors.next() else {
                            continue;
                        };
                        let share = match *at == 0 && !self.sensor_in {
                            true => 1.0,
                            false => match self.other_sensor.filter(|_| *at == 0) {
                                Some(sensor) => sensor.share_at(temps[0]),
                                None => job.sensor.share_at(temps[*at]),
                            },
                        };
                        own.analog[k] = match job.sensor.is_chip() {
                            // The first of what it says. One that is off says nothing.
                            Some(_) if *at == 0 && !self.sensor_in => 0,
                            Some(kind) => (share as u32 >> [16, 8, 0, 0][usize::from(kind)]) as u16,
                            None => (ends[0] + share * (ends[1] - ends[0])).round() as u16,
                        };
                    }
                    Does::Speaks(..) => {
                        let Some((k, at)) = sensors.next() else {
                            continue;
                        };
                        let temp = temps[*at];
                        own.analog[k] = match job.paired {
                            _ if !self.paired_in => u16::MAX,
                            Some((HTU21D, ..)) => ((temp + 46.85) / 0.002_681).round() as u16,
                            _ => ((temp * 2.0).round() as i16 * 128) as u16,
                        };
                    }
                    Does::Warms(..) => {
                        // 40 °C, as this chip has written that down.
                        if let Some((k, _)) = sensors.next() {
                            own.analog[k] = 943 + (1191 - 943) / 8;
                        }
                    }
                    _ => {}
                }
            }
            own.held = 0;
            let drivers = board.motors.iter().filter(|motor| motor.driver.is_some());
            for (i, motor) in drivers.enumerate() {
                if at_end.get(usize::from(motor.axis)) == Some(&true) {
                    own.held |= 1 << i;
                }
            }
        }
        let now = u64::from(ms) * 1000;
        self.boards.look(now, (closes, &more), probe_is_z, inputs);
    }

    /// What this chip knows of what their sensors read.
    pub(crate) fn read(&self, ms: u32, readings: &mut [Option<f32>]) {
        // Nobody knows before they have said so.
        for at in self.own.iter().flat_map(|own| &own.sensors) {
            if let Some(reading) = readings.get_mut(*at) {
                *reading = None;
            }
        }
        self.boards.read(u64::from(ms) * 1000, readings);
    }

    /// What an accelerometer measures in this millisecond.
    pub(crate) fn shook(&mut self, samples: &[[i16; 3]]) {
        for shook in self.own.iter_mut().filter_map(|own| own.shook.as_mut()) {
            shook.extend(samples);
        }
        if let Some(head) = self.prusa().and_then(|it| it.head.as_mut()) {
            // As an ADXL345 has it.
            let all = samples.iter();
            let all: Vec<_> = all
                .map(|[x, y, z]| {
                    [
                        f64::from(*x) * 3.774,
                        f64::from(*y) * 3.774,
                        f64::from(*z) * 3.906,
                    ]
                })
                .collect();
            head.shook(&all);
        }
    }

    /// How hard the nozzle is pushed at the moment, in grams, and how high a coil beside it is over
    /// the bed.
    pub(crate) fn pushed(&mut self, grams: f64, high: f64) {
        for (own, board) in self.own.iter_mut().zip(&self.wiring.boards) {
            let counts = match &board.cell {
                // Pushing it up lowers what it says, as on Prusa's.
                Some(Is::Load(_)) => Some(RESTS - (grams + self.taps) * self.per_gram),
                Some(Is::Coil(coil)) => Some((swings(high) + self.warmer) / coil.per_count()),
                None => None,
            };
            let on = scales_of(board).map(|cell| self.on[usize::from(cell.which)]);
            let on = on.map(|grams| RESTS + grams * self.per_gram);
            let all = counts
                .into_iter()
                .chain(on.skip(usize::from(matches!(board.cell, Some(Is::Load(_))))));
            for (weighs, counts) in own.weighs.iter_mut().zip(all) {
                *weighs = [weighs[1], counts.clamp(-8_388_608.0, 67_108_863.0)];
            }
        }
    }

    pub(crate) fn set(&mut self, ms: u32, outputs: &Outputs, holds: bool) {
        self.boards.set(u64::from(ms) * 1000, outputs, holds);
    }

    /// Tells the lights that are on them.
    pub(crate) fn set_drive(&mut self, drive: &hs_cnc::Drive) {
        self.boards.set_drive(drive);
    }

    pub(crate) fn set_light(&mut self, colour: &Colour) {
        self.boards.set_light(colour);
    }

    /// The share of the last tenth of a second that something was on, if it is on one of them:
    /// a heater, by which of the machine's it is.
    pub(crate) fn heated(&mut self) -> [Option<f32>; HEATERS] {
        let mut out = [None; HEATERS];
        for (own, board) in self.own.iter_mut().zip(&self.wiring.boards) {
            let until = own.until;
            for one in &mut own.outs {
                let On::Job(job) = one.what else { continue };
                if let Some(since) = &mut one.since {
                    // A pin may change a little after that.
                    one.lit += until.saturating_sub(core::mem::replace(since, until));
                }
                let share = core::mem::take(&mut one.lit) as f32 / (0.1 * HERTZ as f32);
                let at = match board.jobs[job].does {
                    Does::Heats(at) => usize::from(at),
                    Does::Slot {
                        at, heats: true, ..
                    } => {
                        let mut all = self.settings.profile.extras.all.iter().flatten();
                        let Some(heater) = all.find_map(|extra| match extra.what {
                            hs_cnc::What::Heater(heater, slot) if slot == at => Some(heater),
                            _ => None,
                        }) else {
                            continue;
                        };
                        usize::from(heater)
                    }
                    _ => continue,
                };
                out[at] = Some(share);
            }
        }
        out
    }

    /// Whether what does this is on, if there is one.
    pub fn is_on(&self, does: impl Fn(&Does) -> bool) -> Option<bool> {
        self.own
            .iter()
            .zip(&self.wiring.boards)
            .find_map(|(own, board)| {
                let mut outs = own.outs.iter();
                outs.find_map(|out| match out.what {
                    On::Job(job) if does(&board.jobs[job].does) => Some(out.is != out.inverted),
                    _ => None,
                })
            })
    }

    /// Whether the motor with these steps holds.
    pub fn holds(&self, axis: u8) -> Option<bool> {
        self.own
            .iter()
            .zip(&self.wiring.boards)
            .find_map(|(own, board)| {
                let mut outs = own.outs.iter();
                outs.find_map(|out| match out.what {
                    On::Enable(motor) if board.motors[motor].axis == axis => {
                        Some(out.is != out.inverted)
                    }
                    _ => None,
                })
            })
    }

    pub(crate) fn play(
        &mut self,
        ms: u32,
        behind: u32,
        words: &[u16],
        near: bool,
        (arms, heeds): (Option<u8>, Heeds),
        moves: Moves,
    ) {
        self.heeds = heeds;
        let now = u64::from(ms) * 1000;
        self.boards
            .play(now, u64::from(ms + behind) * 1000, words, moves);
        self.tend(now, near, arms);
    }

    /// What this chip does about it every now and then.
    fn tend(&mut self, now: u64, near: bool, arms: Option<u8>) {
        while let Some(frame) = self.comes.pop_front() {
            self.boards.hear(now, &frame);
        }
        for (i, own) in self.own.iter_mut().enumerate() {
            let Some(board) = self.boards.board(i) else {
                continue;
            };
            while own.comes.front().is_some_and(|(at, _)| *at <= now as f64)
                && let Some((_, frame)) = own.comes.pop_front()
            {
                board.hear(now, &frame.data[..usize::from(frame.len)]);
            }
            if let Some((at, bytes)) = board.piece() {
                if at == 0 {
                    own.list.clear();
                }
                own.list.extend_from_slice(bytes);
                let is_all = bytes.is_empty();
                board.took();
                if is_all {
                    let words = Words::read(&own.list);
                    let program = words.map(|words| Program::new(&self.wiring.boards[i], &words));
                    if let Some(Err(why)) = &program {
                        self.lacks = Some(why.clone());
                    }
                    let program = program.and_then(Result::ok).map(Box::new);
                    board.set_program(now, program);
                }
            }
        }
        // Somebody knows what firmware it has.
        if let Some(salt) = self.boards.wants().filter(|_| self.knows_firmware) {
            self.boards.made_out(salt, Some(made_out(salt.salt)));
        }
        self.boards.tend(now, near, arms, self.heeds);
        // The chip sends those that wait in any order, so there are no more before all are gone.
        if self.sends.is_empty() {
            for _ in 0..SENDS {
                self.sends.extend(self.boards.say(now));
            }
        }
        for (i, own) in self.own.iter_mut().enumerate() {
            let baud = match own.at {
                At::Can(_) => continue,
                At::Serial(_, baud) => baud,
                At::Usb(_) => USB,
            };
            let Some(board) = self.boards.board(i) else {
                continue;
            };
            // What the chip keeps goes out at the pace of the wire.
            own.busy[0] = own.busy[0].max(now as f64);
            while own.busy[0] < now as f64 + 1500.0
                && let Some((data, len)) = board.say(now)
            {
                own.busy[0] += len as f64 * 1e7 / f64::from(baud);
                let len = len as u8;
                own.hears
                    .push_back((own.busy[0], Frame { id: 0, data, len }));
            }
            if matches!(own.at, At::Serial(..)) {
                let waits = (own.busy[0] - now as f64) / 1000.0;
                self.backlog = self.backlog.max(waits);
            }
        }
    }

    /// Goes on by a millisecond, and notes what the motors on boards do in it. In these pulses
    /// is only left what is for the others.
    pub(crate) fn run(&mut self, ms: u32, words: &mut [u16], near: bool, arms: Option<u8>) {
        let takes = *self.boards.takes();
        for (axis, taken) in takes.motors.into_iter().enumerate() {
            if taken {
                words
                    .iter_mut()
                    .for_each(|word| *word &= !(3 << (2 * axis)));
            }
        }
        self.took.clear();
        self.went.clear();
        for own in &mut self.own {
            let weighs = own.weighs[0];
            if let Some(prusa) = &mut own.prusa {
                prusa.run(f64::from(ms) * 1000.0, weighs);
            }
            if let Some(front) = &mut own.front {
                let is = front.step();
                for (i, pin) in front
                    .pins
                    .into_iter()
                    .enumerate()
                    .filter(|(_, pin)| *pin < 128)
                {
                    let word = &mut own.inputs[usize::from(pin / 64)];
                    let bit = 1 << (pin % 64);
                    *word = if is >> i & 1 != 0 {
                        *word | bit
                    } else {
                        *word & !bit
                    };
                }
            }
        }
        let start = f64::from(ms) * 1000.0;
        let mut at = 0.0;
        let mut looked = false;
        let mut quiet = false;
        while at < 1000.0 {
            if at >= 500.0 && !core::mem::replace(&mut looked, true) {
                self.tend(ms as u64 * 1000 + at as u64, near, arms);
            }
            // The next frame, if there is one: who has the lowest number goes first.
            let mut frame = self.sends.front().map(|frame| (frame.id, None));
            for (i, own) in self.own.iter().enumerate() {
                if let (At::Can(_), Some(says)) = (&own.at, own.says.front())
                    && frame.is_none_or(|(id, _)| says.id < id)
                {
                    frame = Some((says.id, Some(i)));
                }
            }
            let frame = frame.and_then(|(_, from)| {
                let frame = match from {
                    None => self.sends.pop_front(),
                    Some(i) => self.own[i].says.pop_front(),
                };
                Some((from, frame?))
            });
            let bits = AROUND + 9 * frame.map_or(8, |(_, frame)| u32::from(frame.len));
            let mut takes = f64::from(bits) * 1e6 / f64::from(self.rate);
            if frame.is_some() {
                self.used += takes.min(1000.0 - at);
            } else if quiet {
                // Nobody says anything. It is looked at less often then, which is slower to
                // answer than a real one is.
                takes = takes.max(250.0);
            }
            let end = (at + takes).min(1000.0);
            quiet = frame.is_none();
            let arrives = frame.is_some() && self.arrives();
            for i in 0..self.own.len() {
                let mut heard = Vec::new();
                match self.own[i].at {
                    At::Can(_) => {
                        if let Some((from, frame)) = frame
                            && from != Some(i)
                            && arrives
                        {
                            heard.push(frame);
                        }
                    }
                    _ => {
                        while let Some((when, frame)) = self.own[i].hears.front().copied()
                            && when < start + end
                        {
                            self.own[i].hears.pop_front();
                            if self.plugged {
                                heard.push(frame);
                            }
                        }
                    }
                }
                let own = &mut self.own[i];
                let from = own.ticks(start + at);
                let until = own.ticks(start + end);
                let weighs = own.weighs.map(|[before, now]| {
                    [at, end].map(|at| (now + (now - before) * at / 1000.0) as i32)
                });
                let there = (self.powered, self.has_accelerometer);
                let comes = own.prusa.as_mut().and_then(|it| it.says(start + at));
                let (frames, events, says) =
                    own.exchange((from, until), &heard, there, (weighs, self.second), comes);
                if let Some(prusa) = own.prusa.as_mut().filter(|_| !says.is_empty()) {
                    prusa.hear(start + end, &says);
                }
                if core::mem::take(&mut own.anew) {
                    own.begun = start + end;
                }
                let baud = match own.at {
                    At::Can(_) => 0,
                    At::Serial(_, baud) => baud,
                    At::Usb(_) => USB,
                };
                for frame in frames {
                    quiet = false;
                    if baud == 0 {
                        own.says.push_back(frame);
                        continue;
                    }
                    own.busy[1] = own.busy[1].max(start + at);
                    own.busy[1] += f64::from(frame.len) * 1e7 / f64::from(baud);
                    if self.plugged {
                        own.comes.push_back((own.busy[1], frame));
                    }
                }
                let from = own.ticks(start);
                for (when, pin, value) in events {
                    let us = when.saturating_sub(from) as f64 / (HERTZ * 1e-6);
                    if pin >= FINE {
                        self.goes(i, us as usize, pin - FINE, value);
                        continue;
                    }
                    self.changed(i, when, us as usize, pin, value != 0);
                }
            }
            if let Some((Some(_), frame)) = frame
                && arrives
            {
                self.comes.push_back(frame);
            }
            at = end;
        }
        if ms.is_multiple_of(100) {
            let used = core::mem::take(&mut self.used) / 1e5;
            self.busiest = self.busiest.max(used);
            self.busy.0 += used;
            self.busy.1 += 1.0;
        }
        self.waited = self.waited.max(self.comes.len());
    }

    /// Whether a frame gets there.
    fn arrives(&mut self) -> bool {
        self.frames += 1;
        let lost = self.loses.is_some_and(|n| self.frames.is_multiple_of(n));
        self.plugged && self.boards.rate() == Some(self.rate) && !lost
    }

    /// A driver has begun to pass on currents, or to go by steps again, or its motor is somewhere else in a round now.
    fn goes(&mut self, i: usize, us: usize, pin: u8, value: u8) {
        let mut motors = self.wiring.boards[i].motors.iter();
        let motor = motors.by_ref().filter(|motor| motor.driver.is_some());
        let Some(motor) = motor.into_iter().nth(usize::from(pin % 8)) else {
            return;
        };
        let place = &mut self.own[i].places[usize::from(pin % 8)];
        let us = us.min(999) as u32;
        match pin / 8 {
            0 => {
                place.0 = None;
                if value == 0 {
                    self.went.push((us, motor.number, None, 0.0));
                }
            }
            1 => place.1 = value,
            _ => {
                let at = u16::from_le_bytes([place.1, value]);
                let before = place.0.replace(at).unwrap_or(at);
                let by = f64::from(at.wrapping_sub(before) as i16) / 1024.0;
                // As Klipper has it, a pin that is high goes down.
                let by = if motor.dir.inverted { by } else { -by };
                let round = Some(f64::from(at) / 65536.0);
                self.went.push((us, motor.number, round, by));
            }
        }
    }

    fn changed(&mut self, i: usize, when: u64, us: usize, pin: u8, value: bool) {
        let board = &self.wiring.boards[i];
        for out in self.own[i].outs.iter_mut().filter(|out| out.pin == pin) {
            out.is = value;
            let is_on = value != out.inverted;
            match out.what {
                On::Step(motor) if is_on => {
                    let motor = &board.motors[motor];
                    let number = usize::from(motor.number);
                    let forwards = self.dirs[number] != motor.dir.inverted;
                    let steps = &mut self.steps[number];
                    steps.0 += if forwards { 1 } else { -1 };
                    steps.1 += 1;
                    self.took.push((us.min(999) as u32, motor.number, forwards));
                }
                On::Dir(motor) => {
                    self.dirs[usize::from(board.motors[motor].number)] = value;
                }
                On::Head => {
                    let head = self.own[i].prusa.as_mut().and_then(|it| it.head.as_mut());
                    if let Some(head) = head {
                        head.hold(is_on);
                    }
                    return;
                }
                On::Job(_) if is_on => out.since = out.since.or(Some(when)),
                On::Job(_) => {
                    if let Some(since) = out.since.take() {
                        out.lit += when.saturating_sub(since);
                    }
                }
                _ => {}
            }
        }
    }
}

impl Own {
    fn new(path: &Path, board: &hs_boards::Wired, ms: u32) -> Self {
        // Of a board on a CAN bus the simulated chip's name makes its number.
        let name = match board.at {
            At::Can(uuid) if hex(uuid) == MAIN_UUID => "mainboard",
            _ => "a board that is not there",
        };
        let mut arguments = vec![name.to_string()];
        let mut sensors = Vec::new();
        let mut ladders: Vec<(String, usize)> = Vec::new();
        for job in &board.jobs {
            if job.pin.name.contains(':') && job.converter.is_none() {
                continue;
            }
            if job.ohms.is_some() {
                if ladders.iter().all(|(pin, _)| *pin != job.pin.name) {
                    arguments.push(format!("adc={}", number(&job.pin.name)));
                    ladders.push((job.pin.name.clone(), sensors.len()));
                    sensors.push(usize::MAX);
                }
                continue;
            }
            if let (Does::Reads(at, _), Some(converter)) = (job.does, &job.converter) {
                let which = converter.how.how >> 12 & 7;
                arguments.push(format!("volts={},{which}", converter.pair.address));
                sensors.push(usize::from(at));
                continue;
            }
            if let Some((pins, _)) = &job.scaled {
                arguments.extend(pins.iter().map(|pin| format!("adc={}", number(&pin.name))));
                // None of the machine's.
                sensors.extend([usize::MAX; 2]);
            }
            if let (Does::Speaks(at, _), Some((kind, _, pair))) = (job.does, &job.paired) {
                let is_htu = u8::from(*kind == HTU21D);
                arguments.push(format!("warm={is_htu},{}", pair.address));
                sensors.push(usize::from(at));
            }
            if job.range.is_some() || matches!(job.does, Does::Gauges(_)) {
                arguments.push(format!("adc={}", number(&job.pin.name)));
                sensors.push(usize::MAX);
            }
            if let Does::Reads(at, _) | Does::Warms(at, _) = job.does {
                let pin = number(&job.pin.name);
                arguments.push(match job.sensor.is_chip() {
                    Some(kind) => format!("heat={kind},{pin}"),
                    None => format!("adc={pin}"),
                });
                sensors.push(usize::from(at));
            }
        }
        for (i, motor) in board.motors.iter().enumerate() {
            let Some(driver) = &motor.driver else {
                continue;
            };
            let stalls = board.stalls.iter().position(|at| *at == Some(i as u8));
            let diag = board
                .jobs
                .iter()
                .find(|job| matches!(job.does, Does::Feels(at) if Some(usize::from(at)) == stalls));
            let diag = diag.map_or(String::new(), |job| format!(",{}", number(&job.pin.name)));
            arguments.push(match &driver.wires {
                Wires::Uart {
                    rx,
                    address,
                    select,
                    ..
                } => {
                    let diag = if diag.is_empty() { ",255" } else { &diag };
                    let select = select.first().map_or(String::new(), |by| {
                        format!(",{},{}", number(&by.name), u8::from(!by.inverted))
                    });
                    format!("uart={},{address}{diag}{select}", number(&rx.name))
                }
                Wires::Spi { cs, soft, .. } => {
                    let [miso, mosi, clock] = match soft {
                        Some(soft) => [0, 1, 2].map(|i| number(&soft[i].name)),
                        None => [126, 125, 124],
                    };
                    let kind = hs_boards::KINDS[usize::from(driver.registers.kind)];
                    let kind = match kind {
                        "tmc2660" => "short",
                        "tmc5262" => "clocked",
                        _ => "spi",
                    };
                    format!("{kind}={},{clock},{mosi},{miso}{diag}", number(&cs.name))
                }
            });
            let pins = [&motor.step, &motor.dir].map(|pin| number(&pin.name));
            arguments.push(format!("steps={},{}", pins[0], pins[1]));
            for one in &board.angles {
                if let (true, Wires::Spi { cs, .. }) = (one.motor == Some(motor.number), &one.wires)
                {
                    arguments.push(format!("angle={},{}", one.kind, number(&cs.name)));
                }
            }
        }
        for one in &board.shakes {
            let (cs, address) = match &one.wires {
                Ok(Wires::Spi { cs, soft: None, .. }) => (number(&cs.name), 0),
                Err(pair) if pair.soft.is_none() => (255, pair.address),
                _ => continue,
            };
            arguments.push(format!("shakes={},{cs},{address}", one.kind));
        }
        if let Some(Is::Coil(coil)) = &board.cell {
            let ready = coil.ready.as_ref().map_or(0, |pin| number(&pin.name));
            arguments.push(format!("coil={},{ready}", coil.pair.address));
        }
        for cell in scales_of(board) {
            let (kind, clock, inputs) = match &cell.chip {
                Chip::Hx(_, clock, _) => (0, clock, 0),
                Chip::Cs(_, clock, _) => (1, clock, 0),
                Chip::Ads1220(Wires::Spi { cs, .. }, ..) => (2, cs, 0),
                Chip::Ads131(Wires::Spi { cs, .. }, _, _, [_, inputs]) => (3, cs, *inputs),
                _ => continue,
            };
            let Some(data) = cell.chip.data() else {
                continue;
            };
            let [data, clock] = [data, clock].map(|pin| number(&pin.name));
            let hertz = cell.hertz as u32;
            arguments.push(format!("cell={kind},{data},{clock},{hertz},{inputs}"));
        }
        let glows = board
            .glows
            .iter()
            .filter_map(|glow| glow.wires.as_ref().err());
        let pairs = glows.chain(board.expanders.iter().map(|chip| &chip.pair));
        let pots = board.pots.iter().filter_map(|pot| pot.wires.as_ref().err());
        let pairs = pairs.chain(pots);
        let told: Vec<String> = pairs
            .map(|pair| format!("notes={}", pair.address))
            .collect();
        let notes = (!told.is_empty()).then(|| {
            static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let which = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let name = format!("notes-{}-{which}", std::process::id());
            let path = std::env::temp_dir().join(name);
            arguments.push(format!("log={}", path.display()));
            arguments.extend(told);
            path
        });
        let front = board.front.as_ref().map(|front| {
            let (front, argument) = Front::new(front, number);
            arguments.push(argument);
            front
        });
        let kind = match board.at {
            At::Can(_) => "can",
            _ => "serial",
        };
        let mut process = Command::new(path.join(kind))
            .args(&arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the board runs");
        let mut outs = Vec::new();
        let mut add = |pin: &hs_boards::Pin, what: On| {
            outs.push(Out {
                pin: number(&pin.name),
                inverted: pin.inverted,
                what,
                is: pin.inverted,
                lit: 0,
                since: None,
            });
        };
        for (i, motor) in board.motors.iter().enumerate() {
            add(&motor.step, On::Step(i));
            add(&motor.dir, On::Dir(i));
            if let Some(enable) = &motor.enable {
                add(enable, On::Enable(i));
            }
        }
        if let Some((reset, _)) = &board.head {
            add(reset, On::Head);
        }
        // A chip on two wires has no pin of its own.
        let jobs = board.jobs.iter().enumerate();
        for (i, job) in jobs.filter(|(_, job)| {
            !matches!(&*job.pin.name, "" | "indx_head") && !job.pin.name.contains(':')
        }) {
            if let (Does::Turns(fan, _), Some(select)) = (job.does, &job.select) {
                add(select, On::Select(usize::from(fan)));
            }
            if !matches!(job.does, Does::Turns(..)) {
                add(&job.pin, On::Job(i));
            }
        }
        Self {
            to: process.stdin.take().expect("it is there"),
            from: process.stdout.take().expect("it is there"),
            process,
            at: board.at.clone(),
            drift: 37e-6,
            begun: f64::from(ms) * 1000.0,
            anew: false,
            until: 0,
            outs,
            sensors,
            ladders,
            front,
            notes,
            inputs: [u64::MAX; 2],
            analog: [4095; 8],
            held: 0,
            gives: [0; 8],
            rounds: [0; 8],
            places: [(None, 0); 8],
            shook: (!board.shakes.is_empty()).then(Vec::new),
            weighs: [[RESTS; 2]; 4],
            prusa: board.behind.as_ref().map(|it| {
                let mut prusa = Prusa::new(it.set.bed);
                prusa.head = board.head.as_ref().map(|_| Default::default());
                prusa.coil = it.set.coil.then(Default::default);
                prusa
            }),
            says: VecDeque::new(),
            busy: [0.0; 2],
            hears: VecDeque::new(),
            comes: VecDeque::new(),
            list: Vec::new(),
        }
    }

    fn ticks(&self, us: f64) -> u64 {
        ((us - self.begun).max(0.0) * HERTZ * 1e-6 * (1.0 + self.drift)) as u64
    }

    fn exchange(
        &mut self,
        (from, until): (u64, u64),
        heard: &[Frame],
        (powered, has_accelerometer): (bool, bool),
        (weighs, second): ([[i32; 2]; 4], i32),
        comes: Option<Vec<u8>>,
    ) -> Said {
        let mut out = Vec::new();
        out.extend(from.to_le_bytes());
        out.extend(until.to_le_bytes());
        self.inputs
            .iter()
            .for_each(|is| out.extend(is.to_le_bytes()));
        self.analog
            .iter()
            .for_each(|is| out.extend(is.to_le_bytes()));
        out.extend(self.held.to_le_bytes());
        out.push(u8::from(powered));
        let shook = self.shook.iter_mut().flat_map(core::mem::take);
        let shook: Vec<_> = shook.filter(|_| has_accelerometer).collect();
        out.push(if has_accelerometer {
            shook.len() as u8
        } else {
            255
        });
        let shook = shook.into_iter().flatten();
        shook.for_each(|is| out.extend(is.to_le_bytes()));
        weighs
            .iter()
            .flatten()
            .for_each(|is| out.extend(is.to_le_bytes()));
        out.extend(second.to_le_bytes());
        out.push(comes.as_ref().map_or(255, |it| it.len() as u8));
        out.extend(comes.unwrap_or_default());
        out.push(heard.len() as u8);
        for frame in heard {
            out.extend(frame.id.to_le_bytes());
            out.push(frame.len);
            out.extend(frame.data);
        }
        self.to.write_all(&out).expect("the board is there");
        self.until = until;
        let mut count = [0; 1];
        self.from.read_exact(&mut count).expect("the board answers");
        let mut frames = Vec::new();
        if count[0] == 255 {
            // Its pins do nothing any more, and a resistor turns off what they switched.
            count[0] = 0;
            for out in &mut self.outs {
                (out.is, out.since) = (out.inverted, None);
            }
            self.anew = true;
        }
        for _ in 0..count[0] {
            let mut bytes = [0; 11];
            self.from.read_exact(&mut bytes).expect("a frame");
            let mut data = [0; 8];
            data.copy_from_slice(&bytes[3..]);
            frames.push(Frame {
                id: u16::from_le_bytes([bytes[0], bytes[1]]),
                len: bytes[2],
                data,
            });
        }
        let mut count = [0; 4];
        self.from.read_exact(&mut count).expect("its pins");
        let mut events = vec![0; 10 * u32::from_le_bytes(count) as usize];
        self.from.read_exact(&mut events).expect("its pins");
        let gives = &mut self.gives;
        self.from.read_exact(gives).expect("its drivers");
        let mut rounds = [0; 16];
        self.from.read_exact(&mut rounds).expect("where they stand");
        for (to, is) in self.rounds.iter_mut().zip(rounds.as_chunks().0) {
            *to = u16::from_le_bytes(*is);
        }
        let mut count = [0; 1];
        self.from.read_exact(&mut count).expect("what it says");
        let mut says = vec![0; count[0].into()];
        self.from.read_exact(&mut says).expect("what it says");
        let events = events.as_chunks::<10>().0.iter().map(|bytes| {
            let mut when = [0; 8];
            when.copy_from_slice(&bytes[..8]);
            (u64::from_le_bytes(when), bytes[8], bytes[9])
        });
        (frames, events.collect(), says)
    }
}

fn hex(bytes: [u8; 6]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Drop for Own {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        if let Some(notes) = &self.notes {
            let _ = std::fs::remove_file(notes);
        }
    }
}
