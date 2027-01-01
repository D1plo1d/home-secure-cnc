// SPDX-License-Identifier: AGPL-3.0-or-later

//! Every screen there is, looked at by a program: nothing is cut off, lies on something else
//! or is too small for a finger. And what fingers do.

extern crate std;

use crate::font::Size as Which;
use crate::panel::{Act, Page, Panel, Setup};
use crate::scene::{BAND_BYTES, BANDS, Colour, Rect, Scene, What};
use crate::strokes::joined;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use hs_boards::Stroke;
use hs_cnc::{Command, Ended, Fault, HeatFault, Place, Reason, Refusal, State, Status, Trouble};
use hs_shop::*;
use motion_sim::machine::{Machine, printer_profile};
use std::println;

/// This is asked for, in the first place.
fn want(job: Job, material: Material) -> Want {
    Want {
        job,
        spot: 0,
        material,
    }
}

/// A machine that stands however the test says.
struct Said {
    status: Status,
    asked: Vec<Command>,
    refuses: bool,
    place: Option<Place>,
}

impl Drive for Said {
    fn status(&self) -> Status {
        self.status
    }
    fn command(&mut self, command: Command) -> Result<(), Refusal> {
        self.asked.push(command);
        if self.refuses {
            Err(Refusal::Busy)
        } else {
            Ok(())
        }
    }
    fn wants(&self) -> Option<(u32, usize)> {
        None
    }
    fn place(&self) -> Option<Place> {
        self.place
    }
    fn return_to(&mut self, _: &Place, _: &[f32]) -> Result<(), Refusal> {
        self.status.state = State::Returning;
        self.status.job = true;
        Ok(())
    }
    fn feed(&mut self, _: u32, _: &[u8]) -> usize {
        0
    }
}

/// Something that happens to a printer.
type Change = fn(&mut Stage);

struct Stage {
    shop: Shop<Memory>,
    drive: Said,
    panel: Panel,
    now: u32,
    job: Job,
}

std::thread_local! {
    /// Which of the two screens it is.
    static SIZE: core::cell::Cell<Which> = const { core::cell::Cell::new(Which::Small) };
}

std::thread_local! {
    /// What it says things in.
    static TONGUE: core::cell::Cell<&'static str> = const { core::cell::Cell::new("") };
}

std::thread_local! {
    /// What there was no room for in another language, and how that would have been.
    static LONG_ONES: core::cell::RefCell<std::collections::BTreeSet<String>> = const { core::cell::RefCell::new(std::collections::BTreeSet::new()) };
}

pub(crate) fn too_long(english: &str, told: &str) {
    let what = format!(
        "{} {}: {english} | {told}",
        TONGUE.get(),
        SIZE.get() == Which::Large
    );
    LONG_ONES.with_borrow_mut(|all| all.insert(what));
}

const TONGUES: [&str; 8] = ["cs", "de", "es", "fr", "it", "ja", "pl", "uk"];

/// The same in each language, on the screen of a Prusa.
fn in_each(see: impl Fn()) {
    SIZE.set(Which::Large);
    for tongue in TONGUES {
        TONGUE.set(tongue);
        see();
    }
    TONGUE.set("");
}

/// The same on both.
fn on_both(see: impl Fn()) {
    for size in [Which::Small, Which::Large] {
        SIZE.set(size);
        see();
    }
}

const GCODE: &str =
    "; filament_type = PETG\n; layer_height = 0.2\nG28\nG1 X10 Y10 Z0.2 F3000\nG1 X90 E4000\n";

fn stage(name: &str) -> Stage {
    let limits = printer_profile().engine.limits;
    let config = StationConfig {
        name: "Ada".into(),
        can: Can {
            tools: hs_cnc::Tools::only(hs_cnc::Kind::Printer),
            model: String::new(),
            min: limits.min,
            max: limits.max,
            shape: Shape::Square,
            finest: 80,
            nozzle: 400,
            heat: [290.0, 110.0],
            spindle: 0.0,
            scale: 0.0,
            eyes: 0,
        },
        laser: None,
        turns: false,
        corner: [None; 3],
        moves: String::new(),
        cura: String::new(),
        way: 120.0,
        levels: false,
        bed: None,
        unchecked: false,
        unmeasured: false,
        things: Vec::new(),
        boards: Vec::new(),
        screws: Default::default(),
        slicing: String::new(),
        reach: None,
        places: Vec::new(),
        heads: false,
        settings: String::new(),
    };
    let mut shop = Shop::new([config].into(), Memory::new(1 << 20));
    let file = shop.begin_file(name, GCODE.len() as u32, None).unwrap();
    shop.piece(file, 0, GCODE.as_bytes()).unwrap();
    shop.end_file(file).unwrap();
    let part = Part {
        name: name.into(),
        files: [file].into(),
        copies: 1,
        ..Part::default()
    };
    let package = Package {
        name: name.into(),
        parts: [part].into(),
        copies: 1,
        ..Package::default()
    };
    let package = shop.add(package).unwrap();
    let mut status = Machine::new(printer_profile(), [5.0; 3])
        .controller
        .status();
    (status.heat, status.filament) = ([22.0; 2], None);
    (shop.tongue, shop.tongue_seen) = (TONGUE.get().into(), true);
    Stage {
        job: Job {
            home: HERE,
            token: 0,
            package,
            part: 0,
            set: 0,
            file,
        },
        shop,
        drive: Said {
            status,
            asked: Vec::new(),
            refuses: false,
            place: None,
        },
        panel: Panel::new(SIZE.get()),
        now: 1000,
    }
}

impl Stage {
    fn look(&mut self) -> Scene {
        self.now += 1000;
        let drive: &mut dyn Drive = &mut self.drive;
        self.panel.look(self.now, &self.shop, &[drive]);
        self.panel.scene().clone()
    }

    fn touch(&mut self, at: Option<(u16, u16)>) {
        self.now += 20;
        let (now, shop) = (self.now, &mut self.shop);
        self.panel.touch(now, at, shop, &mut [&mut self.drive]);
        let drive: &mut dyn Drive = &mut self.drive;
        self.panel.look(now, &self.shop, &[drive]);
    }

