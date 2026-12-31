// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2024  Kevin O'Connor <kevin@koconnor.net>
//
// What a board is told at first, as Klipper's klippy/mcu.py, extras/bus.py, extras/tmc_uart.py,
// extras/neopixel.py and extras/temperature_mcu.py do it (https://www.klipper3d.org), rewritten
// in Rust.

//! All that a board is told, put together by the core with the network from what is wired to it
//! and from what it says that it understands. The core with the motors only has to say it.

use crate::behind::Behind;
use crate::cell::{Cell, Is};
use crate::driver::Driver;
use crate::expander::Expander;
use crate::fans::{Counter, Level};
use crate::front::{Display, Fronts};
use crate::head::{self, Head};
use crate::lights::{Lights, Shines};
use crate::phase::{self, One, Phase};
use crate::scale::Chip;
use crate::shakes::Shakes;
use crate::talk::Talk;
use crate::wire::Text;
use crate::wiring::{self, Accelerometer, Board, Glow, Motor, Pair, Pot, Wires};
use crate::words::{Form, Hear, Part as P, Say, Words};
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{Does, Ohms, PRESSED, SWITCHES, Thermistor, Weather};

/// In seconds. A heater goes off by itself if it is not told for so long: Klipper's.
const HEATS: f32 = 3.0;
/// How long a sensor is read each time, and how often in a row: Klipper's.
pub(crate) const SAMPLE: f32 = 0.001;
pub(crate) const SAMPLES: u32 = 8;

/// A motor, or several that make the same steps.
pub(crate) struct Motors {
    pub axis: u8,
    /// What the board calls each, which of the machine's it is, and whether it turns the other way
    /// round than the first of all.
    pub all: Vec<(u32, u8, bool)>,
}

/// What switches motors on.
pub(crate) struct Enable {
    pub oid: u32,
    pub inverted: bool,
    pub is_on: bool,
    /// The motors that it is for, as bits.
    pub motors: u16,
}

/// What is switched on for a share of the time.
pub(crate) struct Out {
    pub does: Does,
    pub oid: u32,
    pub inverted: bool,
    /// Its chip shares it out by itself, and `cycle` stands for all of the time.
    pub hard: bool,
    /// Ticks, and what they were at first.
    pub cycle: u32,
    pub usual: u32,
    /// What it has been told, and when, and for which moment of its clock.
    pub on: Option<u32>,
    pub at: u64,
    pub clock: u64,
    /// It is not the board's own, but this one of a chip that has more: [`Program::expanders`].
    pub via: Option<(u8, u8)>,
}

/// What a sensor's voltage says.
#[derive(Clone, Copy)]
pub(crate) enum Reads {
    /// As a thermistor.
    Curve(Thermistor),
    /// So hot with nothing, and so much more with all of its supply.
    Line(f32, f32),
    /// Only a share of its supply, for others, smoothed over so many seconds.
    Share(f32),
    /// By a chip that says it in numbers, and what the wires to that are called.
    Chip(Thermistor, u32),
}

/// A board's chip knows for itself what its sensor says at certain temperatures: how that is
/// read, where, and what the whole is, and how hot it was. Then how much more it is for all of
/// the supply, if there is only one.
#[derive(Clone, Copy)]
pub(crate) struct Notes {
    pub places: [Option<(u32, f32)>; 2],
    pub whole: f32,
    pub slope: f32,
    pub noted: [Option<u32>; 2],
    pub asked: Option<u64>,
}

/// What says how hot something is.
pub(crate) struct Sensor {
    /// Which of the machine's it is.
    pub at: u8,
    pub oid: u32,
    pub reads: Reads,
    pub notes: Option<Notes>,
    /// The board stops by itself outside of these, as temperatures, or as shares of the supply.
    pub limits: [f32; 2],
    pub reading: Option<(f32, u64)>,
    /// It has been asked for.
    pub begun: bool,
    /// Which of the others say what the most and the least are that it reads.
    pub scaled: Option<[u8; 2]>,
    /// What its chip is told first, and again if that finds something wrong.
    pub first: Vec<u8>,
    pub anew: bool,
    /// What it is about to be told if it speaks by two wires, which `oid` is then.
    pub talk: Option<Talk>,
    /// What that says besides how warm it is.
    pub air: Weather,
    /// What a chip's own is known to say: how warm it was, °C, and what share of its supply that was.
    pub known: [Option<(f32, f32)>; 2],
}

/// What is known of a switch.
pub(crate) struct Switch {
    /// Which it is: `hs_cnc::SWITCHES`.
    pub at: u8,
    /// What looks at it, and what says that it has changed.
    pub oids: [u32; 2],
    /// Which of the drivers feels it, if none is there.
    pub feels: Option<u8>,
    /// It is no switch but [`Program::cell`], and what looks at it stops for a push.
    pub weighs: bool,
    /// It is only looked at when the machine goes there, and motors stop by themselves then.
    pub stops: bool,
    /// Whether pressed is ground for that.
    pub inverted: bool,
    /// Whether its pin is high, and since when.
    pub high: Option<bool>,
    pub since: u64,
    /// Which time this is that it is waited for to change, so that nothing old is taken for
    /// new.
    pub turn: u8,
    /// It has been asked how it stands.
    pub asked: Option<u64>,
    /// Whether it is to be waited for that it is high, and since when nobody has said so.
    pub again: Option<(bool, u64)>,
}

/// Buttons that share a wire.
pub(crate) struct Ladder {
    pub oid: u32,
    pin: u32,
    /// Which of the machine's switches each is, and what it has to ground.
    pub all: Vec<(u8, Ohms)>,
    /// The board has been told to say what it reads.
    pub begun: bool,
    /// Which of them it was last, and since when; and which is pressed.
    pub last: (Option<u8>, u64),
    pub pressed: Option<(Option<u8>, u64)>,
    /// What the wire had of its supply last.
    pub share: Option<f32>,
}

/// How long it has to be the same one, in microseconds: Klipper's.
const STAYS: u64 = 25_000;

impl Ladder {
    /// So much of the supply is on the wire.
    pub fn hear(&mut self, now: u64, share: f32) {
        self.share = Some(share);
        let mut all = self.all.iter();
        let is = all.find(|(_, ohms)| ohms.is_pressed(share)).map(|it| it.0);
        if is != self.last.0 || self.pressed.is_none() && self.last.1 == 0 {
            self.last = (is, now);
        } else if now.saturating_sub(self.last.1) >= STAYS
            && self.pressed.is_none_or(|(pressed, _)| pressed != is)
        {
            self.pressed = Some((is, now));
        }
    }
}

/// All that a board is told.
pub struct Program {
    pub(crate) says: [Option<Form>; Say::ALL.len()],
    pub(crate) hears: [Option<Form>; Hear::ALL.len()],
    pub(crate) whys: [[Option<u32>; 4]; 3],
    pub(crate) speed: f32,
    pub(crate) analog: u32,
    pub(crate) window: u32,
    /// What it is told at first, each behind how long it is, and what that adds up to.
    pub(crate) texts: Vec<u8>,
    pub(crate) crc: u32,
    pub(crate) motors: Vec<Motors>,
    pub(crate) enables: Vec<Enable>,
    pub(crate) drivers: Vec<Driver>,
    /// Which of them its wire is connected to, of several that take turns.
    pub(crate) selected: Option<usize>,
    pub(crate) outs: Vec<Out>,
    pub(crate) sensors: Vec<Sensor>,
    /// The pins among them that others are measured by.
    scales: Vec<(u32, u8)>,
    pub(crate) switches: Vec<Switch>,
    pub(crate) lights: Vec<Lights>,
    pub(crate) expanders: Vec<Expander>,
    pub(crate) ladders: Vec<Ladder>,
    pub(crate) shakes: Vec<Shakes>,
    pub(crate) angles: Vec<crate::angle::Sensor>,
    pub(crate) cell: Option<Cell>,
    /// The other load cells.
    pub(crate) balances: Vec<Cell>,
    /// The pins that say how fast fans turn, and switches that say it by their voltage.
    pub(crate) counters: Vec<Counter>,
    pub(crate) levels: Vec<Level>,
    /// What may be told how much motors get, and by what: [`hs_cnc::digipots`].
    pub(crate) pots: Vec<(u8, u32)>,
    /// The pin of a Smart Effector, and whether it is the other way round.
    pub(crate) effector: Option<(u32, bool)>,
    /// What hangs behind it.
    pub(crate) behind: Option<Behind>,
    /// The head of an INDX, on the same wire.
    pub(crate) head: Option<Head>,
    /// What it has at its front.
    pub(crate) front: Option<Display>,
    /// [`Board::crash`].
    pub(crate) crash: bool,
    /// The motors of X and Y can go by currents.
    pub(crate) phase: Option<Phase>,
}

