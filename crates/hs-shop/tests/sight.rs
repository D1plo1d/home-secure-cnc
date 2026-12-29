// SPDX-License-Identifier: AGPL-3.0-or-later

//! A machine finds its way by cameras: from what learns how they see it to parts on a board. The
//! machine, the table and the cameras are not there; the controller, the shop and what looks at the
//! pictures are the real ones. Nothing but pictures says where anything is.

mod works;

use hs_cnc::{Ended, State};
use hs_see::{Grey, Seeker, Sought};
use hs_shop::{By, Camera, Fit, Never, Sees, StationConfig, Work};
use hs_wire::{self as w, AnswerWhat as Said};
use motion_sim::jig::{Flat, Is, Jig, Lens, Part};
use works::{Works, ask, command, look};

const SETTINGS: &str = "
[printer]
kinematics: corexy
max_velocity: 300
max_accel: 3000
max_z_velocity: 40
max_z_accel: 800
[stepper_x]
rotation_distance: 40
microsteps: 16
position_max: 300
position_endstop: 0
endstop_pin: ^!
[stepper_y]
rotation_distance: 40
microsteps: 16
position_max: 200
position_endstop: 0
endstop_pin: ^!
[stepper_z]
rotation_distance: 8
microsteps: 16
position_max: 60
position_endstop: 60
homing_positive_dir: true
endstop_pin: ^!
";
const NEEDLE: &str = "
[needle]
rotation_distance: 360
microsteps: 16
[output_pin vacuum]
pin: gpio56
";
const UP: [u8; 8] = [1; 8];
const DOWN: [u8; 8] = [2; 8];
/// How high the jig is.
const TABLE: f64 = 5.0;

struct Table {
    works: Works,
    jig: Jig,
    up: Lens,
    down: Lens,
    seekers: [Seeker; 2],
    /// What is being looked for, and since when.
    looks: Option<(u32, u32)>,
    looked: u32,
    /// What it did not see although it was asked for.
    blind: u32,
}

impl Table {
    fn new(settings: &str) -> Self {
        let config = StationConfig::read(
            "Picker".into(),
            String::new(),
            String::new(),
            String::new(),
            settings.into(),
        );
        let mut works = Works::new(vec![config.unwrap()]);
        works.step();
        works.with(|shop, drives| {
            for (eye, camera) in [(0, UP), (1, DOWN)] {
                let is = w::Through {
                    camera: camera.to_vec(),
                    name: "Eye".into(),
                };
                let done = sight(shop, drives, eye, w::SightWhat::Is(is));
                assert_eq!(done, works::DONE);
            }
        });
        let mut table = Self {
            works,
            jig: Jig {
                round: [0.06, -0.04],
                lowest: TABLE,
                ..Jig::default()
            },
            up: Lens {
                up: true,
                at: [241.3, 60.8],
                sharp: 21.0,
                scale: 38.0,
                turn: 91.4,
                bent: 0.003,
                size: [800, 600],
                noise: 3.0,
            },
            down: Lens {
                up: false,
                at: [31.7, -12.4],
                sharp: 14.0,
                scale: 27.0,
                turn: -2.2,
                bent: 0.003,
                size: [800, 600],
                noise: 3.0,
            },
            seekers: Default::default(),
            looks: None,
            looked: 0,
            blind: 0,
        };
        table.shows([UP, DOWN]);
        table.press(w::CommandWhat::Home(7));
        table.rests();
        table
    }

    fn shows(&mut self, cameras: [[u8; 8]; 2]) {
        for camera in cameras {
            let sees = Sees::Well(Camera {
                width: 1920,
                height: 1080,
                is_film: true,
            });
            self.works.shop.set_sees(camera, sees);
        }
    }

    fn at(&self) -> [f64; 4] {
        self.works.rigs[0].0.position()
    }