    fn place(&self, label: &str) -> (u16, u16) {
        let mut all = self.panel.scene().buttons.iter();
        let button = all.find(|b| b.label == label);
        button.unwrap_or_else(|| panic!("no {label}")).middle()
    }

    fn press(&mut self, label: &str) {
        // Once more, as nothing counts that has only just come to be there.
        self.look();
        self.look();
        self.touch(Some(self.place(label)));
        self.touch(None);
    }

    /// It is stopped in the middle of something, and could go on.
    fn is_cut_short(&mut self) {
        self.shop.stations[0].work = Work::Making(self.job);
        self.drive.place = Some(Place {
            at: 9_990,
            len: 10_000,
            heat: [240.0, 80.0],
            head: 0,
            heads: [210.0, 0.0, 0.0, 0.0],
            feeds: None,
            fan: 0.0,
            speed: 1.0,
            zero: [0.0; 3],
            mesh: None,
            made: [[0.0; 3], [100.0, 100.0, 20.0]],
            z: 20.0,
            raised: 0.0,
            stands: None,
            left_out: [None; hs_cnc::OUT],
        });
        let status = &mut self.drive.status;
        (status.state, status.job) = (State::Running, true);
        self.shop.tick(self.now, &mut [&mut self.drive]);
        let status = &mut self.drive.status;
        (status.state, status.job) = (State::Stopped(Fault::Pressed), false);
        status.ended = Some(Ended::Cancelled);
        self.shop.tick(self.now, &mut [&mut self.drive]);
        self.drive.status.state = State::Idle;
        assert!(self.shop.can_go_on(0));
    }

    /// The same, and nobody has pressed Stop, so its bed is kept warm.
    fn is_cut_short_and_warm(&mut self) {
        self.shop.stations[0].bed_rests = 100.0;
        self.is_cut_short();
        self.drive.place = None;
        self.shop.take_up(0, &mut self.drive).unwrap();
        let status = &mut self.drive.status;
        (status.state, status.job) = (State::Idle, false);
        (status.heat, status.heat_target) = ([22.0, 80.0], [0.0, 80.0]);
        self.shop.tick(self.now, &mut [&mut self.drive]);
        assert_eq!(self.shop.bed_waits_at(0), Some(80.0));
        assert_eq!(self.drive.asked.pop(), Some(Command::BedRests(80.0)));
    }

    /// Four AMSs and a holder.
    fn has_places(&mut self) {
        let spots = &mut self.shop.stations[0].spots;
        let mut place = Spot::default();
        for at in 0..17 {
            place.name = match at {
                16 => "Holder".into(),
                at => format!("AMS {}{}", char::from(b'A' + at / 4), at % 4 + 1),
            };
            let colour = ["#ffffff", "#7a4fb3", "", "#000000"][usize::from(at) % 4];
            place.loaded = (at % 5 != 3).then(|| Material {
                kind: "PLA".into(),
                colour: colour.into(),
                finish: String::new(),
            });
            place.at = at;
            match at {
                0 => spots[0] = place.clone(),
                _ => spots.push(place.clone()),
            }
        }
    }

    fn says(&mut self) -> String {
        self.look().words().collect::<Vec<_>>().join(" ")
    }

    /// A roll of this, on the machine.
    fn load(&mut self, kind: &str, colour: &str, left: Option<f32>) -> RollId {
        let id = self.roll(kind, colour, left);
        assert!(self.shop.is_loaded(0, 0, Some(id)));
        id
    }

    fn roll(&mut self, kind: &str, colour: &str, left: Option<f32>) -> RollId {
        let material = Material {
            kind: kind.into(),
            colour: colour.into(),
            finish: String::new(),
        };
        let size = Size {
            full: 330_000.0,
            weight: 3.0,
        };
        let new = NewRoll {
            left,
            size,
            ..NewRoll::default()
        };
        self.shop.add_roll(material, new)
    }
}

fn apart(a: &Rect, b: &Rect) -> bool {
    a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y
}

/// `long`: with names that nobody could show all of.
fn faults(what: &str, scene: &Scene, long: bool) -> Vec<String> {
    let mut faults = Vec::new();
    let mut check = |fine: bool, fault: String| {
        if !fine {
            faults.push(format!("{what}: {fault}"));
        }
    };
    let all: Vec<_> = scene.words().collect();
    let (wide, high) = scene.size.pixels();
    let within = |at: &Rect| {
        at.x >= 0 && at.y >= 0 && at.x + at.w <= wide as i32 && at.y + at.h <= high as i32
    };
    let mut texts = Vec::new();
    for item in &scene.items {
        check(within(&item.at), format!("{item:?} goes over the edge"));
        if let What::Text(_, text) = &item.what {
            check(
                long || !text.ends_with('…'),
                format!("{text:?} is cut off, of {all:?}"),
            );
            texts.push((item.at, text));
        }
    }
    for (i, (a, one)) in texts.iter().enumerate() {
        for (b, other) in &texts[i + 1..] {
            check(apart(a, b), format!("{one:?} lies on {other:?}"));
        }
        for button in scene.buttons.iter().filter(|b| b.act != Act::Next) {
            let inside = button.at.has(a.x, a.y) && button.at.has(a.x + a.w - 1, a.y + a.h - 1);
            check(
                inside || apart(a, &button.at),
                format!("{one:?} runs into {:?}", button.label),
            );
        }
    }
    for (i, button) in scene.buttons.iter().enumerate() {
        check(
            within(&button.at),
            format!("{:?} goes over the edge", button.label),
        );
        // 36 pixels are 6.5 mm on a screen of 2.8 inches.
        check(
            button.at.h >= 36 && button.at.w >= 68,
            format!("{:?} is too small", button.label),
        );
        for other in &scene.buttons[i + 1..] {
            check(
                apart(&button.at, &other.at),
                format!("{:?} lies on {:?}", button.label, other.label),
            );
        }
    }
    faults
}

fn sound(what: &str, scene: &Scene, long: bool) {
    let faults = faults(what, scene, long);
    assert!(faults.is_empty(), "{faults:#?}");
}

const LONG: &str = "Übergroße Lampenschirmhalterung für die Küche (Version 3, endgültig)";