fn crc32(crc: u32, bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!crc, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ if crc & 1 != 0 { 0xedb8_8320 } else { 0 }
        })
    })
}

/// Puts together what is said with these parts.
pub(crate) fn text(form: &Form, parts: &[(P, u32)], bytes: &[u8]) -> Text {
    let mut text = Text::new();
    text.number(form.id as u32);
    for (part, is_bytes) in form.parts.iter().flatten() {
        if *is_bytes {
            text.bytes(bytes);
            continue;
        }
        let value = parts.iter().find(|(known, _)| Some(*known) == *part);
        // Nothing goes by a name that this knows and does not give. Should there be one,
        // zero is off.
        text.number(value.map_or(0, |(_, value)| *value));
    }
    text
}

struct Maker<'a> {
    words: &'a Words,
    texts: Vec<u8>,
    crc: u32,
    oids: u32,
}

impl Maker<'_> {
    fn oid(&mut self) -> u32 {
        self.oids += 1;
        self.oids - 1
    }

    fn tell(&mut self, say: Say, parts: &[(P, u32)], bytes: &[u8]) -> Option<()> {
        self.words.can(say).then_some(())?;
        let text = text(self.words.says[say as usize].as_ref()?, parts, bytes);
        let text = text.done()?;
        self.texts.push(text.len() as u8);
        self.texts.extend_from_slice(text);
        self.crc = crc32(self.crc, text);
        Some(())
    }

    fn ticks(&self, seconds: f32) -> u32 {
        (f64::from(seconds) * f64::from(self.words.speed)) as u32
    }

    /// How something is spoken to by four wires.
    /// Something that is spoken to by four wires.
    fn four(&mut self, oid: u32, four: &Wires) -> Option<()> {
        let Wires::Spi { cs, .. } = four else {
            return None;
        };
        let pin = self.words.pin(&cs.name)?;
        let parts = [(P::Oid, oid), (P::Pin, pin), (P::CsHigh, 0)];
        self.tell(Say::ConfigSpi, &parts, &[])?;
        self.wires(oid, four)
    }

    fn wires(&mut self, oid: u32, wires: &Wires) -> Option<()> {
        let Wires::Spi {
            soft,
            bus,
            speed,
            mode,
            ..
        } = wires
        else {
            return Some(());
        };
        let words = self.words;
        let Some([miso, mosi, clock]) = soft else {
            let parts = [
                (P::Oid, oid),
                (P::Bus, words.bus(bus.as_deref())?),
                (P::Mode, u32::from(*mode)),
                (P::Rate, *speed),
            ];
            return self.tell(Say::HardSpi, &parts, &[]);
        };
        let parts = [
            (P::Oid, oid),
            (P::Miso, words.pin(&miso.name)?),
            (P::Mosi, words.pin(&mosi.name)?),
            (P::Sclk, words.pin(&clock.name)?),
            (P::Mode, u32::from(*mode)),
            (P::Rate, *speed),
            (P::PulseTicks, self.ticks(1.0 / *speed as f32)),
        ];
        let say = match words.can(Say::SoftSpi) {
            true => Say::SoftSpi,
            false => Say::OldSoftSpi,
        };
        self.tell(say, &parts, &[])
    }

    /// Whether it can ask something by two wires.
    fn talks(&self) -> Option<()> {
        let words = self.words;
        let now = words.can(Say::PairSend) && words.tells(Hear::Pair);
        let before = words.can(Say::OldPairSend)
            && words.can(Say::OldPairRead)
            && words.tells(Hear::OldPair);
        (now || before).then_some(())
    }

    /// Has something be spoken to by two wires.
    fn pair(&mut self, oid: u32, pair: &Pair) -> Option<()> {
        let words = self.words;
        self.tell(Say::ConfigPair, &[(P::Oid, oid)], &[])?;
        let address = (P::Address2, pair.address.into());
        match &pair.soft {
            None => {
                let bus = words.pair(pair.bus.as_deref())?;
                let parts = [
                    (P::Oid, oid),
                    (P::Bus2, bus),
                    (P::Rate, pair.speed),
                    address,
                ];
                self.tell(Say::HardPair, &parts, &[])?;
            }
            Some([clock, data]) => {
                let parts = [
                    (P::Oid, oid),
                    (P::Scl, words.pin(&clock.name)?),
                    (P::Sda, words.pin(&data.name)?),
                    (P::PulseTicks, self.ticks(0.500_001 / pair.speed as f32)),
                    (P::Rate, pair.speed),
                    address,
                ];
                let say = match words.can(Say::SoftPair) {
                    true => Say::SoftPair,
                    false => Say::OldSoftPair,
                };
                self.tell(say, &parts, &[])?;
            }
        }
        Some(())
    }

    /// Has it know of its display. One whose Klipper cannot draw does without, as it prints as well.
    fn front(&mut self, front: &Fronts) -> Option<Display> {
        let words = self.words;
        let all = [
            Say::ConfigDisplay,
            Say::Display,
            Say::Fill,
            Say::Letters,
            Say::MoreLetters,
        ];
        all.iter().all(|say| words.knows(*say)).then_some(())?;
        let bus = words.bus(front.bus.as_deref())?;
        let [cs, dc, reset] = [&front.cs, &front.dc, &front.reset].map(|pin| words.pin(&pin.name));
        let (cs, dc, reset) = (cs?, dc?, reset?);
        let oid = self.oid();
        let parts = [
            (P::Oid, oid),
            (P::Bus, bus),
            (P::Mode, 0),
            (P::Rate, front.speed),
            (P::CsPin, cs),
            (P::DcPin, dc),
        ];
        self.tell(Say::ConfigDisplay, &parts, &[])?;
        let reset = self.out(reset, false, false, 0.0)?;
        let knows = [Say::ConfigKnob, Say::KnobPin, Say::Knob, Say::KnobHeard];
        let knows = knows.iter().all(|say| words.knows(*say)) && words.tells(Hear::Knob);
        let knob = match front.knob.as_ref().filter(|_| knows) {
            None => None,
            Some(pins) => {
                let oid = self.oid();
                let parts = [(P::Oid, oid), (P::Buttons, pins.len() as u32)];
                self.tell(Say::ConfigKnob, &parts, &[])?;
                for (i, pin) in pins.iter().enumerate() {
                    let parts = [
                        (P::Oid, oid),
                        (P::Position, i as u32),
                        (P::Pin, words.pin(&pin.name)?),
                        (P::Pull, u32::from(pin.pull > 0)),
                    ];
                    self.tell(Say::KnobPin, &parts, &[])?;
                }
                Some(oid)
            }
        };
        let finger = match front.finger.as_ref().filter(|_| words.knows(Say::PairSend)) {
            None => None,
            Some(pairs) => {
                let oids = [self.oid(), self.oid()];
                for (oid, pair) in oids.into_iter().zip(pairs) {
                    self.pair(oid, pair)?;
                }
                Some(oids)
            }
        };
        Some(Display::new(oid, reset, knob, front.speed, finger))
    }

    /// Tells something at first how much motors get, and says by what it is spoken to.
    fn pot(&mut self, pot: &Pot) -> Option<u32> {
        let oid = self.oid();
        let words = self.words;
        let pair = match &pot.wires {
            Ok(wires) => {
                let Wires::Spi { cs, .. } = wires else {
                    return None;
                };
                let parts = [
                    (P::Oid, oid),
                    (P::Pin, words.pin(&cs.name)?),
                    (P::CsHigh, 0),
                ];
                self.tell(Say::ConfigSpi, &parts, &[])?;
                self.wires(oid, wires)?;
                for say in &pot.says {
                    self.tell(Say::SpiSend, &[(P::Oid, oid)], say)?;
                }
                return Some(oid);
            }
            Err(pair) => pair,
        };
        self.pair(oid, pair)?;
        let say = match words.can(Say::PairSend) {
            true => Say::PairSend,
            false => Say::OldPairSend,
        };
        for says in &pot.says {
            self.tell(say, &[(P::Oid, oid)], says)?;
        }
        Some(oid)
    }

    fn out(&mut self, pin: u32, value: bool, at_last: bool, longest: f32) -> Option<u32> {
        let oid = self.oid();
        let parts = [
            (P::Oid, oid),
            (P::Pin, pin),
            (P::Value, value.into()),
            (P::Default, at_last.into()),
            (P::Longest, self.ticks(longest)),
        ];
        self.tell(Say::ConfigOut, &parts, &[])?;
        Some(oid)
    }
}