    fn step(&mut self) {
        self.works.step();
        let at = self.at();
        let rig = &self.works.rigs[0].0;
        let vacuum = rig.outputs.slots.iter().any(|slot| slot.share > 0.5);
        let ms = rig.ms;
        let hangs = self.jig.hangs().is_some();
        self.jig.tick(at, vacuum);
        if hangs != self.jig.hangs().is_some() && std::env::var("SEES").is_ok() {
            println!(
                "{at:.3?} hangs: {} {ms} {:?} {:?}",
                !hangs,
                self.works.rigs[0].0.outputs.slots,
                self.works.rigs[0].0.controller.status().state
            );
        }
        let Some(seeks) = self.works.shop.seeks() else {
            self.looks = None;
            return;
        };
        let since = match self.looks {
            Some((number, since)) if number == seeks.number => since,
            _ => {
                self.looks = Some((seeks.number, ms));
                return;
            }
        };
        // As long as it takes a camera to take a picture and look at it.
        if ms - since < 200 {
            return;
        }
        assert!(!self.works.rigs[0].0.controller.status().moving);
        let (lens, seeker) = match seeks.by {
            By::Device(UP, _) => (self.up, &mut self.seekers[0]),
            By::Device(DOWN, _) => (self.down, &mut self.seekers[1]),
            by => panic!("{by:?}"),
        };
        let dots = self.jig.look(&lens, at);
        if let Ok(name) = std::env::var("SEES") {
            let head = format!("P5 {} {} 255\n", lens.size[0], lens.size[1]);
            let all = [head.as_bytes(), &dots].concat();
            std::fs::write(format!("{name}/{:04}.pgm", self.looked), all).unwrap();
        }
        let picture = Grey::new(lens.size[0], lens.size[1], dots).unwrap();
        let sought = seeker.look(&seeks.seek, picture);
        if std::env::var("SEES").is_ok() {
            println!(
                "{:04} {at:.3?} {:?} {:?} {sought:?}",
                self.looked, seeks.by, seeks.seek
            );
        }
        self.looked += 1;
        self.blind += u32::from(sought == Sought::NotThere);
        let size = lens.size.map(|n| n as u16);
        self.works.shop.sought(seeks.number, sought, size);
    }

    fn until(&mut self, seconds: u32, what: &str, done: impl Fn(&mut Self) -> bool) {
        for _ in 0..seconds * 100 {
            if done(self) {
                return;
            }
            self.step();
        }
        let app = self.app();
        panic!("never: {what}, at {:?}: {app}", self.at());
    }

    fn rests(&mut self) {
        // Its pins change ten times a second.
        for _ in 0..15 {
            self.step();
        }
        self.until(120, "it rests", |table| {
            let status = table.works.rigs[0].0.controller.status();
            status.state == State::Idle && !status.moving && !table.app().contains("\"learns\"")
        });
    }

    fn app(&mut self) -> String {
        self.works.with(|shop, drives| look(shop, drives))
    }

    fn press(&mut self, what: w::CommandWhat) {
        let said = self
            .works
            .with(|shop, drives| ask(shop, drives, command(0, what)));
        assert_eq!(said, works::DONE);
    }

    fn sight(&mut self, eye: u32, what: w::SightWhat) -> Said {
        self.works
            .with(|shop, drives| sight(shop, drives, eye, what))
    }

    fn vacuum(&mut self, on: bool) {
        let set = w::Set {
            which: 0,
            to: vec![f32::from(u8::from(on))],
        };
        self.press(w::CommandWhat::Set(set));
        self.rests();
    }

    fn learn(&mut self, eye: u32, what: w::SightWhat) {
        assert_eq!(self.sight(eye, what), works::DONE);
        assert!(self.app().contains("\"learns\""));
        self.rests();
        let app = self.app();
        assert!(!app.contains("\"blind\""), "{app}");
    }