/// Goes through every state that a printer can be in, each on a stage of its own.
fn every(mut see: impl FnMut(&str, Stage)) {
    let states: &[(&str, Change)] = &[
        ("unknown", |_| {}),
        ("ready", |s| {
            s.shop.stations[0].work = Work::Clear;
            s.load("PLA", "#ffffff", Some(103_000.0));
        }),
        ("without filament", |s| {
            s.shop.stations[0].work = Work::Clear
        }),
        ("filament in it", |s| {
            s.shop.stations[0].work = Work::Clear;
            s.drive.status.filament = Some(true);
        }),
        ("resting", |s| {
            s.shop.stations[0].work = Work::Clear;
            s.shop.stations[0].resting = true;
        }),
        ("homing", |s| {
            s.shop.stations[0].work = Work::Clear;
            s.drive.status.state = State::Homing;
        }),
        ("not tried", |s| s.shop.stations[0].config.unchecked = true),
        ("wants another", |s| {
            s.load("PLA", "#ffffff", None);
            s.shop.stations[0].work = Work::Clear;
            let wanted = Material {
                kind: "PETG".into(),
                colour: "#7a4fb3".into(),
                finish: String::new(),
            };
            s.shop.stations[0].wants = Some(want(s.job, wanted));
        }),
        ("too little", |s| {
            s.load("PETG", "#7a4fb3", Some(3000.0));
            s.shop.stations[0].work = Work::Clear;
            let wanted = s.shop.stations[0].spots[0].loaded.clone().unwrap();
            s.shop.stations[0].wants = Some(want(s.job, wanted));
        }),
        ("next", |s| {
            s.load("PETG", "#7a4fb3", Some(103_000.0));
            s.shop.stations[0].work = Work::Clear;
            s.shop.stations[0].by_hand = true;
            s.shop.stations[0].next = Some(s.job);
        }),
        ("fetching", |s| {
            s.shop.stations[0].work = Work::Fetching(s.job)
        }),
        ("done", |s| {
            s.shop.stations[0].work = Work::Done(s.job, Ended::Done)
        }),
        ("cancelled", |s| {
            s.shop.stations[0].work = Work::Done(s.job, Ended::Cancelled)
        }),
        ("cut short", Stage::is_cut_short),
        ("cut short, on its way off the print", |s| {
            s.is_cut_short();
            s.drive.status.state = State::Returning;
        }),
        ("cut short, warm", Stage::is_cut_short_and_warm),
        ("cut short, warm, given up", |s| {
            s.is_cut_short_and_warm();
            s.press("Give it up");
        }),
        ("many places", |s| {
            s.shop.stations[0].work = Work::Clear;
            s.has_places();
        }),
        ("many places, one lacks", |s| {
            s.shop.stations[0].work = Work::Clear;
            s.has_places();
            let material = Material {
                kind: "PETG".into(),
                colour: "#7a4fb3".into(),
                finish: String::new(),
            };
            s.shop.stations[0].wants = Some(Want {
                spot: 16,
                ..want(s.job, material)
            });
        }),
        ("pulled out", |s| {
            let id = s.roll("PLA", "#ffffff", None);
            s.shop.stations[0].off = Some(id);
        }),
    ];
    for name in ["lamp", LONG] {
        for (what, set) in states {
            let mut stage = stage(name);
            set(&mut stage);
            see(what, stage);
        }
        let making = |state: State| {
            let mut s = stage(name);
            s.load("PLA", "#ffffff", Some(103_000.0));
            s.shop.stations[0].work = Work::Making(s.job);
            let status = &mut s.drive.status;
            (status.state, status.job, status.heat) = (state, true, [288.0, 108.0]);
            (status.at, status.len, status.layer) = (9_990, 10_000, 1284);
            (status.heat_target, status.minutes_left) = ([240.0, 80.0], Some(1439));
            s
        };
        for state in [
            State::Homing,
            State::Running,
            State::Pausing,
            State::Resuming,
            State::Returning,
            State::Cancelling,
        ] {
            for heating in [false, true] {
                let mut stage = making(state);
                stage.drive.status.heating = heating;
                see(&format!("{state:?} {heating}"), stage);
            }
        }
        let mut stage = making(State::Running);
        let id = stage.shop.stations[0].spots[0].roll.unwrap();
        stage.shop.set_left(id, Some(1000.0));
        see("not enough for all of it", stage);
        for reason in [
            Reason::Asked,
            Reason::Program,
            Reason::Filament,
            Reason::Feed(1),
            Reason::RanOut,
            Reason::Stuck,
            Reason::Low,
            Reason::Height,
            Reason::Returned,
            Reason::Tool(12),
        ] {
            for rests in [0.0, 100.0, hs_shop::AS_PRINTED] {
                for loaded in [true, false] {
                    let mut stage = making(State::Waiting(reason));
                    stage.shop.stations[0].bed_rests = rests;
                    if !loaded {
                        stage.shop.stations[0].spots[0].loaded = None;
                    }
                    see(&format!("{reason:?} {rests} {loaded}"), stage);
                }
            }
        }
        let heat = [
            HeatFault::Sensor,
            HeatFault::TooHot,
            HeatFault::NotHeating,
            HeatFault::LosingHeat,
        ];
        let heat = heat
            .iter()
            .flat_map(|f| [Fault::Heat(0, *f), Fault::Heat(1, *f)]);
        let others = [
            Fault::Pressed,
            Fault::Switch(0),
            Fault::Switch(2),
            Fault::Motion,
        ];
        for fault in heat.chain(others) {
            for shape in [Shape::Square, Shape::Round(100.0)] {
                let mut stage = making(State::Stopped(fault));
                stage.shop.stations[0].config.levels = shape == Shape::Square;
                stage.shop.stations[0].config.can.shape = shape;
                see(&format!("{fault:?} {shape:?}"), stage);
            }
        }
        for trouble in [
            Trouble::Unreadable,
            Trouble::OutOfBounds,
            Trouble::NotHomed,
            Trouble::Cold,
            Trouble::TooHot,
            Trouble::CannotDo,
            Trouble::NoTouch,
            Trouble::Pin,
            Trouble::Pressed,
            Trouble::TooMuch,
            Trouble::TooFast,
            Trouble::Fades,
            Trouble::Unsteady,
            Trouble::Uneven,
            Trouble::Macro,
            Trouble::NoShake,
            Trouble::Useless,
        ] {
            for shape in [Shape::Square, Shape::Belt(200.0)] {
                let mut s = self::stage(name);
                s.shop.stations[0].config.can.shape = shape;
                s.shop.stations[0].work = Work::Done(s.job, Ended::Failed(trouble, 1_234_567));
                see(&format!("{trouble:?} {shape:?}"), s);
            }
        }
        // A laser has other things to say.
        let laser = |state: State| {
            let mut s = making(state);
            let station = &mut s.shop.stations[0];
            station.spots[0].loaded = None;
            station.config.can.tools = hs_cnc::Tools::only(hs_cnc::Kind::Laser);
            let status = &mut s.drive.status;
            status.tool = hs_cnc::Kind::Laser;
            (status.heat, status.heat_target, status.layer) = ([0.0; 2], [0.0; 2], 0);
            s
        };
        for state in [
            State::Running,
            State::Waiting(Reason::Asked),
            State::Waiting(Reason::Lid),
            State::Waiting(Reason::Cooling),
            State::Waiting(Reason::Program),
        ] {
            for (open, uncooled) in [(false, false), (true, false), (false, true)] {
                let mut stage = laser(state);
                let status = &mut stage.drive.status;
                (status.open, status.uncooled) = (open, uncooled);
                status.may_light = !open && !uncooled;
                see(&format!("laser {state:?} {open} {uncooled}"), stage);
            }
        }
        for homed in [false, true] {
            let mut stage = laser(State::Idle);
            stage.drive.status.job = false;
            stage.drive.status.homed = [homed; 3];
            stage.shop.stations[0].work = Work::SetUp(stage.job);
            see(&format!("laser to set up {homed}"), stage);
        }
        for corner in [
            [Some(false); 3],
            [Some(false), Some(true), Some(true)],
            [None, Some(false), None],
            [None, None, Some(true)],
        ] {
            let mut stage = laser(State::Idle);
            (stage.drive.status.job, stage.drive.status.lost) = (false, true);
            stage.shop.stations[0].config.corner = corner;
            stage.shop.stations[0].work = Work::SetUp(stage.job);
            see(&format!("pushed by hand {corner:?}"), stage);
        }
        // Each step of a change of filament, before and in the middle of a print.
        for step in [
            Step::HeatOld,
            Step::Unload,
            Step::TakeAway,
            Step::HeatNew,
            Step::PushIn,
            Step::Load,
            Step::Look,
        ] {
            for (state, spent, old) in [
                (State::Idle, false, false),
                (State::Idle, false, true),
                (State::Waiting(Reason::RanOut), true, true),
            ] {
                let mut stage = making(state);
                let to = stage.roll("PETG", "#7a4fb3", Some(330_000.0));
                assert!(stage.shop.change_roll(0, 0, Some(to), &mut stage.drive));
                let was = stage.shop.stations[0].spots[0].roll;
                let guide = stage.shop.stations[0].guide.as_mut().unwrap();
                (guide.step, guide.spent) = (step, spent);
                guide.old = was.filter(|_| old);
                stage.drive.status.filament = Some(false);
                see(&format!("{step:?} {state:?} {spent} {old}"), stage);
            }
        }
    }
}