/// How the temperature of a board's own chip is read: `temperature_mcu.py`.
fn chip(name: &str) -> Option<(Reads, Option<Notes>)> {
    let line = |slope: f32, temp: f32, volts: f32| {
        let slope = 3.3 / slope;
        Some((Reads::Line(temp - volts / 3.3 * slope, slope), None))
    };
    let noted = |places: [Option<(u32, f32)>; 2], whole: f32, slope: f32| {
        let notes = Notes {
            places,
            whole,
            slope,
            noted: [None; 2],
            asked: None,
        };
        Some((Reads::Line(0.0, 0.0), Some(notes)))
    };
    let two =
        |a: u32, b: u32, hot: f32, whole| noted([Some((a, 30.0)), Some((b, hot))], whole, 0.0);
    let is = |start: &str| name.starts_with(start);
    match () {
        () if is("rp2") => line(-0.001_721, 27.0, 0.706),
        () if is("sam3") => line(0.002_650, 27.0, 0.8),
        () if is("sam4") => line(0.004_700, 27.0, 1.44),
        () if is("same70") => line(0.002_330, 25.0, 0.72),
        () if is("stm32f1") => line(-0.004_300, 25.0, 1.43),
        () if is("stm32f2") => line(0.002_500, 25.0, 0.76),
        () if is("stm32f4") => two(0x1fff_7a2c, 0x1fff_7a2e, 110.0, 4095.0),
        () if is("stm32f042") || is("stm32f072") => two(0x1fff_f7b8, 0x1fff_f7c2, 110.0, 4095.0),
        () if is("stm32f070") => noted([Some((0x1fff_f7b8, 30.0)), None], 4095.0, 3.3 / -0.004_300),
        () if is("stm32g0") || is("stm32g4") || is("stm32l4") => {
            two(0x1fff_75a8, 0x1fff_75ca, 130.0, 4095.0 * 3.3 / 3.0)
        }
        () if is("stm32h723") => two(0x1ff1_e820, 0x1ff1_e840, 130.0, 4095.0),
        () if is("stm32h7") => two(0x1ff1_e820, 0x1ff1_e840, 110.0, 65_535.0),
        () => None,
    }
}

/// What a board calls each chip that reads a load cell: to know it, to have it stop something, to
/// have it measure, and to ask how far it is.
pub(crate) const CELLS: [[Say; 4]; 5] = [
    [Say::ConfigCell, Say::JoinCell, Say::Weigh, Say::AskCell],
    [Say::ConfigCell1, Say::JoinCell1, Say::Weigh1, Say::AskCell1],
    [Say::ConfigCell2, Say::JoinCell2, Say::Weigh2, Say::AskCell2],
    [Say::ConfigCell3, Say::JoinCell3, Say::Weigh3, Say::AskCell3],
    // There is nothing to ask that one.
    [
        Say::ConfigHead,
        Say::JoinHead,
        Say::WeighHead,
        Say::WeighHead,
    ],
];

impl Program {
    /// Puts together what a board is told that is wired like this and understands that. If its
    /// Klipper does not know how to do what it has to, or it has not got one of the pins, what
    /// that is.
    pub fn new(board: &Board, words: &Words) -> Result<Self, String> {
        Self::make(board, words).ok_or_else(|| words.lacked())
    }

    fn make(board: &Board, words: &Words) -> Option<Self> {
        for say in [
            Say::Oids,
            Say::GetConfig,
            Say::Finalize,
            Say::GetClock,
            Say::Reset,
        ] {
            words.can(say).then_some(())?;
        }
        for hear in [
            Hear::Config,
            Hear::Clock,
            Hear::Shutdown,
            Hear::IsShutdown,
            Hear::Analog,
            Hear::Switch,
            Hear::Synced,
        ] {
            words.tells(hear).then_some(())?;
        }
        Self::make_any(board, words)
    }