    fn go(&mut self, to: [f64; 3]) {
        for only_z in [to[2] < self.at()[2], to[2] >= self.at()[2]] {
            let at = self.at();
            let by = [0, 1, 2].map(|i| {
                if (i == 2) == only_z {
                    to[i] - at[i]
                } else {
                    0.0
                }
            });
            let jog = w::Jog {
                x: by[0] as f32,
                y: by[1] as f32,
                z: by[2] as f32,
                speed: if by[2] != 0.0 { 20.0 } else { 100.0 },
            };
            if by != [0.0; 3] {
                self.press(w::CommandWhat::Jog(jog));
                self.rests();
            }
        }
    }
}

fn sight<F: hs_shop::Files>(
    shop: &mut hs_shop::Shop<F>,
    drives: &mut [&mut dyn hs_shop::Drive],
    eye: u32,
    what: w::SightWhat,
) -> Said {
    let sight = w::Sight {
        machine: 0,
        eye,
        what: Some(what),
    };
    ask(shop, drives, w::RequestWhat::Sight(sight))
}

fn paper(size: f64, mark: f64) -> Part {
    Part {
        is: Is::Gone,
        at: [0.0; 2],
        turn: 0.0,
        top: 0.0,
        size: [size; 2],
        thick: 0.0,
        mark,
        put: 0,
    }
}

/// What somebody does once: a piece of paper with a mark hangs on the needle, a mark is touched, and
/// a part is put down.
fn learn_all(table: &mut Table) {
    let [x, y] = table.up.at;
    table.go([x + 0.9, y - 0.7, table.up.sharp]);
    table.vacuum(true);
    table.jig.parts.push(Part {
        is: Is::Hanging,
        at: [0.8, 0.9],
        turn: 13.0,
        ..paper(12.0, 3.0)
    });
    table.learn(0, w::SightWhat::Learn(3.0));
    table.vacuum(false);
    table.jig.parts.clear();

    let mark = [150.0, 100.0];
    table.jig.flats.push(Flat {
        at: mark,
        size: [2.0, 0.0],
        turn: 0.0,
        bright: 200.0,
    });
    // As well as somebody sees it.
    table.go([mark[0] + 0.15, mark[1] - 0.12, TABLE]);
    assert_eq!(table.sight(1, w::SightWhat::Touches), works::DONE);
    let [x, y] = table.down.at;
    table.go([
        mark[0] - x + 1.2,
        mark[1] - y - 0.8,
        TABLE + table.down.sharp,
    ]);
    table.learn(1, w::SightWhat::Learn(2.0));

    table.jig.parts.push(Part {
        is: Is::Lying,
        at: [170.0, 90.0],
        turn: 4.0,
        top: TABLE + 1.0,
        size: [5.0, 4.0],
        thick: 1.0,
        ..paper(0.0, 0.0)
    });
    table.go([170.2, 89.9, TABLE + 1.0]);
    table.learn(1, w::SightWhat::Exact(1.0));
    table.jig.parts.clear();
}

#[test]
fn cameras_learn_how_they_see_a_machine() {
    let mut table = Table::new(&format!("{SETTINGS}{NEEDLE}"));
    let before = table.at();
    assert_eq!(
        table.sight(1, w::SightWhat::Learn(2.0)),
        works::refused("not touched")
    );
    learn_all(&mut table);
    assert_ne!(before, table.at());
    let [up, down] = table.works.shop.sights(0).unwrap();
    let learned = |sight: &Option<hs_shop::Sight>| sight.as_ref().unwrap().learned.unwrap();
    let (up, down) = (learned(up), learned(down));
    assert!((up.map.dot() - 1.0 / 38.0).abs() < 1e-4, "{up:?}");
    assert!((up.at[2] - 21.0).abs() < 0.02 && up.off < 0.05, "{up:?}");
    let [x, y] = table.down.at;
    assert!((f64::from(down.at[0]) - x).hypot(f64::from(down.at[1]) - y) < 0.03);
    assert!(
        (down.at[2] - 14.0).abs() < 0.02 && down.off < 0.05,
        "{down:?}"
    );
    // It is kept.
    let kept = table.works.shop.to_bytes();
    let mut again = Works::new(Vec::new());
    again.rigs = table.works.rigs;
    again.shop = hs_shop::Shop::new(
        Vec::new(),
        hs_shop::Store::Memory(hs_shop::Memory::new(1000)),
    );
    again.shop.set_most_machines(1);
    again.shop.restore_bytes(&kept);
    let [again_up, again_down] = again.shop.sights(0).unwrap();
    assert_eq!((learned(again_up), learned(again_down)), (up, down));
    assert_eq!(again.shop.stations[0].config.can.eyes, 3);
}

