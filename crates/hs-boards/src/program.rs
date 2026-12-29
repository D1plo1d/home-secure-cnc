// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2024  Kevin O'Connor <kevin@koconnor.net>
//
// What a board is told at first, as Klipper's klippy/mcu.py, extras/bus.py, extras/tmc_uart.py,
// extras/neopixel.py and extras/temperature_mcu.py do it (https://www.klipper3d.org), rewritten
// in Rust.

//! All that a board is told, put together by the core with the network from what is wired to it
//! and from what it says that it understands. The core with the motors only has to say it.

use crate::cell::Cell;
use crate::driver::Driver;
use crate::shakes::Shakes;
use crate::wire::Text;
use crate::wiring::{Accelerometer, Board, Motor, Wires};
use crate::words::{Form, Hear, Part as P, Say, Words};
use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{Colour, Does, Order, PRESSED, SWITCHES, Thermistor};

/// In seconds. A heater goes off by itself if it is not told for so long: Klipper's.
const HEATS: f32 = 3.0;
/// How long a sensor is read each time, and how often in a row: Klipper's.
pub(crate) const SAMPLE: f32 = 0.001;
pub(crate) const SAMPLES: u32 = 8;
/// Bytes of lights' colours that are told at once.
const COLOURS: usize = 20;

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
}

/// What a sensor's voltage says.
#[derive(Clone, Copy)]
pub(crate) enum Reads {
    /// As a thermistor.
    Curve(Thermistor),
    /// So hot with nothing, and so much more with all of its supply.
    Line(f32, f32),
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

/// Lights in a chain.
pub(crate) struct Lights {
    pub oid: u32,
    pub order: Order,
    /// What each is to be, in that order.
    pub all: Vec<u8>,
    /// Bytes from here on have not been told, and whether all have to be shown.
    pub told: usize,
    pub shown: bool,
    pub asked: Option<u64>,
}

/// All that a board is told.
pub struct Program {
    pub(crate) says: [Option<Form>; Say::ALL.len()],
    pub(crate) hears: [Option<Form>; Hear::ALL.len()],
    pub(crate) whys: [[Option<u32>; 4]; 2],
    pub(crate) speed: f32,
    pub(crate) analog: u32,
    pub(crate) window: u32,
    /// What it is told at first, each behind how long it is, and what that adds up to.
    pub(crate) texts: Vec<u8>,
    pub(crate) crc: u32,
    pub(crate) motors: Vec<Motors>,
    pub(crate) enables: Vec<Enable>,
    pub(crate) drivers: Vec<Driver>,
    pub(crate) outs: Vec<Out>,
    pub(crate) sensors: Vec<Sensor>,
    pub(crate) switches: Vec<Switch>,
    pub(crate) lights: Option<Lights>,
    pub(crate) shakes: Vec<Shakes>,
    pub(crate) cell: Option<Cell>,
    /// [`Board::crash`].
    pub(crate) crash: bool,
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
    fn wires(&mut self, oid: u32, wires: &Wires) -> Option<()> {
        let Wires::Spi {
            soft, bus, speed, ..
        } = wires
        else {
            return Some(());
        };
        let words = self.words;
        let Some([miso, mosi, clock]) = soft else {
            let parts = [
                (P::Oid, oid),
                (P::Bus, words.bus(bus.as_deref())?),
                (P::Mode, 3),
                (P::Rate, *speed),
            ];
            return self.tell(Say::HardSpi, &parts, &[]);
        };
        let parts = [
            (P::Oid, oid),
            (P::Miso, words.pin(&miso.name)?),
            (P::Mosi, words.pin(&mosi.name)?),
            (P::Sclk, words.pin(&clock.name)?),
            (P::Mode, 3),
            (P::Rate, *speed),
            (P::PulseTicks, self.ticks(1.0 / *speed as f32)),
        ];
        let say = match words.can(Say::SoftSpi) {
            true => Say::SoftSpi,
            false => Say::OldSoftSpi,
        };
        self.tell(say, &parts, &[])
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
            outs: Vec::new(),
            sensors: Vec::new(),
            switches: Vec::new(),
            lights: None,
            shakes: Vec::new(),
            cell: None,
            crash: board.crash,
        };
        out.add_motors(&mut maker, &board.motors)?;
        for job in &board.jobs {
            out.add_job(&mut maker, board, job)?;
        }
        for one in &board.shakes {
            out.add_shakes(&mut maker, one)?;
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
            if let Some(enable) = &motor.enable
                && !enables.iter().any(|known| known.name == enable.name)
            {
                let inverted = enable.inverted;
                self.enables.push(Enable {
                    oid: maker.out(pin(enable)?, inverted, inverted, 0.0)?,
                    inverted,
                    is_on: false,
                });
                enables.push(enable);
            }
            let Some(driver) = &motor.driver else {
                continue;
            };
            match &driver.wires {
                Wires::Uart { rx, tx, .. } => {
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
                    self.add_driver(oid, driver);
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
                    self.add_driver(oid, driver);
                }
            }
        }
        for (wires, oid) in wires {
            maker.wires(oid, wires)?;
        }
        Some(())
    }