    /// The same, whatever it says.
    pub(crate) fn make_any(board: &Board, words: &Words) -> Option<Self> {
        let mut maker = Maker {
            words,
            texts: Vec::new(),
            crc: 0,
            oids: 0,
        };
        let mut out = Self {
            says: words.says,
            hears: words.hears,
            whys: words.whys,
            speed: words.speed,
            analog: words.analog,
            window: words.window,
            texts: Vec::new(),
            crc: 0,
            motors: Vec::new(),
            enables: Vec::new(),
            drivers: Vec::new(),
            selected: None,
            outs: Vec::new(),
            sensors: Vec::new(),
            scales: Vec::new(),
            switches: Vec::new(),
            lights: Vec::new(),
            expanders: Vec::new(),
            ladders: Vec::new(),
            shakes: Vec::new(),
            angles: Vec::new(),
            cell: None,
            balances: Vec::new(),
            counters: Vec::new(),
            levels: Vec::new(),
            pots: Vec::new(),
            effector: None,
            behind: None,
            head: None,
            front: None,
            crash: board.crash,
            phase: None,
        };
        for (bus, pins) in &board.sercoms {
            // As they are numbered there.
            for (pin, is) in pins.iter().zip([0, 2, 1]) {
                let Some(pin) = pin else { continue };
                let parts = [
                    (P::Bus3, words.bus(Some(bus))?),
                    (P::PinIs, is),
                    (P::Pin, words.pin(&pin.name)?),
                ];
                maker.tell(Say::Sercom, &parts, &[])?;
            }
        }
        for (pin, hertz) in &board.clocks {
            // It has to come out even, or it is another one.
            let ticks = words.speed / hertz;
            if (ticks - libm::roundf(ticks)).abs() > 1e-3 || ticks < 2.0 {
                return words.lacks(&alloc::format!("{hertz} Hz"));
            }
            let half = words.pwm / 2;
            let parts = [
                (P::Oid, maker.oid()),
                (P::Pin, words.pin(&pin.name)?),
                (P::Cycle, ticks as u32),
                (P::Value, half),
                (P::Default, half),
                (P::Longest, 0),
            ];
            maker.tell(Say::ConfigPwm, &parts, &[])?;
        }
        out.add_motors(&mut maker, &board.motors)?;
        if board.phase {
            out.add_phase(&mut maker, &board.motors)?;
        }
        for chip in &board.expanders {
            let oid = maker.oid();
            maker.pair(oid, &chip.pair)?;
            (words.can(Say::PairSend) || words.can(Say::OldPairSend)).then_some(())?;
            out.expanders.push(Expander::new(oid));
        }
        if let Some(behind) = &board.behind {
            let (pin, level) = &behind.speaks;
            let parts = [
                (P::SpeaksOn, words.pin(&pin.name)?),
                (P::Baud, behind.baud),
                (P::SpeaksAt, u32::from(*level != pin.inverted)),
            ];
            maker.tell(Say::ConfigBehind, &parts, &[])?;
            words.can(Say::Behind).then_some(())?;
            words.tells(Hear::Behind).then_some(())?;
            let mut it = Behind::new(behind.set);
            if !words.knows(Say::PartBehind) || !words.knows(Say::LongBehind) {
                it.has_no_tags();
            }
            out.behind = Some(it);
        }
        if let Some(front) = &board.front {
            out.front = maker.front(front);
        }
        if let Some((reset, step)) = &board.head {
            for say in [
                Say::ResetHead,
                Say::PollHead,
                Say::TellHead,
                Say::HearHead,
                Say::AskBeside,
            ] {
                words.can(say).then_some(())?;
            }
            for hear in [Hear::HeadIs, Hear::HeadTold, Hear::Beside] {
                words.tells(hear).then_some(())?;
            }
            if board.behind.as_ref().is_some_and(|it| it.set.coil) {
                words.can(Say::GuardBeside).then_some(())?;
                words.tells(Hear::BesideMore).then_some(())?;
            }
            let oid = maker.oid();
            let parts = [
                (P::Oid, oid),
                (P::Address, head::HEAD.into()),
                (P::Longest, maker.ticks(head::HEATS)),
            ];
            maker.tell(Say::ConfigHead, &parts, &[])?;
            let parts = [
                (P::Oid, oid),
                (P::Pin, words.pin(&reset.name)?),
                (P::Asserted, (!reset.inverted).into()),
            ];
            maker.tell(Say::HeadReset, &parts, &[])?;
            out.head = Some(Head::new(oid, words.speed, *step));
            // It is no reason not to print that the board does not know of it.
            let knows = [Say::ConfigHeadShakes, Say::HeadShakes].map(|say| words.can(say));
            if let Some(which) = board.head_shakes
                && knows == [true; 2]
                && words.tells(Hear::Shakes)
            {
                let shakes = maker.oid();
                let parts = [(P::Oid, shakes), (P::HeadOid, oid)];
                maker.tell(Say::ConfigHeadShakes, &parts, &[])?;
                let kind = crate::shakes::IN_HEAD;
                out.shakes
                    .push(Shakes::new([which, kind], false, [shakes; 2]));
            }
        }
        for job in &board.jobs {
            out.add_job(&mut maker, board, job)?;
        }
        for pot in &board.pots {
            let oid = maker.pot(pot)?;
            out.pots.extend(pot.which.map(|which| (which, oid)));
        }
        if let Some(pin) = &board.effector {
            // As Klipper has it, it is told by a pin that is the other way round for good.
            maker.words.can(Say::Power).then_some(())?;
            let number = maker.words.pin(&pin.name)?;
            let oid = maker.out(number, pin.inverted, pin.inverted, 0.0)?;
            out.effector = Some((oid, pin.inverted));
        }
        for balance in &board.balances {
            out.add_balance(&mut maker, balance)?;
        }
        for glow in &board.glows {
            out.add_glow(&mut maker, glow)?;
        }
        for one in &board.shakes {
            out.add_shakes(&mut maker, one)?;
        }
        for one in &board.angles {
            if words.can(Say::Spi) && words.can(Say::SpiSend) && words.tells(Hear::Spi) {
                let oid = maker.oid();
                maker.four(oid, &one.wires)?;
                // To record what it says the board has to ask it by itself.
                let kind = words.angle(hs_cnc::ANGLES[usize::from(one.kind)]);
                if let Some(kind) = kind
                    && words.can(Say::ConfigAngle)
                    && words.can(Say::Angle)
                    && [Hear::Shakes, Hear::OldTurns]
                        .iter()
                        .any(|hear| words.tells(*hear))
                {
                    let asks = maker.oid();
                    let parts = [(P::Oid, asks), (P::Wires, oid), (P::AngleIs, kind)];
                    maker.tell(Say::ConfigAngle, &parts, &[])?;
                    let which = [hs_cnc::ANGLE_TAPE + one.which, crate::shakes::TURNS];
                    out.shakes
                        .push(Shakes::new(which, false, [asks, oid]).every(one.every));
                }
                out.angles.push(crate::angle::Sensor {
                    which: one.which,
                    kind: one.kind,
                    oid,
                    begun: false,
                });
            }
        }
        // The first says how many things there are, which nobody knew before.
        let mut first = Maker {
            words,
            texts: Vec::new(),
            crc: 0,
            oids: 0,
        };
        first.tell(Say::Oids, &[(P::Count, maker.oids)], &[])?;
        let mut at = 0;
        while let Some(len) = maker.texts.get(at) {
            let end = at + 1 + usize::from(*len);
            first.crc = crc32(first.crc, &maker.texts[at + 1..end]);
            at = end;
        }
        first.texts.append(&mut maker.texts);
        let crc = first.crc;
        first.tell(Say::Finalize, &[(P::Crc, crc)], &[])?;
        (out.texts, out.crc) = (first.texts, crc);
        Some(out)
    }