// ---- Boards ----

const ZERO: [f64; 3] = [20.0, 15.0, TABLE];

fn turned([x, y]: [f64; 2], angle: f64) -> [f64; 2] {
    let (sin, cos) = angle.to_radians().sin_cos();
    [x * cos - y * sin, x * sin + y * cos]
}

/// Where something of something really is, that lies there and is turned so.
fn of(at: [f64; 2], turn: f64, there: [f64; 2]) -> [f64; 2] {
    let [x, y] = turned(there, turn);
    [at[0] + x, at[1] + y]
}

struct Dice(u64);

impl Dice {
    fn of(&mut self, from: f64, to: f64) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        from + (to - from) * ((self.0 >> 40) as f64 / f64::from(1 << 24))
    }
}

/// How large the parts of each kind are.
const KINDS: [([f64; 2], f64, bool); 3] = [
    ([1.6, 0.8], 0.45, true),
    ([1.0, 0.5], 0.35, true),
    ([5.0, 4.0], 1.0, false),
];

/// A job for two boards and three tapes, none of which are quite where it has them. Comes back
/// with where each part should be in the end.
fn lay_out(
    table: &mut Table,
    dice: &mut Dice,
    eyes: [bool; 2],
) -> (String, Vec<(usize, [f64; 2], f64)>) {
    let marks = [[3.0, 3.0, 1.0], [37.0, 27.0, 1.0]];
    let base = |x: f64, turn: f64| hs_board::Base {
        at: [x, 10.0, 1.6],
        turn,
        marks: [Some(marks[0]), Some(marks[1]), None, None],
    };
    let bases = [base(10.0, 0.0), base(100.0, 90.0)];
    let tape = |sort: usize, apart: f64, lies: f64| hs_board::Tape {
        sort,
        at: [140.0, 15.0 + 25.0 * sort as f64, 2.0],
        way: 0.0,
        apart,
        lies,
        count: 14,
        hole: Some([2.0, if sort == 2 { 5.5 } else { 3.5 }, 1.5]),
    };
    let tapes = [tape(0, 4.0, 90.0), tape(1, 2.0, 90.0), tape(2, 8.0, 0.0)];
    let part = |sort, x, y, turn| hs_board::Part {
        sort,
        at: [x, y],
        turn,
    };
    let parts = [
        part(0, 10.0, 8.0, 0.0),
        part(0, 14.0, 8.0, 90.0),
        part(0, 20.0, 21.0, 45.0),
        part(1, 30.0, 8.0, 180.0),
        part(1, 30.0, 11.0, 270.0),
        part(2, 12.0, 20.0, 270.0),
    ];
    let jig = hs_board::Jig {
        turns: true,
        switched: true,
        safe: 25.0,
        speed: [9000.0, 900.0],
        accel: 1500.0,
        waits: [250.0, 250.0],
        press: 0.1,
        shows: false,
        up: eyes[0],
        down: eyes[1],
        waste: Some([120.0, 80.0, 12.0]),
    };
    let sorts = KINDS.map(|(_, thick, even)| hs_board::Sort { thick, even });
    let names = ["10k 0603", "100n 0402", "SOIC"].map(String::from);
    let done = hs_board::put("Blinky", &names, &sorts, &tapes, &bases, &parts, &jig).unwrap();
    assert_eq!((done.count, done.left.len()), (12, 0));

    let world = &mut table.jig;
    world.flats.clear();
    world.parts.clear();
    let mut wants = Vec::new();
    let flat = |at, size, turn, bright| Flat {
        at,
        size,
        turn,
        bright,
    };
    // A camera has to make up for more than a hand gets wrong. Without one it is only a little.
    let far = if eyes[1] { 1.0 } else { 0.02 };
    for base in &bases {
        let by = [dice.of(-1.5, 1.5) * far, dice.of(-1.5, 1.5) * far];
        let turn = base.turn + dice.of(-1.5, 1.5) * far;
        let at = [ZERO[0] + base.at[0] + by[0], ZERO[1] + base.at[1] + by[1]];
        for [x, y, wide] in marks {
            world
                .flats
                .push(flat(of(at, turn, [x, y]), [wide, 0.0], 0.0, 215.0));
        }
        for part in &parts {
            let there = of(at, turn, part.at);
            wants.push((part.sort, there, turn + part.turn));
            // Its pads.
            let [size, ..] = [KINDS[part.sort].0];
            for side in [-0.5, 0.5] {
                let pad = of(there, turn + part.turn, [side * size[0], 0.0]);
                world
                    .flats
                    .push(flat(pad, [0.7, size[1]], turn + part.turn, 200.0));
            }
        }
        let middle = of(at, turn, [20.0, 15.0]);
        world.flats.push(flat(middle, [40.0, 30.0], turn, 85.0));
    }
    for tape in &tapes {
        let by = [dice.of(-0.8, 0.8) * far, dice.of(-0.8, 0.8) * far];
        let turn = dice.of(-1.0, 1.0) * far;
        let at = [ZERO[0] + tape.at[0] + by[0], ZERO[1] + tape.at[1] + by[1]];
        let (size, thick, _) = KINDS[tape.sort];
        let long = tape.count as f64 * tape.apart;
        for n in 0..=(long / 4.0) as usize {
            let hole = [2.0 + 4.0 * n as f64, tape.hole.unwrap()[1]];
            world
                .flats
                .push(flat(of(at, turn, hole), [1.5, 0.0], 0.0, 40.0));
        }
        for n in 0..tape.count {
            let there = of(at, turn, [n as f64 * tape.apart, 0.0]);
            let lies = turn + tape.lies;
            world
                .flats
                .push(flat(there, size.map(|v| v + 0.3), lies, 120.0));
            let mut part = Part {
                is: Is::Lying,
                at: [there[0] + dice.of(-0.1, 0.1), there[1] + dice.of(-0.1, 0.1)],
                turn: lies + dice.of(-6.0, 6.0),
                top: ZERO[2] + tape.at[2],
                size,
                thick,
                mark: 0.0,
                put: 0,
            };
            if tape.sort == 0 && eyes[0] {
                match n {
                    // Nothing is in there.
                    1 => continue,
                    // Something else is, or it stands on its end.
                    4 => part.size = [0.8, 0.5],
                    _ => {}
                }
            }
            world.parts.push(part);
        }
        let middle = of(at, turn, [long / 2.0, 1.0]);
        let wide = tape.hole.unwrap()[1] * 2.0 + 3.0;
        world
            .flats
            .push(flat(middle, [long + 20.0, wide], turn, 190.0));
    }
    (done.text, wants)
}