#[test]
fn every_screen_is_whole() {
    on_both(every_screen_is_whole_there);
}

fn every_screen_is_whole_there() {
    let (mut seen, mut all) = (0, Vec::new());
    every(|what, mut stage| {
        let long = stage.shop.queue.packages[0].name == LONG;
        for (how, locked, refused) in [
            ("", false, false),
            ("locked", true, false),
            ("refused", false, true),
        ] {
            stage.shop.screen_locked = locked;
            if refused && stage.drive.status.state == State::Running {
                // With a line about what cannot be done.
                stage.drive.refuses = true;
                stage.press("Pause");
                assert!(stage.says().contains("doing something else"));
            }
            let scene = stage.look();
            all.extend(faults(&format!("{what} {how} {long}"), &scene, long));
            if locked {
                assert!(scene.buttons.iter().all(|b| b.label == "Stop"), "{what}");
            }
            let on = stage.drive.status.heat_target != [0.0; 2]
                && !matches!(stage.drive.status.state, State::Stopped(_));
            if on {
                assert!(scene.buttons.iter().any(|b| b.label == "Stop"), "{what}");
            }
            seen += 1;
        }
    });
    assert!(all.is_empty(), "{all:#?}");
    println!("{seen} screens");
    assert!(seen > 300);
}

/// Whoever is at the screen first is told that nobody has checked how it is translated, and can go back to English. Why
/// everything is off is there in both.
#[test]
fn a_translation_that_nobody_has_checked_says_so() {
    SIZE.set(Which::Large);
    let mut stage = stage("lamp");
    stage.shop.stations[0].work = Work::Clear;
    (stage.shop.tongue, stage.shop.tongue_seen) = ("de".into(), false);
    assert!(stage.says().contains("Niemand hat es geprüft."));
    stage.press("I understand");
    assert!(stage.shop.tongue_seen);
    let says = stage.says();
    assert!(
        says.contains("Bereit") && !says.contains("geprüft"),
        "{says}"
    );
    stage.drive.status.state = State::Stopped(Fault::Crashed);
    let says = stage.says();
    assert!(says.contains("Der Kopf ist gegen etwas gestoßen"), "{says}");
    assert!(
        says.contains("The head ran into something. Everything is off."),
        "{says}"
    );
    stage.drive.status.state = State::Idle;
    stage.shop.tongue_seen = false;
    stage.press("Back to English");
    assert_eq!(stage.shop.tongue, "");
    assert!(stage.says().contains("Ready"));
    // A name is not put into another language, nor one that this software does not have.
    stage.shop.tongue = "xx".into();
    assert!(stage.says().contains("Ready"));
    stage.shop.stations[0].config.name = "Bed".into();
    (stage.shop.tongue, stage.shop.tongue_seen) = ("de".into(), true);
    assert!(stage.look().words().any(|word| word == "Bed"));
}