    fn add_motors(&mut self, maker: &mut Maker<'_>, motors: &[Motor]) -> Option<()> {
        let mut wires: Vec<(&Wires, u32)> = Vec::new();
        let mut enables: Vec<&crate::wiring::Pin> = Vec::new();
        let mut switches: Vec<(&str, u32)> = Vec::new();
        // What picks one of several on the same wires out has to be let go for all first.
        for motor in motors {
            let words = maker.words;
            let pin = |pin: &crate::wiring::Pin| words.pin(&pin.name);
            let oid = maker.oid();
            let parts = [
                (P::Oid, oid),
                (P::StepPin, pin(&motor.step)?),
                (P::DirPin, pin(&motor.dir)?),
                (P::Invert, motor.step.inverted.into()),
                (P::Pulse, maker.ticks(motor.pulse)),
            ];
            maker.tell(Say::ConfigStepper, &parts, &[])?;
            // The first of those with the same steps has its pins turned round here already.
            let first = motors.iter().find(|m| m.number == motor.axis);
            // The pulses of a line of its own have nobody's direction.
            let first = first.filter(|_| motor.axis < 4);
            let turned = first.is_some_and(|first| first.dir.inverted) != motor.dir.inverted;
            let group = match self.motors.iter_mut().find(|m| m.axis == motor.axis) {
                Some(group) => group,
                None => {
                    self.motors.push(Motors {
                        axis: motor.axis,
                        all: Vec::new(),
                    });
                    self.motors.last_mut()?
                }
            };
            group.all.push((oid, motor.number, turned));
            // Several may be switched on together.
            if let Some(enable) = &motor.enable {
                let known = enables.iter().position(|known| known.name == enable.name);
                let at = match known {
                    Some(at) => at,
                    None => {
                        let inverted = enable.inverted;
                        self.enables.push(Enable {
                            oid: maker.out(pin(enable)?, inverted, inverted, 0.0)?,
                            inverted,
                            is_on: false,
                            motors: 0,
                        });
                        enables.push(enable);
                        enables.len() - 1
                    }
                };
                self.enables[at].motors |= 1 << motor.number;
            }
            let Some(driver) = &motor.driver else {
                continue;
            };
            match &driver.wires {
                Wires::Uart { rx, tx, select, .. } => {
                    let same = |known: &Wires| matches!(known, Wires::Uart { rx: other, .. } if other.name == rx.name);
                    let known = wires.iter().find(|(known, _)| same(known));
                    let oid = match known {
                        Some((_, oid)) => *oid,
                        None => {
                            let is_slow = words.chip.starts_with("atmega")
                                || words.chip.starts_with("at90usb");
                            let baud = if is_slow { 9000.0 } else { 40_000.0 };
                            let oid = maker.oid();
                            let parts = [
                                (P::Oid, oid),
                                (P::Rx, pin(rx)?),
                                (P::Pull, i32::from(rx.pull) as u32),
                                (P::Tx, pin(tx)?),
                                (P::Bit, maker.ticks(1.0 / baud)),
                            ];
                            maker.tell(Say::ConfigUart, &parts, &[])?;
                            words.can(Say::Uart).then_some(())?;
                            words.tells(Hear::Uart).then_some(())?;
                            wires.push((&driver.wires, oid));
                            oid
                        }
                    };
                    self.add_driver(oid, motor, driver);
                    for by in select {
                        let known = switches.iter().find(|(known, _)| *known == by.name);
                        let switch = match known {
                            Some((_, oid)) => *oid,
                            None => {
                                let oid = maker.out(pin(by)?, false, false, 0.0)?;
                                words.can(Say::Set).then_some(())?;
                                switches.push((&by.name, oid));
                                oid
                            }
                        };
                        let last = self.drivers.last_mut()?;
                        last.select.push((switch, !by.inverted));
                    }
                }
                Wires::Spi { cs, .. } => {
                    let same = |known: &Wires| matches!(known, Wires::Spi { cs: other, .. } if other.name == cs.name);
                    let known = wires.iter().find(|(known, _)| same(known));
                    let oid = match known {
                        Some((_, oid)) => *oid,
                        None => {
                            let oid = maker.oid();
                            let parts = [(P::Oid, oid), (P::Pin, pin(cs)?), (P::CsHigh, 0)];
                            maker.tell(Say::ConfigSpi, &parts, &[])?;
                            words.can(Say::SpiSend).then_some(())?;
                            words.can(Say::Spi).then_some(())?;
                            words.tells(Hear::Spi).then_some(())?;
                            wires.push((&driver.wires, oid));
                            oid
                        }
                    };
                    self.add_driver(oid, motor, driver);
                }
            }
        }
        for (wires, oid) in wires {
            maker.wires(oid, wires)?;
        }
        Some(())
    }

    /// Phase stepping, if the board knows how. Without that all is as if nobody had asked for it.
    fn add_phase(&mut self, maker: &mut Maker<'_>, motors: &[Motor]) -> Option<()> {
        const SAYS: [Say; 12] = [
            Say::ConfigPhase,
            Say::ConfigPhaseDma,
            Say::PhaseStart,
            Say::PhaseStop,
            Say::PhaseGoesBy,
            Say::PhaseChain,
            Say::PhaseEven,
            Say::PhaseBand,
            Say::PhaseSweep,
            Say::PhaseSlack,
            Say::PhaseGo,
            Say::PhaseAsk,
        ];
        let words = maker.words;
        if !SAYS.iter().all(|say| words.knows(*say)) || !words.tells(Hear::PhaseIs) {
            return Some(());
        }
        let mut one = |axis: u8| {
            let number = motors.iter().find(|motor| motor.axis == axis)?;
            let (stepper, ..) = *self.motors.iter().find(|m| m.axis == axis)?.all.first()?;
            let driver = self.drivers.iter().find(|it| it.motor == number.number)?;
            let [exec, dma] = [maker.oid(), maker.oid()];
            let parts = [
                (P::Oid, exec),
                (P::Wires, driver.oid),
                (P::Stepper, stepper),
            ];
            maker.tell(Say::ConfigPhase, &parts, &[])?;
            maker.tell(Say::ConfigPhaseDma, &[(P::Oid, dma), (P::Exec, exec)], &[])?;
            let told = phase::TOLD.map(|register| driver.holds(register));
            let oids = [exec, driver.oid, stepper];
            Some(One::new(oids, driver.backwards, told, driver.parts()))
        };
        self.phase = Some(Phase::new([one(0)?, one(1)?]));
        Some(())
    }

    /// Lights that are told by two wires.
    fn add_glow(&mut self, maker: &mut Maker<'_>, glow: &Glow) -> Option<()> {
        let words = maker.words;
        let oid = maker.oid();
        match &glow.wires {
            Ok(wires) => {
                maker.tell(Say::ConfigSpiAlone, &[(P::Oid, oid)], &[])?;
                maker.wires(oid, wires)?;
                words.can(Say::SpiSend).then_some(())?;
            }
            Err(pair) => {
                maker.pair(oid, pair)?;
                (words.can(Say::PairSend) || words.can(Say::OldPairSend)).then_some(())?;
            }
        }
        let count = glow.count.into();
        let orders = glow.orders.clone();
        let lights = Lights::new(glow.which, oid, glow.how, count, orders);
        self.lights.push(lights);
        Some(())
    }

    /// An accelerometer. It is no reason not to print that a board does not know how to ask it.
    fn add_shakes(&mut self, maker: &mut Maker<'_>, one: &Accelerometer) -> Option<()> {
        let words = maker.words;
        let says = [Hear::Shakes, Hear::OldShakes];
        let (configs, asks) = Shakes::words(one.kind);
        // They have to say who they are, too.
        let talks = match one.wires {
            Ok(_) => words.can(Say::SpiSend) && words.can(Say::Spi) && words.tells(Hear::Spi),
            Err(_) => {
                words.can(Say::PairSend) && words.tells(Hear::Pair)
                    || words.can(Say::OldPairSend)
                        && words.can(Say::OldPairRead)
                        && words.tells(Hear::OldPair)
            }
        };
        // Before all of them said it alike, in December 2023, they were asked in other ways, which
        // are only known here for the first.
        let is_pair = one.wires.is_err();
        let suits = (one.kind != 2 || words.asks(configs, P::ChipIs))
            && (!is_pair
                || [P::Wires2, P::Wires3]
                    .iter()
                    .any(|p| words.asks(configs, *p)));
        let knows = suits
            && words.can(configs)
            && words.can(asks)
            && talks
            && says.iter().any(|hear| words.tells(*hear))
            && (one.kind == 0 || words.tells(Hear::Shakes));
        if !knows {
            return Some(());
        }
        let wires = maker.oid();
        match &one.wires {
            Ok(four) => {
                maker.four(wires, four)?;
            }
            Err(pair) => maker.pair(wires, pair)?,
        }
        let oid = maker.oid();
        // What it is spoken to by has had several names, and so have the two kinds of one.
        let parts = [
            (P::Oid, oid),
            (P::Wires, wires),
            (P::Wires2, wires),
            (P::Wires3, wires),
            (P::WiresAre, is_pair.into()),
            (P::ChipIs, (one.kind == 2).into()),
        ];
        maker.tell(configs, &parts, &[])?;
        let new = Shakes::new([one.which, one.kind], is_pair, [oid, wires]);
        self.shakes.push(new);
        Some(())
    }