fn is_done(table: &mut Table) -> bool {
    matches!(
        table.works.shop.stations[0].work,
        Work::Done(_, Ended::Done)
    )
}

fn starts(table: &mut Table, text: &str) {
    let file = table.works.file("Blinky", text);
    let part = works::part("Blinky", 1, &[file]);
    let package = works::package("Blinky", 1, vec![part]);
    table.works.shop.add(package).unwrap();
    table.works.shop.clear(0, true);
    for _ in 0..200 {
        table.step();
    }
    assert!(
        matches!(table.works.shop.stations[0].work, Work::SetUp(_)),
        "{}",
        table.app()
    );
    table.go(ZERO);
    table.press(w::CommandWhat::Zero(7));
    table.press(w::CommandWhat::IsSetUp);
}

/// How far each part is from where it should be, in millimetres and in degrees.
fn misses(table: &Table, wants: &[(usize, [f64; 2], f64)]) -> Vec<[f64; 2]> {
    let put: Vec<&Part> = table
        .jig
        .parts
        .iter()
        .filter(|p| p.put > 0 && p.is == Is::Lying)
        .collect();
    let near = |(sort, at, turn): &(usize, [f64; 2], f64)| {
        let far = |part: &Part| (part.at[0] - at[0]).hypot(part.at[1] - at[1]);
        let part = put.iter().min_by(|a, b| far(a).total_cmp(&far(b))).unwrap();
        assert_eq!(part.size, KINDS[*sort].0);
        let whole = if KINDS[*sort].2 { 180.0 } else { 360.0 };
        let lean = (part.turn - turn).rem_euclid(whole);
        [far(part), lean.min(whole - lean)]
    };
    wants.iter().map(near).collect()
}