    /// An accelerometer. It is no reason not to print that a board does not know how to ask it.
    fn add_shakes(&mut self, maker: &mut Maker<'_>, one: &Accelerometer) -> Option<()> {
        let words = maker.words;
        let says = [Hear::Shakes, Hear::OldShakes];
        let knows = words.can(Say::ConfigShakes)
            && words.can(Say::Shakes)
            && words.can(Say::SpiSend)
            && says.iter().any(|hear| words.tells(*hear));
        let Wires::Spi { cs, .. } = &one.wires else {
            return Some(());
        };
        if !knows {
            return Some(());
        }
        let wires = maker.oid();
        let pin = words.pin(&cs.name)?;
        let parts = [(P::Oid, wires), (P::Pin, pin), (P::CsHigh, 0)];
        maker.tell(Say::ConfigSpi, &parts, &[])?;
        maker.wires(wires, &one.wires)?;
        let oid = maker.oid();
        maker.tell(Say::ConfigShakes, &[(P::Oid, oid), (P::Wires, wires)], &[])?;
        self.shakes.push(Shakes::new([oid, wires], one.axes));
        Some(())
    }

    /// A load cell, and what stops the motors for it.
    fn add_cell(
        &mut self,
        maker: &mut Maker<'_>,
        data: u32,
        cell: &crate::wiring::Cell,
    ) -> Option<()> {
        let words = maker.words;
        for say in [
            Say::Weigh,
            Say::AskCell,
            Say::Scale,
            Say::Filter,
            Say::Range,
            Say::Trigger,
            Say::WatchCell,
            Say::AskTrigger,
            Say::Sync,
            Say::StopOn,
        ] {
            words.can(say).then_some(())?;
        }
        for hear in [Hear::Shakes, Hear::Counted, Hear::Pushed] {
            words.tells(hear).then_some(())?;
        }
        let [reads, stops, filter, sync] = [(); 4].map(|()| maker.oid());
        let parts = [
            (P::Oid, reads),
            (P::Gain, cell.gain.into()),
            (P::Dout, data),
            (P::Sclk, words.pin(&cell.clock.name)?),
        ];
        maker.tell(Say::ConfigCell, &parts, &[])?;
        maker.tell(Say::ConfigFilter, &[(P::Oid, filter)], &[])?;
        let parts = [(P::Oid, stops), (P::Filter, filter)];
        maker.tell(Say::ConfigTrigger, &parts, &[])?;
        let parts = [(P::Oid, reads), (P::Trigger, stops)];
        maker.tell(Say::JoinCell, &parts, &[])?;
        maker.tell(Say::ConfigSync, &[(P::Oid, sync)], &[])?;
        self.cell = Some(Cell::new([reads, stops, filter], cell, words.speed));
        self.switches.push(Switch {
            at: 2,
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

    fn add_driver(&mut self, oid: u32, driver: &crate::wiring::Driver) {
        let (address, chain) = match &driver.wires {
            Wires::Uart { address, .. } => (Some(*address), [1, 1]),
            Wires::Spi { chain, .. } => (None, *chain),
        };
        let registers = &driver.registers;
        let mut all = Vec::with_capacity(registers.all.len() + 1);
        // What it has noticed so far.
        all.push((0x01, 7));
        all.extend_from_slice(&registers.all);
        let [feel, rest] = registers.feels.clone();
        self.drivers.push(Driver::new(
            oid,
            address,
            chain,
            [all, feel, rest, registers.crash.clone()],
        ));
    }

    fn add_job(
        &mut self,
        maker: &mut Maker<'_>,
        board: &Board,
        job: &crate::wiring::Job,
    ) -> Option<()> {
        let pin = maker.words.pin(&job.pin.name)?;
        let inverted = job.pin.inverted;
        match job.does {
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
            Does::Reads(at, limits) | Does::Warms(at, limits) => {
                let (reads, notes) = match job.does {
                    Does::Warms(..) => {
                        chip(&maker.words.chip).or_else(|| maker.words.lacks("temperature_mcu"))?
                    }
                    _ => (Reads::Curve(job.sensor), None),
                };
                if notes.is_some() {
                    maker.words.can(Say::Look).then_some(())?;
                    maker.words.tells(Hear::Looked).then_some(())?;
                }
                let oid = maker.oid();
                maker.tell(Say::ConfigAnalog, &[(P::Oid, oid), (P::Pin, pin)], &[])?;
                maker.words.can(Say::Analog).then_some(())?;
                self.sensors.push(Sensor {
                    at,
                    oid,
                    reads,
                    notes,
                    limits,
                    reading: None,
                    begun: false,
                });
            }
            Does::Weighs => self.add_cell(maker, pin, board.cell.as_ref()?)?,
            Does::Chain(count, order) => {
                let size = u32::from(count) * u32::from(order.1);
                let oid = maker.oid();
                let parts = [
                    (P::Oid, oid),
                    (P::Pin, pin),
                    (P::Size, size),
                    (P::BitMost, maker.ticks(0.000_004)),
                    (P::ResetLeast, maker.ticks(0.000_050)),
                ];
                maker.tell(Say::ConfigLights, &parts, &[])?;
                maker.words.can(Say::Lights).then_some(())?;
                maker.words.can(Say::ShowLights).then_some(())?;
                self.lights = Some(Lights {
                    oid,
                    order,
                    all: alloc::vec![0; size as usize],
                    told: 0,
                    shown: false,
                    asked: None,
                });
            }
            does => {
                let (longest, stays) = match does {
                    Does::Heats(_) | Does::Slot { heats: true, .. } => (HEATS, false),
                    // If the board stops by itself the nozzle's own fan goes on: it may be hot.
                    Does::NozzleFan | Does::Slot { stays: true, .. } => (0.0, true),
                    _ => (0.0, false),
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
                });
            }
        }
        Some(())
    }
}

impl Lights {
    /// Takes what one of them is told, or all.
    pub fn set(&mut self, told: &Colour) {
        let Order(order, len) = self.order;
        let order = &order[..usize::from(len)];
        for (i, light) in self.all.chunks_mut(order.len()).enumerate() {
            if told.light == 0 || usize::from(told.light) == i + 1 {
                for (to, from) in light.iter_mut().zip(order) {
                    *to = told.colour[usize::from(*from)];
                }
                self.told = self.told.min(i * order.len());
            }
        }
        if told.shows {
            self.shown = false;
        }
    }

    /// The next of what they have not been told, and where that goes.
    pub fn next(&mut self) -> Option<(usize, usize)> {
        let from = self.told;
        let to = (from + COLOURS).min(self.all.len());
        self.told = to;
        (from < to).then_some((from, to))
    }
}