/// In each language, too. What there is no room for is in English there, but on the screen of a Prusa that is so of nothing.
#[test]
fn every_screen_is_whole_in_each_language() {
    in_each(|| {
        let mut all = Vec::new();
        every(|what, mut stage| {
            let long = stage.shop.queue.packages[0].name == LONG;
            for seen in [true, false] {
                stage.shop.tongue_seen = seen;
                let scene = stage.look();
                all.extend(faults(
                    &format!("{} {what} {long}", TONGUE.get()),
                    &scene,
                    long,
                ));
            }
        });
        assert!(all.is_empty(), "{all:#?}");
    });
    LONG_ONES.with_borrow(|all| {
        let short = all.iter().filter(|it| !it.contains("Lampenschirm"));
        let all: Vec<_> = short.collect();
        assert!(all.is_empty(), "{} of them: {all:#?}", all.len());
    });
}

#[test]
fn what_can_be_opened_is_whole() {
    on_both(what_can_be_opened_is_whole_there);
}

fn what_can_be_opened_is_whole_there() {
    let mut stage = stage("lamp");
    stage.shop.stations[0].work = Work::Clear;
    for k in 0..12 {
        let colours = ["#7a4fb3", "#ffffff", "#123456"];
        stage.roll("PETG", colours[k % 3], Some(20_000.0 * k as f32));
    }
    stage.load("PC", "#7a4fb3", Some(3000.0));
    let wanted = Material {
        kind: "PETG".into(),
        colour: "#ffffff".into(),
        finish: String::new(),
    };
    stage.shop.stations[0].wants = Some(want(stage.job, wanted));
    stage.drive.status.heat_target = [200.0, 60.0];
    stage.press("Change the filament");
    sound("filament", &stage.look(), false);
    let places = |stage: &Stage| stage.panel.scene().buttons.len();
    assert_eq!(places(&stage), 7);
    stage.press("A roll that was on before");
    let mut rolls = Vec::new();
    loop {
        let scene = stage.look();
        sound("rolls", &scene, false);
        let labels = scene.buttons.iter().map(|b| b.label.clone());
        rolls.extend(labels.filter(|label| label.contains("PETG")));
        if !scene.buttons.iter().any(|b| b.label == "More") {
            break;
        }
        stage.press("More");
    }
    assert_eq!(
        rolls.len(),
        12,
        "all rolls but the one that is on: {rolls:?}"
    );
    assert!(
        rolls[0].contains("white"),
        "what is wanted comes first: {rolls:?}"
    );
    stage.press("Back");
    stage.press("Another: say what it is");
    sound("kinds", &stage.look(), false);
    stage.press("TPU");
    sound("colours", &stage.look(), false);
    stage.press("purple");
    let guide = stage.shop.stations[0].guide.as_ref().expect("it begins");
    let to = guide.to.clone().unwrap();
    assert_eq!((&*to.kind, &*to.colour), ("TPU", "#7a4fb3"));
}

#[test]
fn a_finger_presses_what_it_went_down_on() {
    let mut stage = stage("lamp");
    stage.shop.stations[0].work = Work::Making(stage.job);
    stage.drive.status.state = State::Running;
    stage.drive.status.job = true;
    stage.drive.status.heat_target = [200.0, 60.0];
    stage.look();
    stage.now += 1000;
    let (pause, stop) = (stage.place("Pause"), stage.place("Stop"));

    // Nothing happens while it is there, and nothing if it leaves somewhere else.
    stage.touch(Some(pause));
    stage.touch(Some(pause));
    assert!(stage.drive.asked.is_empty());
    stage.touch(Some(stop));
    stage.touch(None);
    assert!(stage.drive.asked.is_empty());
    // It may move on the button.
    stage.touch(Some(pause));
    stage.touch(Some((pause.0 + 40, pause.1 - 10)));
    stage.touch(None);
    assert_eq!(stage.drive.asked, [Command::Pause]);

    // What comes to be under it meanwhile is not pressed.
    stage.touch(Some(pause));
    stage.drive.status.state = State::Waiting(Reason::Asked);
    stage.touch(Some(pause));
    stage.touch(None);
    assert_eq!(stage.drive.asked.len(), 1);
    // Nor what has only just come to be there: somebody taps twice.
    stage.drive.status.state = State::Running;
    stage.touch(None);
    stage.touch(Some(pause));
    stage.touch(None);
    assert_eq!(stage.drive.asked.len(), 1);
    // That goes for a third of a second.
    stage.press("Pause");
    assert_eq!(stage.drive.asked.len(), 2);

    // Stop stops, on every page.
    stage.drive.status.state = State::Waiting(Reason::Asked);
    stage.load("PLA", "", None);
    stage.press("Filament");
    stage.press("Stop");
    assert_eq!(stage.drive.asked.last(), Some(&Command::Stop));
}

#[test]
fn giving_up_takes_two_presses() {
    let mut stage = stage("lamp");
    stage.load("PLA", "", None);
    stage.shop.stations[0].work = Work::Making(stage.job);
    stage.drive.status.state = State::Waiting(Reason::Asked);
    stage.drive.status.job = true;
    stage.press("Give up");
    assert!(stage.drive.asked.is_empty());
    assert!(stage.says().contains("Give up lamp?"));
    stage.press("No");
    assert!(stage.says().contains("Paused"));
    stage.press("Give up");
    stage.press("Give up");
    assert_eq!(stage.drive.asked, [Command::Cancel]);
}

#[test]
fn a_planned_pause_says_what_becomes_of_the_bed() {
    let mut stage = stage("lamp");
    stage.load("PLA", "", None);
    stage.shop.stations[0].work = Work::Making(stage.job);
    stage.drive.status.state = State::Waiting(Reason::Program);
    stage.drive.status.job = true;
    let says = stage.says();
    assert!(
        says.contains("The print waits for you") && says.contains("After 10 minutes"),
        "{says}"
    );
    stage.press("Carry on");
    assert_eq!(stage.drive.asked, [Command::Resume]);
}