#[test]
fn boards_and_tapes_are_found_and_parts_put_straight() {
    let mut table = Table::new(&format!("{SETTINGS}{NEEDLE}"));
    learn_all(&mut table);
    let mut worst = [0.0f64; 2];
    for run in std::env::var("FROM").map_or(0, |from| from.parse().unwrap())..runs() {
        let (text, wants) = lay_out(&mut table, &mut Dice(run + 1), [true; 2]);
        starts(&mut table, &text);
        if run == 0 {
            println!("{text}");
        }
        table.until(600, "all are put on", is_done);
        let misses = misses(&table, &wants);
        println!("{misses:.3?}");
        for [far, lean] in misses {
            worst = [worst[0].max(far), worst[1].max(lean)];
        }
        let wasted = table
            .jig
            .parts
            .iter()
            .filter(|part| part.is == Is::Gone)
            .count();
        assert_eq!(wasted, 1);
    }
    println!("{worst:.3?}");
    assert!(worst[0] < 0.1 && worst[1] < 1.5, "{worst:?}");
}

/// How often what has chance in it is done.
fn runs() -> u64 {
    std::env::var("RUNS").map_or(1, |runs| runs.parse().unwrap())
}

/// Has a job go wrong, and says what the machine asks for then.
fn asks(table: &mut Table) -> String {
    table.until(600, "it asks", |table| {
        matches!(
            table.works.rigs[0].0.controller.status().state,
            State::Waiting(_)
        )
    });
    // Whatever it says is there with it.
    table.step();
    let app = table.app();
    let (_, says) = app.split_once("\"blind\":\"").expect("a reason");
    says.split('"').next().unwrap().into()
}