    /// Has the board know a load cell's chip, and what that is spoken to by, if it is not by its own
    /// two pins.
    fn make_scale(maker: &mut Maker<'_>, reads: u32, cell: &wiring::Cell) -> Option<u32> {
        let words = maker.words;
        let config = CELLS[cell.chip.which()][0];
        let (four, ready) = match &cell.chip {
            Chip::Hx(data, clock, how) | Chip::Cs(data, clock, how) => {
                let parts = [
                    (P::Oid, reads),
                    (P::Gain, (*how).into()),
                    (P::How, (*how).into()),
                    (P::Dout, words.pin(&data.name)?),
                    (P::Sclk, words.pin(&clock.name)?),
                ];
                maker.tell(config, &parts, &[])?;
                return Some(0);
            }
            Chip::Ads1220(four, ready, _) | Chip::Ads131(four, ready, ..) => (four, ready),
            // That is there already.
            Chip::Head => return Some(0),
        };
        let talks = words.can(Say::SpiSend) && words.can(Say::Spi) && words.tells(Hear::Spi);
        talks.then_some(())?;
        let wires = maker.oid();
        maker.four(wires, four)?;
        let [channel, channels] = match &cell.chip {
            Chip::Ads131(.., channels) => channels.map(u32::from),
            _ => [0; 2],
        };
        let parts = [
            (P::Oid, reads),
            (P::Wires, wires),
            (P::New, words.pin(&ready.name)?),
            (P::Channel, channel),
            (P::Channels, channels),
        ];
        maker.tell(config, &parts, &[])?;
        Some(wires)
    }

    /// A load cell that only weighs.
    fn add_balance(&mut self, maker: &mut Maker<'_>, cell: &wiring::Cell) -> Option<()> {
        let words = maker.words;
        for say in [CELLS[cell.chip.which()][2], CELLS[cell.chip.which()][3]] {
            words.can(say).then_some(())?;
        }
        for hear in [Hear::Shakes, Hear::Counted] {
            words.tells(hear).then_some(())?;
        }
        let reads = maker.oid();
        let wires = Self::make_scale(maker, reads, cell)?;
        let oids = [reads, u32::MAX, u32::MAX, wires];
        let new = Cell::new(oids, Is::Load(cell.clone()), words.speed);
        self.balances.push(new);
        Some(())
    }

    /// A load cell or a coil, and what stops the motors for it, as this of the machine's switches.
    fn add_cell(&mut self, maker: &mut Maker<'_>, at: u8, is: &Is) -> Option<()> {
        let words = maker.words;
        let own = match is {
            Is::Load(cell) => {
                let [_, _, weigh, ask] = CELLS[cell.chip.which()];
                [weigh, ask, Say::Section, Say::State]
            }
            Is::Coil(_) => [Say::Coil, Say::AskCoil, Say::Section, Say::State],
        };
        for say in own.into_iter().chain([
            Say::Scale,
            Say::Filter,
            Say::Range,
            Say::Trigger,
            Say::WatchCell,
            Say::AskTrigger,
            Say::Sync,
            Say::StopOn,
        ]) {
            words.can(say).then_some(())?;
        }
        for hear in [Hear::Shakes, Hear::Counted, Hear::Pushed] {
            words.tells(hear).then_some(())?;
        }
        if is.second().is_some() {
            words.can(Say::Both).then_some(())?;
        }
        let [stops, filter, sync] = [(); 3].map(|()| maker.oid());
        let reads = match is {
            Is::Load(cell) if cell.chip == Chip::Head => self.head.as_ref()?.oid,
            _ => maker.oid(),
        };
        let wires;
        match is {
            Is::Load(cell) => {
                wires = Self::make_scale(maker, reads, cell)?;
                let sections = cell.filter.parts.len() as u32;
                let parts = [(P::Oid, filter), (P::Sections, sections)];
                maker.tell(Say::ConfigFilter, &parts, &[])?;
            }
            Is::Coil(coil) => {
                (words.can(Say::PairSend) && words.tells(Hear::Pair)).then_some(())?;
                wires = maker.oid();
                maker.pair(wires, &coil.pair)?;
                let ready = coil.ready.as_ref();
                let say = match ready {
                    None => Say::ConfigCoil,
                    Some(_) => Say::ConfigCoilPin,
                };
                let pin = match ready {
                    None => 0,
                    Some(pin) => words.pin(&pin.name)?,
                };
                let parts = [(P::Oid, reads), (P::Wires2, wires), (P::Ready, pin)];
                maker.tell(say, &parts, &[])?;
                let sections = crate::eddy::FILTER.len() as u32;
                let parts = [(P::Oid, filter), (P::Sections, sections)];
                maker.tell(Say::ConfigFilter, &parts, &[])?;
            }
        }
        let parts = [(P::Oid, stops), (P::Filter, filter)];
        maker.tell(Say::ConfigTrigger, &parts, &[])?;
        let parts = [(P::Oid, reads), (P::Trigger, stops)];
        let joins = match is {
            Is::Load(cell) => CELLS[cell.chip.which()][1],
            Is::Coil(_) => Say::JoinCoil,
        };
        maker.tell(joins, &parts, &[])?;
        maker.tell(Say::ConfigSync, &[(P::Oid, sync)], &[])?;
        let oids = [reads, stops, filter, wires];
        self.cell = Some(Cell::new(oids, is.clone(), words.speed));
        self.switches.push(Switch {
            at,
            oids: [stops, sync],
            feels: None,
            weighs: true,
            stops: true,
            inverted: false,
            high: None,
            since: 0,
            turn: 0,
            asked: None,
            again: None,
        });
        Some(())
    }

    fn add_driver(
        &mut self,
        oid: u32,
        motor: &crate::wiring::Motor,
        driver: &crate::wiring::Driver,
    ) {
        let (address, chain) = match &driver.wires {
            Wires::Uart { address, .. } => (Some(*address), [1, 1]),
            Wires::Spi { chain, .. } => (None, *chain),
        };
        let registers = driver.registers.clone();
        let mut new = Driver::new([oid, motor.number.into()], address, chain, registers);
        new.backwards = motor.dir.inverted;
        self.drivers.push(new);
    }

    /// A pin that others are measured by, once for all of them. Which of the sensors that is.
    fn add_scale(&mut self, maker: &mut Maker<'_>, pin: u32, smooth: f32) -> Option<u8> {
        if let Some((_, at)) = self.scales.iter().find(|(known, _)| *known == pin) {
            return Some(*at);
        }
        let oid = maker.oid();
        maker.tell(Say::ConfigAnalog, &[(P::Oid, oid), (P::Pin, pin)], &[])?;
        let at = self.sensors.len() as u8;
        self.scales.push((pin, at));
        self.sensors.push(Sensor {
            // None of the machine's.
            at: u8::MAX,
            oid,
            reads: Reads::Share(smooth),
            notes: None,
            limits: [0.0, 1.0],
            reading: None,
            begun: false,
            scaled: None,
            first: Vec::new(),
            anew: false,
            talk: None,
            air: Weather::default(),
            known: [None; 2],
        });
        Some(at)
    }