#[test]
fn it_asks_before_it_goes_on_after_the_power_went() {
    let mut stage = stage("lamp");
    stage.load("PLA", "", None);
    stage.is_cut_short();
    let says = stage.says();
    assert!(
        says.contains("Go on with lamp?") && says.contains("99%"),
        "{says}"
    );
    // Giving it up takes two presses.
    stage.press("Give it up");
    assert!(stage.says().contains("Take off what there is"));
    stage.press("Back");
    stage.press("Go on");
    assert!(stage.says().contains("Reading how far it was"));
    let status = &mut stage.drive.status;
    status.heat_target = [200.0, 80.0];
    assert!(stage.says().contains("Warming up"));
    stage.drive.status.state = State::Waiting(Reason::Height);
    stage.press("Down 1 mm");
    stage.press("Down 0.05 mm");
    stage.press("Up 0.05 mm");
    stage.press("It drags");
    stage.drive.status.state = State::Waiting(Reason::Returned);
    stage.press("Carry on");
    let asked = [
        Command::Trim(-1.0),
        Command::Trim(-0.05),
        Command::Trim(0.05),
        Command::Touches(0.1),
        Command::Resume,
    ];
    assert_eq!(stage.drive.asked, asked);

    // Whoever gives it up can have the bed cool first.
    let mut stage = self::stage("lamp");
    stage.is_cut_short_and_warm();
    stage.press("Give it up");
    assert!(stage.says().contains("80 °C"));
    stage.press("Let the bed cool");
    assert_eq!(stage.drive.asked, [Command::Heat(1, 0.0)]);
    assert_eq!(stage.shop.bed_waits_at(0), None);
    assert!(stage.says().contains("Take off what there is"));
    assert!(!stage.says().contains("80 °C."));

    let mut stage = self::stage("lamp");
    stage.is_cut_short();
    stage.press("Give it up");
    stage.press("It is empty");
    assert_eq!(stage.shop.stations[0].work, Work::Clear);
    assert!(stage.drive.asked.is_empty());
}

#[test]
fn it_goes_dark_when_there_is_nothing_to_see() {
    let mut stage = stage("lamp");
    stage.shop.stations[0].work = Work::Clear;
    stage.press("Put filament in");
    assert!(stage.says().contains("What is it?"));
    // What was opened is closed after a minute.
    stage.now += 61_000;
    assert!(stage.says().contains("Ready"));
    assert!(!stage.panel.is_dark());
    stage.now += 600_000;
    stage.look();
    assert!(stage.panel.is_dark());
    // The first touch only wakes it.
    let there = stage.place("Put filament in");
    stage.touch(Some(there));
    stage.touch(None);
    assert!(!stage.panel.is_dark());
    assert!(stage.says().contains("Ready"));
    // It is on while something is made, however long.
    stage.drive.status.state = State::Running;
    stage.drive.status.job = true;
    stage.look();
    stage.now += 3_600_000;
    stage.look();
    assert!(!stage.panel.is_dark());
    // And for a while after.
    stage.drive.status.state = State::Idle;
    stage.drive.status.job = false;
    stage.look();
    assert!(!stage.panel.is_dark());
}

/// Only the bands whose mark is another are sent, so all others have to look as before.
#[test]
fn bands_with_the_same_mark_look_the_same() {
    let mut last: Option<Scene> = None;
    let (mut same, mut other) = (0, 0);
    every(|what, mut stage| {
        let scene = stage.look();
        if let Some(last) = &last {
            let (a, b) = (last.marks(), scene.marks());
            for band in 0..BANDS {
                let mut pixels = [[0; BAND_BYTES]; 2];
                last.band(band, &mut pixels[0]);
                scene.band(band, &mut pixels[1]);
                if a[band] == b[band] {
                    assert!(pixels[0] == pixels[1], "{what}: band {band}");
                    same += 1;
                } else {
                    other += 1;
                }
            }
        }
        last = Some(scene);
    });
    assert!(same > 1000 && other > 1000, "{same} {other}");
}

#[test]
fn the_code_to_set_it_up_with_is_shown_until_somebody_owns_it() {
    on_both(the_code_to_set_it_up_with_is_shown_until_somebody_owns_it_there);
}

fn the_code_to_set_it_up_with_is_shown_until_somebody_owns_it_there() {
    let code = "A".repeat(216);
    let link = format!("https://d1plo1d.github.io/home-safe/#{code}");
    let local = "http://localhost:8080/?room=http://localhost:8080&at=127.0.0.1:54321#";
    let mut stage = stage("lamp");
    stage.shop.stations.clear();
    for link in [link.clone(), format!("{local}{code}")] {
        for stands in [
            Setup::Waiting,
            Setup::Hearing,
            Setup::Joining,
            Setup::WrongPassword,
            Setup::NoNetwork,
            Setup::TooQuiet,
            Setup::NotMine,
        ] {
            stage.panel.set_up(Some(&link), &link, stands);
            let scene = stage.look();
            sound(&format!("{stands:?}"), &scene, false);
            assert!(scene.items.iter().any(|i| matches!(i.what, What::Code(_))));
            // No word is broken in two, for all that there is little room beside it.
            let (title, text) = crate::words::setting_up(stands);
            let shown = scene.words().collect::<Vec<_>>().join(" ");
            assert_eq!(shown, format!("{title} {text}"));
        }
        // It waits as long as it takes.
        stage.now += 3_600_000;
        stage.look();
        assert!(!stage.panel.is_dark());
    }
    // A link that has no room is not cut off: then there is the one that came with it.
    stage
        .panel
        .set_up(Some(&"a".repeat(500)), "", Setup::Waiting);
    assert!(stage.says().contains("came with it"));
    // With an owner it is gone.
    stage.panel.set_up(Some(&link), &link, Setup::Joining);
    stage.look();
    stage.panel.set_up(None, "", Setup::Waiting);
    let scene = stage.look();
    assert!(!scene.items.iter().any(|i| matches!(i.what, What::Code(_))));
    assert!(stage.says().contains("Which printer is this?"));
}

#[test]
fn whoever_has_lost_their_phone_gets_a_code_for_a_new_one() {
    on_both(whoever_has_lost_their_phone_gets_a_code_for_a_new_one_there);
}