#[test]
fn what_is_not_to_be_seen_is_asked_for() {
    let mut table = Table::new(&format!("{SETTINGS}{NEEDLE}"));
    // Nobody makes what takes cameras on a machine that has not learned.
    let (text, _) = lay_out(&mut table, &mut Dice(1), [true; 2]);
    let file = table.works.file("Blinky", &text);
    let part = works::part("Blinky", 1, &[file]);
    assert_eq!(table.works.shop.best_fit(&part), Fit::Never(Never::Eyes));
    learn_all(&mut table);
    assert_eq!(table.works.shop.best_fit(&part), Fit::Ready);

    // A mark is covered.
    let (text, wants) = lay_out(&mut table, &mut Dice(1), [true; 2]);
    let mark = table.jig.flats.remove(1);
    starts(&mut table, &text);
    let says = asks(&mut table);
    assert!(says.contains("mark 2 of board 1"), "{says}");
    // Then it is not, but the camera is off.
    table.jig.flats.insert(1, mark);
    table.works.shop.set_sees(DOWN, Sees::Away);
    table.press(w::CommandWhat::Resume);
    let says = asks(&mut table);
    assert!(says.contains("does not answer"), "{says}");
    table.shows([UP, DOWN]);
    table.press(w::CommandWhat::Resume);
    // The vacuum's hose is off: nothing hangs on the needle, three times.
    let parts = std::mem::take(&mut table.jig.parts);
    let says = asks(&mut table);
    assert!(says.contains("3 parts from tape 2"), "{says}");
    table.jig.parts = parts;
    table.press(w::CommandWhat::Resume);
    table.until(600, "all are put on", is_done);
    assert!(!table.app().contains("\"blind\""));
    let misses = misses(&table, &wants);
    assert!(misses.iter().all(|[far, _]| *far < 0.1), "{misses:?}");

    // Another board than the one that the file is about.
    let (text, _) = lay_out(&mut table, &mut Dice(2), [true; 2]);
    table.jig.flats[1].at[0] += 1.0;
    starts(&mut table, &text);
    let says = asks(&mut table);
    assert!(says.contains("not as far apart"), "{says}");
    table.press(w::CommandWhat::Cancel);
    table.until(60, "it has given up", |table| {
        matches!(
            table.works.shop.stations[0].work,
            Work::Done(_, Ended::Cancelled)
        )
    });
}

#[test]
fn one_camera_is_of_use_without_the_other() {
    let mut table = Table::new(&format!("{SETTINGS}{NEEDLE}"));
    learn_all(&mut table);
    for eyes in [[true, false], [false, true]] {
        let (text, wants) = lay_out(&mut table, &mut Dice(5), eyes);
        assert_eq!(text.contains("MARK1"), eyes[1]);
        starts(&mut table, &text);
        table.until(600, "all are put on", is_done);
        let misses = misses(&table, &wants);
        println!("{eyes:?} {misses:.3?}");
        // Without the one that looks up they stay as they lay in the tape.
        let most = if eyes[0] { [0.1, 1.5] } else { [0.25, 7.5] };
        assert!(
            misses.iter().all(|m| m[0] < most[0] && m[1] < most[1]),
            "{misses:?}"
        );
    }
}

/// Where the extruder's motor is a printer's, nothing turns the needle.
#[test]
fn a_needle_that_does_not_turn_puts_parts_where_they_belong() {
    let needle = NEEDLE.replace("rotation_distance: 360\nmicrosteps: 16\n", "");
    let mut table = Table::new(&format!("{SETTINGS}{needle}"));
    assert!(!table.works.shop.stations[0].config.turns);
    learn_all(&mut table);
    let up = table.works.shop.sights(0).unwrap()[0].as_ref().unwrap();
    assert!(!up.learned.unwrap().rough && !up.learned.unwrap().turns);
    let (text, wants) = lay_out(&mut table, &mut Dice(3), [true; 2]);
    // As the app writes it for such a machine: everything lies as it is to be.
    let text = text.replace("TURNS=1", "TURNS=0").replace(" E0", "");
    let text: String = text
        .lines()
        .filter(|line| {
            !line.contains("SEE_PART") || line.contains("TURN=90") || line.contains("TURN=270")
        })
        .filter(|line| {
            !line.contains("TAPE=3") && !(line.contains("SEE_PART") && line.contains("BOARD=2"))
        })
        .map(|line| format!("{line}\n"))
        .collect();
    starts(&mut table, &text);
    table.until(600, "all are put on", is_done);
    let put = table
        .jig
        .parts
        .iter()
        .filter(|p| p.put > 0 && p.is == Is::Lying);
    let mut count = 0;
    for part in put {
        let far = |want: &&(usize, [f64; 2], f64)| {
            ((part.at[0] - want.1[0]).hypot(part.at[1] - want.1[1]) * 1e6) as u64
        };
        let far = wants.iter().map(|want| far(&want)).min().unwrap();
        assert!(far < 100_000, "{far} nm off");
        count += 1;
    }
    assert_eq!(count, 2);
}