    fn add_job(
        &mut self,
        maker: &mut Maker<'_>,
        board: &Board,
        job: &crate::wiring::Job,
    ) -> Option<()> {
        if let (Does::Speaks(at, limits), Some((kind, how, pair))) = (job.does, &job.paired) {
            maker.talks()?;
            let oid = maker.oid();
            maker.pair(oid, pair)?;
            self.sensors.push(Sensor {
                at,
                oid,
                reads: Reads::Share(0.0),
                notes: None,
                limits,
                reading: None,
                begun: false,
                scaled: None,
                first: Vec::new(),
                anew: false,
                talk: Some(Talk::new(*kind, *how)),
                air: Weather::default(),
                known: job.known,
            });
            return Some(());
        }
        if let Does::Weighs(at) = job.does {
            return self.add_cell(maker, at, board.cell.as_ref()?);
        }
        if let (Does::Reads(at, limits), Some(converter)) = (job.does, &job.converter) {
            maker.talks()?;
            let oid = maker.oid();
            maker.pair(oid, &converter.pair)?;
            self.sensors.push(Sensor {
                at,
                oid,
                reads: Reads::Curve(job.sensor),
                notes: None,
                limits,
                reading: None,
                begun: false,
                scaled: None,
                first: Vec::new(),
                anew: false,
                talk: Some(Talk::measures(converter.how)),
                air: Weather::default(),
                known: job.known,
            });
            return Some(());
        }
        let inverted = job.pin.inverted;
        let mut on = board.expanders.iter().enumerate();
        let via = on.find_map(|(i, chip)| {
            let pin = job.pin.name.strip_prefix(&chip.name)?;
            Some((i, pin.strip_prefix("PIN_")?.parse::<u8>().ok()))
        });
        if let Some((which, pin)) = via {
            let Some(pin) = pin.filter(|pin| *pin < 16) else {
                return maker.words.lacks(&job.pin.name);
            };
            self.expanders[which].add(pin, job.hard, inverted);
            self.outs.push(Out {
                does: job.does,
                oid: 0,
                inverted,
                hard: true,
                cycle: 255,
                usual: 255,
                on: None,
                at: 0,
                clock: 0,
                via: Some((which as u8, pin)),
            });
            return Some(());
        }
        if let Some(place) = head::place(&job.does, &job.pin.name) {
            self.head.as_mut()?.jobs.push((job.does, place, inverted));
            return Some(());
        }
        if let Some(place) = crate::behind::place(&job.does, &job.pin.name) {
            let behind = self.behind.as_mut()?;
            behind.jobs.push((job.does, place, inverted));
            return Some(());
        }
        let pin = maker.words.pin(&job.pin.name)?;
        match job.does {
            Does::Feels(at) if let Some(ohms) = job.ohms => {
                maker.words.can(Say::Analog).then_some(())?;
                let known = self.ladders.iter_mut().find(|known| known.pin == pin);
                if let Some(known) = known {
                    known.all.push((at, ohms));
                    return Some(());
                }
                let oid = maker.oid();
                maker.tell(Say::ConfigAnalog, &[(P::Oid, oid), (P::Pin, pin)], &[])?;
                self.ladders.push(Ladder {
                    oid,
                    pin,
                    all: Vec::from([(at, ohms)]),
                    begun: false,
                    last: (None, 0),
                    pressed: None,
                    share: None,
                });
            }
            Does::Feels(at) if job.range.is_some() => {
                (usize::from(at) < SWITCHES).then_some(())?;
                maker.words.can(Say::Analog).then_some(())?;
                let oid = maker.oid();
                maker.tell(Say::ConfigAnalog, &[(P::Oid, oid), (P::Pin, pin)], &[])?;
                self.levels.push(Level {
                    at,
                    oid,
                    range: job.range?,
                    begun: false,
                    is: None,
                    share: 0.0,
                });
            }
            Does::Gauges(which) => {
                maker.words.can(Say::Analog).then_some(())?;
                let oid = maker.oid();
                maker.tell(Say::ConfigAnalog, &[(P::Oid, oid), (P::Pin, pin)], &[])?;
                self.levels.push(Level {
                    at: SWITCHES as u8 + which,
                    oid,
                    range: [0.0; 2],
                    begun: false,
                    is: None,
                    share: 0.0,
                });
            }
            Does::Turns(fan, pulses) => {
                maker.words.can(Say::Counts).then_some(())?;
                maker.words.tells(Hear::Counter).then_some(())?;
                let known = self.counters.iter().position(|it| it.pin == pin);
                let at = match known {
                    Some(at) => at,
                    None => {
                        let oid = maker.oid();
                        let parts = [
                            (P::Oid, oid),
                            (P::Pin, pin),
                            (P::Pull, i32::from(job.pin.pull) as u32),
                        ];
                        maker.tell(Say::ConfigCounter, &parts, &[])?;
                        self.counters.push(Counter::new(oid, pin));
                        self.counters.len() - 1
                    }
                };
                let level = job.select.as_ref().is_some_and(|select| !select.inverted);
                if let Some(select) = &job.select
                    && self.counters[at].select.is_none()
                {
                    let select = maker.words.pin(&select.name)?;
                    maker.words.can(Say::Set).then_some(())?;
                    self.counters[at].select = Some(maker.out(select, level, level, 0.0)?);
                }
                let mut fans = self.counters[at].fans.iter_mut();
                *fans.find(|fan| fan.is_none())? = Some((fan, pulses, level));
            }
            Does::Feels(at) => {
                (usize::from(at) < SWITCHES).then_some(())?;
                let oids = [maker.oid(), maker.oid()];
                let parts = [
                    (P::Oid, oids[0]),
                    (P::Pin, pin),
                    (P::Pull, i32::from(job.pin.pull) as u32),
                ];
                maker.tell(Say::ConfigSwitch, &parts, &[])?;
                maker.tell(Say::ConfigSync, &[(P::Oid, oids[1])], &[])?;
                for say in [Say::Watch, Say::AskSwitch, Say::Sync, Say::StopOn] {
                    maker.words.can(say).then_some(())?;
                }
                let stalls = board.stalls.get(usize::from(at)).copied().flatten();
                // Of all drivers, not of all motors.
                let feels = stalls.map(|motor| {
                    let before = &board.motors[..usize::from(motor)];
                    before.iter().filter(|m| m.driver.is_some()).count() as u8
                });
                self.switches.push(Switch {
                    at,
                    oids,
                    feels,
                    weighs: false,
                    stops: feels.is_some() || at == PRESSED,
                    inverted,
                    high: None,
                    since: 0,
                    turn: 0,
                    asked: None,
                    again: None,
                });
            }
            Does::Reads(at, limits) if job.chip.is_some() => {
                let (wires, first) = job.chip.as_ref()?;
                let kind = hs_cnc::CHIPS[usize::from(job.sensor.is_chip()?)];
                let kind = maker.words.sensor(kind)?;
                for say in [Say::AskHeat, Say::SpiSend] {
                    maker.words.can(say).then_some(())?;
                }
                maker.words.tells(Hear::Heat).then_some(())?;
                let to = maker.oid();
                let parts = [(P::Oid, to), (P::Pin, pin), (P::CsHigh, 0)];
                maker.tell(Say::ConfigSpi, &parts, &[])?;
                maker.wires(to, wires)?;
                let oid = maker.oid();
                let parts = [(P::Oid, oid), (P::Wires, to), (P::Kind, kind)];
                maker.tell(Say::ConfigHeat, &parts, &[])?;
                self.sensors.push(Sensor {
                    at,
                    oid,
                    reads: Reads::Chip(job.sensor, to),
                    notes: None,
                    limits,
                    reading: None,
                    begun: false,
                    scaled: None,
                    first: first.clone(),
                    anew: true,
                    talk: None,
                    air: Weather::default(),
                    known: job.known,
                });
            }
            Does::Reads(at, limits) | Does::Warms(at, limits) => {
                let (reads, notes) = match (job.does, job.known) {
                    // Nothing has to be known of the chip then.
                    (Does::Warms(..), [Some(_), Some(_)]) => (Reads::Line(0.0, 0.0), None),
                    (Does::Warms(..), _) => {
                        chip(&maker.words.chip).or_else(|| maker.words.lacks("temperature_mcu"))?
                    }
                    _ => (Reads::Curve(job.sensor), None),
                };
                let reads = reads.known(job.known);
                if notes.is_some() {
                    maker.words.can(Say::Look).then_some(())?;
                    maker.words.tells(Hear::Looked).then_some(())?;
                }
                maker.words.can(Say::Analog).then_some(())?;
                let scaled = match &job.scaled {
                    None => None,
                    Some((pins, smooth)) => {
                        let mut at = [0; 2];
                        for (at, pin) in at.iter_mut().zip(pins) {
                            *at = self.add_scale(maker, maker.words.pin(&pin.name)?, *smooth)?;
                        }
                        Some(at)
                    }
                };
                let oid = maker.oid();
                maker.tell(Say::ConfigAnalog, &[(P::Oid, oid), (P::Pin, pin)], &[])?;
                self.sensors.push(Sensor {
                    at,
                    oid,
                    reads,
                    notes,
                    limits,
                    reading: None,
                    begun: false,
                    scaled,
                    first: Vec::new(),
                    anew: false,
                    talk: None,
                    air: Weather::default(),
                    known: job.known,
                });
            }
            Does::Chain(which, count, order) => {
                let oid = maker.oid();
                let orders = match job.orders.is_empty() {
                    true => Vec::from([order]),
                    false => job.orders.clone(),
                };
                let lights = Lights::new(which, oid, Shines::Wire, count.into(), orders);
                let parts = [
                    (P::Oid, oid),
                    (P::Pin, pin),
                    (P::Size, lights.size()),
                    (P::BitMost, maker.ticks(0.000_004)),
                    (P::ResetLeast, maker.ticks(0.000_050)),
                ];
                maker.tell(Say::ConfigLights, &parts, &[])?;
                maker.words.can(Say::Lights).then_some(())?;
                maker.words.can(Say::ShowLights).then_some(())?;
                self.lights.push(lights);
            }
            does => {
                let (longest, stays) = match does {
                    Does::Heats(_) | Does::Slot { heats: true, .. } => (HEATS, false),
                    _ => (0.0, job.stays),
                };
                let ticks = maker.ticks(job.cycle);
                let (oid, cycle) = if job.hard {
                    let (oid, all) = (maker.oid(), maker.words.pwm);
                    let is = |on: bool| if on { all } else { 0 };
                    let parts = [
                        (P::Oid, oid),
                        (P::Pin, pin),
                        (P::Cycle, ticks),
                        (P::Value, is(inverted)),
                        (P::Default, is(stays != inverted)),
                        (P::Longest, maker.ticks(longest)),
                    ];
                    maker.tell(Say::ConfigPwm, &parts, &[])?;
                    maker.words.can(Say::Pwm).then_some(())?;
                    (oid, all)
                } else {
                    let oid = maker.out(pin, inverted, stays != inverted, longest)?;
                    maker.tell(Say::Cycle, &[(P::Oid, oid), (P::Cycle, ticks)], &[])?;
                    maker.words.can(Say::Power).then_some(())?;
                    (oid, ticks)
                };
                self.outs.push(Out {
                    does,
                    oid,
                    inverted,
                    hard: job.hard,
                    cycle,
                    usual: cycle,
                    on: None,
                    at: 0,
                    clock: 0,
                    via: None,
                });
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wiring::{Pair, Pin, Wiring};
    use alloc::{format, vec};

    /// What boards of Klipper's understand, as far as this goes. One that is older calls some of
    /// it something else.
    fn words(old: bool) -> Words {
        let [soft, send] = match old {
            true => [
                "i2c_set_software_bus oid=%c scl_pin=%u sda_pin=%u rate=%u address=%u",
                "i2c_write oid=%c data=%*s",
            ],
            false => [
                "i2c_set_sw_bus oid=%c scl_pin=%u sda_pin=%u pulse_ticks=%u address=%u",
                "i2c_transfer oid=%c write=%*s read_len=%u",
            ],
        };
        let text = format!(
            r#"{{"commands":{{"allocate_oids count=%c":1,"finalize_config crc=%u":2,
            "config_spi oid=%c pin=%u cs_active_high=%c":3,
            "spi_set_bus oid=%c spi_bus=%u mode=%u rate=%u":4,"spi_send oid=%c data=%*s":5,
            "config_i2c oid=%c":6,"i2c_set_bus oid=%c i2c_bus=%u rate=%u address=%u":7,
            "{soft}":8,"{send}":9}},"enumerations":{{"pin":{{"PC0":[32,8],"PD0":[48,8]}},
            "i2c_bus":{{"twi":3}}}},"config":{{"CLOCK_FREQ":16000000}}}}"#
        );
        Words::unpacked(text.as_bytes()).unwrap()
    }

    fn pots(more: &str) -> Vec<Pot> {
        let text = include_str!("../../hs-cnc/tests/ender3-v2.cfg");
        let text = text.replace("/dev/serial/by-id/usb-1a86_USB_Serial-if00-port0", "uart1");
        let text = format!("{text}\n[home_secure]\nfilament_path: 80\n{more}");
        let mut out = None;
        let (_, wiring) = Wiring::read(&text, &mut out).unwrap_or_else(|why| panic!("{why:?}"));
        wiring.boards[0].pots.clone()
    }

    /// The messages that a board with nothing else is told.
    fn told(pots: Vec<Pot>, old: bool) -> Vec<Vec<u8>> {
        let mut maker = Maker {
            words: &words(old),
            texts: Vec::new(),
            crc: 0,
            oids: 0,
        };
        for pot in &pots {
            maker.pot(pot).unwrap();
        }
        let mut out = Vec::new();
        let mut rest = &maker.texts[..];
        while let [len, more @ ..] = rest {
            let (text, more) = more.split_at((*len).into());
            out.push(text.to_vec());
            rest = more;
        }
        out
    }

    /// As in Klipper's settings for a RAMBo, a Smoothieboard and a MightyBoard.
    #[test]
    fn motors_get_as_much_as_the_settings_say() {
        let rambo = "[ad5206 stepper_digipot]\nenable_pin: PD7\nscale: 2.08\nchannel_1: 1.34\n\
                     channel_5: 1.1\nchannel_6: 2.08\n";
        let rambo = pots(rambo);
        assert_eq!(rambo[0].says, [[0, 165], [4, 135], [5, 255]]);
        let rambo = told(rambo, false);
        assert_eq!(rambo[0], [3, 0, 55, 0]);
        assert_eq!(rambo.len(), 5);

        let smoothie = "[mcp4451 one]\ni2c_address: 44\nscale: 2.25\nwiper_0: 1.0\nwiper_3: 2.25\n";
        let smoothie = pots(smoothie);
        let says: [&[u8]; 4] = [&[0x40, 0xff], &[0xa0, 0xff], &[0, 113], &[0x70, 255]];
        assert_eq!(smoothie[0].says, says);
        let smoothie = told(smoothie, false);
        assert_eq!(smoothie[0], [6, 0]);
        assert_eq!(
            (smoothie[1][..3].to_vec(), smoothie[1].last()),
            (vec![7, 0, 0], Some(&44))
        );
        assert_eq!(smoothie[4], [9, 0, 2, 0, 113, 0]);

        let mighty = "[mcp4018 x_axis_pot]\ni2c_software_scl_pin: PC5\ni2c_software_sda_pin: PD3\n\
                      wiper: 0.50\nscale: 0.773\n";
        let mighty = pots(mighty);
        let pin = |name: &str| Pin {
            name: name.into(),
            pull: 0,
            inverted: false,
        };
        let pair = Pair {
            soft: Some([pin("PC5"), pin("PD3")]),
            bus: None,
            speed: 100_000,
            address: 0x2f,
        };
        assert_eq!(
            (&mighty[0].wires, &mighty[0].says[..]),
            (&Err(pair), &[vec![82]][..])
        );
        let [_, soft, send] = &told(mighty.clone(), false)[..] else {
            panic!()
        };
        // Half a round is 80 of its ticks.
        assert_eq!(
            (&soft[..], &send[..]),
            (&[8, 0, 37, 51, 80, 47][..], &[9, 0, 1, 82, 0][..])
        );
        let [_, _, send] = &told(mighty, true)[..] else {
            panic!()
        };
        assert_eq!(send, &[9, 0, 1, 82]);

        let four = pots("[mcp4728 dac]\nscale: 2.0\nchannel_a: 1.0\nchannel_d: 2.0\n");
        assert_eq!(four[0].says, [[0x40, 0x88, 0x00], [0x46, 0x8f, 0xff]]);
    }
}