fn whoever_has_lost_their_phone_gets_a_code_for_a_new_one_there() {
    let link = format!("https://d1plo1d.github.io/home-safe/#{}", "A".repeat(216));
    let has_code = |scene: &Scene| scene.items.iter().any(|i| matches!(i.what, What::Code(_)));
    let mut stage = stage("lamp");
    stage.shop.stations[0].work = Work::Clear;
    for (locked, tongue) in [(false, ""), (true, ""), (false, "de"), (false, "ja")] {
        // The buttons are locked in the app, which they do not have any more.
        (stage.shop.screen_locked, stage.shop.tongue) = (locked, tongue.into());
        stage.panel.set_up(None, &link, Setup::Waiting);
        sound("with a way back", &stage.look(), false);
        stage.press("Lost your phone?");
        let scene = stage.look();
        sound("the way back", &scene, false);
        assert!(has_code(&scene));
        // They have to get the new one out first, but it does not stay for ever.
        stage.now += 200_000;
        assert!(has_code(&stage.look()));
        stage.press("Back");
        assert!(!has_code(&stage.look()));
        stage.press("Lost your phone?");
        stage.now += 400_000;
        assert!(!has_code(&stage.look()));
    }
    // What is on can be stopped, and that is what the place is for then.
    stage.press("Lost your phone?");
    stage.drive.status.heat_target = [200.0, 0.0];
    assert!(!has_code(&stage.look()));
    stage.press("Stop");
}

#[test]
fn what_is_on_can_be_stopped_also_if_nobody_owns_it() {
    let mut stage = stage("lamp");
    stage
        .panel
        .set_up(Some("https://example.com"), "", Setup::Waiting);
    assert!(stage.says().contains("Set me up"));
    stage.drive.status.heat_target = [200.0, 0.0];
    stage.press("Stop");
    assert_eq!(stage.drive.asked, [Command::Stop]);
}

#[test]
fn nothing_is_said_of_a_machine_that_is_not_there() {
    let mut stage = stage("lamp");
    stage.shop.stations.clear();
    let scene = stage.look();
    sound("empty", &scene, false);
    assert!(scene.buttons.is_empty());
    assert!(stage.says().contains("with your phone"));
    let _ = (Act::Show(Page::Home), LONG.to_string());
}

#[test]
fn filament_goes_where_somebody_says() {
    on_both(filament_goes_where_somebody_says_there);
}

fn filament_goes_where_somebody_says_there() {
    let mut stage = stage("lamp");
    stage.shop.stations[0].work = Work::Clear;
    stage.has_places();
    stage.press("Change the filament");
    let scene = stage.look();
    sound("places", &scene, false);
    assert!(scene.buttons.iter().any(|b| b.label == "AMS A4: empty"));
    for _ in 0..3 {
        stage.press("More");
    }
    let scene = stage.look();
    sound("the last places", &scene, false);
    assert!(scene.buttons.iter().any(|b| b.label == "Holder: white PLA"));
    // Only taken out there.
    stage.press("Holder: white PLA");
    sound("one of them", &stage.look(), false);
}

/// What a display shows that was told this.
fn draw(all: &[Stroke], shown: &mut [Colour], wide: usize) {
    for Stroke { at, ground, ink } in all {
        let [x, y, w, h] = at.map(usize::from);
        let mut pixels = (0..w * h).map(|i| (y + i / w) * wide + x + i % w);
        let Some((ink, bytes)) = ink else {
            let [r, g, b] = *ground;
            pixels.for_each(|at| shown[at] = Colour(r, g, b));
            continue;
        };
        for byte in bytes {
            let level = i32::from(byte >> 4);
            let mix = |from: u8, to: u8| {
                (i32::from(from) + (i32::from(to) - i32::from(from)) * level / 15) as u8
            };
            let is = Colour(
                mix(ground[0], ink[0]),
                mix(ground[1], ink[1]),
                mix(ground[2], ink[2]),
            );
            for _ in 0..=byte & 15 {
                shown[pixels.next().expect("no more than there is room for")] = is;
            }
        }
        assert_eq!(pixels.next(), None);
    }
}

/// The same pixels, though it is told of them in fewer words.
#[test]
fn strokes_are_the_same_picture() {
    SIZE.set(Which::Large);
    let (wide, high) = Which::Large.pixels();
    let mut shown = std::vec![Colour(1, 2, 3); wide * high];
    let mut marks = None;
    let (mut most, mut sum, mut count, mut lots) = (0, 0, 0, 0);
    let mut see = |what: &str, scene: &Scene| {
        let now = scene.marks();
        let bands = 0..scene.bands();
        let other =
            bands.filter(|band| marks.is_none_or(|marks: crate::Marks| marks[*band] != now[*band]));
        let all = joined(other.flat_map(|band| scene.strokes(band)).collect());
        marks = Some(now);
        draw(&all, &mut shown, wide);
        let mut row = std::vec![Colour::default(); wide];
        for y in 0..high {
            scene.row(y as i32, &mut row);
            for (x, (is, want)) in shown[y * wide..].iter().zip(&row).enumerate() {
                let apart =
                    [(is.0, want.0), (is.1, want.1), (is.2, want.2)].map(|(a, b)| a.abs_diff(b));
                assert!(
                    apart.iter().all(|d| *d <= 10),
                    "{what}: {x} {y}: {is:?} {want:?}"
                );
            }
        }
        // To look at them: `SCREENS=<directory> cargo test -p hs-screen strokes`.
        if let Ok(dir) = std::env::var("SCREENS") {
            let mut file = format!("P6 {wide} {high} 255\n").into_bytes();
            file.extend(shown.iter().flat_map(|c| [c.0, c.1, c.2]));
            std::fs::write(
                format!("{dir}/{count:03}-{}.ppm", what.replace(['/', ' '], "-")),
                file,
            )
            .unwrap();
        }
        let bytes = |s: &Stroke| 24 + s.ink.as_ref().map_or(0, |(_, bytes)| bytes.len());
        let bytes: usize = all.iter().map(bytes).sum();
        (most, sum, count) = (most.max(bytes), sum + bytes, count + 1);
        lots = lots.max(all.len());
    };
    every(|what, mut stage| see(what, &stage.look()));
    for tongue in TONGUES {
        let mut stage = stage("lamp");
        (stage.shop.tongue, stage.shop.tongue_seen) = (tongue.into(), false);
        see(&format!("{tongue} warns"), &stage.look());
        stage.drive.status.state = State::Stopped(Fault::Crashed);
        see(&format!("{tongue} stopped"), &stage.look());
    }
    let mut stage = stage("lamp");
    stage.shop.stations[0].work = Work::Clear;
    stage.press("Put filament in");
    see("kinds", &stage.look());
    stage.press("PETG");
    see("colours", &stage.look());
    stage.panel.set_up(
        Some(&format!(
            "https://d1plo1d.github.io/home-safe/#{}",
            "A".repeat(216)
        )),
        "",
        Setup::Waiting,
    );
    stage.shop.stations.clear();
    see("code", &stage.look());
    println!(
        "{count} pictures, {} bytes each, {most} at most, {lots} strokes at most",
        sum / count
    );
    // All of it, with letters, is some 460 kB as pixels.
    assert!(most < 40_000, "{most}");
}