/// Stock that was turned over is cut where it lies, not where it should.
#[test]
fn the_second_side_of_a_board_is_cut_where_that_lies() {
    let mut table = Table::new(&format!("{SETTINGS}[spindle]\nmax_speed: 20000\n"));
    let mark = [150.0, 100.0];
    let round = |at, wide, bright| Flat {
        at,
        size: [wide, 0.0],
        turn: 0.0,
        bright,
    };
    table.jig.flats.push(round(mark, 2.0, 200.0));
    // Nobody lays a mark under a tool to within a hundredth.
    table.go([mark[0], mark[1], TABLE]);
    assert_eq!(table.sight(1, w::SightWhat::Touches), works::DONE);
    let [x, y] = table.down.at;
    table.go([mark[0] - x, mark[1] - y, TABLE + table.down.sharp]);
    table.learn(1, w::SightWhat::Learn(2.0));
    assert_eq!(table.works.shop.stations[0].config.can.eyes, 2);

    let zero = [60.0, 40.0, TABLE + 1.6];
    // A board of 80 by 50 mm, two holes in it, and where it really is.
    let holes = [[40.0, 3.5], [40.0, 46.5]];
    let (by, turn) = ([1.3, -1.9], 1.7);
    let lies = |at: [f64; 2]| of([zero[0] + by[0], zero[1] + by[1]], turn, at);
    table.jig.flats = holes.map(|hole| round(lies(hole), 1.0, 20.0)).to_vec();
    table.jig.flats.push(Flat {
        at: lies([40.0, 25.0]),
        size: [80.0, 50.0],
        turn,
        bright: 180.0,
    });
    let text = "; for a mill\nG21\nG90\nG0 Z6\nSEE_STOCK MARK1=40,3.5,1 MARK2=40,46.5,1 SAFE=6 FAST=2400\n\
        M3 S9000\nG0 X10 Y5\nG1 Z-0.1 F300\nG4 P0.3\nG1 X70 F900\nG4 P0.3\nG3 X70 Y25 I0 J10\nG4 P0.3\n\
        G1 X10 Y45\nG4 P0.3\nG0 Z6\nM5\nM2\n";
    let file = table.works.file("back", text);
    let part = works::part("back", 1, &[file]);
    table
        .works
        .shop
        .add(works::package("back", 1, vec![part]))
        .unwrap();
    table.works.shop.clear(0, true);
    for _ in 0..200 {
        table.step();
    }
    table.go(zero);
    table.press(w::CommandWhat::Zero(7));
    table.press(w::CommandWhat::IsSetUp);
    let wants = [
        [10.0, 5.0],
        [70.0, 5.0],
        [80.0, 15.0],
        [70.0, 25.0],
        [10.0, 45.0],
    ];
    let mut near = [f64::MAX; 5];
    let mut off_line = 0.0f64;
    let mut most = 0;
    while !is_done(&mut table) {
        table.step();
        most += 1;
        assert!(most < 60_000, "{}", table.app());
        let [x, y, z, _] = table.at();
        if z > zero[2] {
            continue;
        }
        for (near, want) in near.iter_mut().zip(wants) {
            let [u, v] = lies(want);
            *near = near.min((x - u).hypot(y - v));
        }
        // On its way back it is on the straight line between two of them.
        let [u, v] = turned(
            [x - lies([70.0, 25.0])[0], y - lies([70.0, 25.0])[1]],
            -turn,
        );
        if u < -1.0 && v > 1.0 {
            off_line = off_line.max((20.0 * u + 60.0 * v).abs() / 20f64.hypot(60.0));
        }
    }
    println!("{near:.3?} {off_line:.3}");
    // Where it does not stop it goes on by 0.15 mm from one look to the next.
    assert!(near.iter().all(|near| *near < 0.09), "{near:?}");
    assert!(off_line < 0.05, "{off_line}");
}