impl Stage {
    fn knob(&mut self, turned: i32, pressed: bool) {
        self.now += 1000;
        let (now, shop) = (self.now, &mut self.shop);
        self.panel
            .knob(now, turned, pressed, shop, &mut [&mut self.drive]);
        let drive: &mut dyn Drive = &mut self.drive;
        self.panel.look(now, &self.shop, &[drive]);
    }

    fn focus(&self) -> Option<String> {
        let scene = self.panel.scene();
        let mut all = scene.buttons.iter();
        let is = all.find(|button| Some(&button.act) == scene.focus.as_ref());
        is.map(|button| button.label.clone())
    }
}

/// Everything that a CORE One asks somebody by itself fits on its own screen, with its answers.
#[test]
fn what_a_printer_asks_is_whole() {
    SIZE.set(Which::Large);
    what_a_printer_asks_is_whole_there();
}

/// In each language, too.
#[test]
fn what_a_printer_asks_is_whole_in_each_language() {
    in_each(what_a_printer_asks_is_whole_there);
    LONG_ONES.with_borrow(|all| assert!(all.is_empty(), "{} of them: {all:#?}", all.len()));
}

fn what_a_printer_asks_is_whole_there() {
    let all = [
        include_str!("../../../tools/printers/prusa/service.cfg"),
        include_str!("../../../tools/printers/prusa/hotend.cfg"),
        include_str!("../../../tools/printers/prusa/gcode.cfg"),
        include_str!("../../../tools/printers/prusa/mmu.cfg"),
        include_str!("../../../tools/printers/prusa/indx.cfg"),
        include_str!("../../../tools/printers/prusa/indx-find.cfg"),
        include_str!("../../../tools/printers/prusa/indx-offsets.cfg"),
    ];
    let lines = all.into_iter().flat_map(str::lines).map(str::trim);
    let (mut count, mut wrong) = (0, Vec::new());
    for line in lines.filter(|line| line.starts_with("_ASK ") && line.contains("TITLE=\"")) {
        // What is worked out is some number or word.
        let mut bare = String::new();
        let mut deep = 0;
        for letter in line.chars() {
            match letter {
                '{' => deep += 1,
                '}' if deep == 1 => (deep, bare) = (0, bare + "123"),
                '}' => deep -= 1,
                _ if deep == 0 => bare.push(letter),
                _ => {}
            }
        }
        let of = |key: &str| {
            let (_, rest) = bare.split_once(&format!("{key}=\""))?;
            rest.split_once('"').map(|(is, _)| is)
        };
        let mut stage = stage("lamp");
        stage.shop.stations[0].work = Work::Clear;
        let macros = &mut stage.shop.stations[0];
        macros.hears(&format!("action:prompt_begin {}", of("TITLE").unwrap()));
        for text in of("TEXT").unwrap_or("").split('~') {
            macros.hears(&format!("action:prompt_text {text}"));
        }
        for button in of("B").unwrap_or("Close|_ASKED").split('~') {
            macros.hears(&format!("action:prompt_button {button}"));
        }
        macros.hears("action:prompt_show");
        let scene = stage.look();
        assert!(
            !TONGUE.get().is_empty() || stage.says().contains(of("TITLE").unwrap()),
            "{line}: {}",
            stage.says()
        );
        wrong.extend(faults(line, &scene, false));
        count += 1;
        // The first answer is what the printer does then.
        stage.knob(0, true);
        stage.knob(0, true);
        assert!(
            matches!(&stage.drive.asked[..], [Command::Errand]),
            "{:?}",
            stage.drive.asked
        );
    }
    assert!(count > 15, "{count}");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_knob_does_all_that_fingers_do() {
    on_both(|| {
        let mut stage = stage("lamp");
        stage.shop.stations[0].work = Work::Clear;
        stage.look();
        assert_eq!(stage.focus(), None);
        // What is turned or pressed first only shows where it is.
        stage.knob(0, true);
        assert_eq!(stage.focus().as_deref(), Some("Put filament in"));
        stage.knob(0, true);
        assert_eq!(stage.focus().as_deref(), Some("PLA"));
        sound("kinds", &stage.look(), false);
        stage.knob(1, false);
        assert_eq!(stage.focus().as_deref(), Some("PETG"));
        stage.knob(-1, false);
        stage.knob(-1, false);
        assert_eq!(stage.focus().as_deref(), Some("Back"));
        // It ends there.
        stage.knob(-5, false);
        assert_eq!(stage.focus().as_deref(), Some("Back"));
        stage.knob(2, false);
        stage.knob(0, true);
        // Colours look like themselves, and have a line below.
        stage.knob(3, false);
        sound("colours", &stage.look(), false);
        let name = stage.focus().unwrap();
        stage.knob(0, true);
        let guide = stage.shop.stations[0].guide.as_ref();
        assert_eq!(
            guide.expect("it begins").to.as_ref().unwrap().kind,
            "PETG",
            "{name}"
        );
        // A finger takes the frame away.
        stage.touch(Some((160, 60)));
        stage.touch(None);
        assert_eq!(stage.focus(), None);
        // It never begins at what stops everything, but gets there.
        stage.shop.stations[0].guide = None;
        stage.drive.asked.clear();
        stage.shop.stations[0].work = Work::Making(stage.job);
        (stage.drive.status.state, stage.drive.status.job) = (State::Running, true);
        stage.drive.status.heat_target = [200.0, 60.0];
        stage.look();
        stage.knob(0, true);
        assert_eq!(stage.focus().as_deref(), Some("Pause"));
        stage.knob(-1, false);
        assert_eq!(stage.focus().as_deref(), Some("Stop"));
        assert!(stage.drive.asked.is_empty());
        stage.knob(0, true);
        assert_eq!(stage.drive.asked, [Command::Stop]);
    });
}
