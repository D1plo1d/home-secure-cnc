// SPDX-License-Identifier: GPL-3.0-or-later

//! A shop full of machines that are not there.

use hs_cnc::{Command, Kind, Reason, Refusal, State, Status};
use hs_shop::{
    Can, Drive, Fit, Material, Memory, Never, Package, Part, Shop, StationConfig, Step, Wish, Work,
};
use motion_sim::machine::{Machine, mill_profile, printer_profile};

/// A machine as the shop sees it, but quick to heat.
struct Rig(Machine);

impl Drive for Rig {
    fn status(&self) -> Status {
        self.0.controller.status()
    }
    fn command(&mut self, command: Command) -> Result<(), Refusal> {
        self.0.controller.command(command)
    }
    fn wants(&self) -> Option<(u32, usize)> {
        self.0.controller.wants()
    }
    fn feed(&mut self, at: u32, bytes: &[u8]) -> usize {
        self.0.controller.feed(at, bytes)
    }
}

struct Works {
    shop: Shop<Memory>,
    rigs: Vec<Rig>,
}

fn printer(name: &str, max: f32, finest: u16) -> StationConfig {
    StationConfig {
        name: name.into(),
        can: Can {
            kind: Kind::Printer,
            model: String::new(),
            min: [0.0; 3],
            max: [max; 3],
            finest,
            nozzle: 400,
            heat: [290.0, 110.0],
            spindle: 0.0,
        },
        way: 80.0,
    }
}

fn mill() -> StationConfig {
    let mut mill = printer("Router", 200.0, 0);
    mill.can.kind = Kind::Mill;
    mill.can.spindle = 24_000.0;
    mill
}

impl Works {
    fn new(stations: Vec<StationConfig>) -> Self {
        let rigs = stations
            .iter()
            .map(|s| {
                let profile = match s.can.kind {
                    Kind::Printer => printer_profile(),
                    Kind::Mill => mill_profile(),
                };
                let mut machine = Machine::new(
                    profile,
                    [
                        30.0,
                        20.0,
                        if s.can.kind == Kind::Mill { -5.0 } else { 5.0 },
                    ],
                );
                machine.fed = true;
                machine.blocks[0].gain = 60.0;
                machine.blocks[0].loss = 0.15;
                machine.blocks[1].gain = 10.0;
                Rig(machine)
            })
            .collect();
        Self {
            shop: Shop::new(stations, Memory::new(1 << 20)),
            rigs,
        }
    }

    fn with<R>(&mut self, f: impl FnOnce(&mut Shop<Memory>, &mut [&mut dyn Drive]) -> R) -> R {
        let mut drives: Vec<&mut dyn Drive> =
            self.rigs.iter_mut().map(|r| r as &mut dyn Drive).collect();
        f(&mut self.shop, &mut drives)
    }

    fn step(&mut self) {
        for _ in 0..10 {
            self.rigs.iter_mut().for_each(|r| r.0.step());
        }
        let now = self.rigs[0].0.ms;
        self.with(|shop, drives| shop.tick(now, drives));
    }

    fn until(&mut self, seconds: u32, what: &str, done: impl Fn(&Self) -> bool) {
        for _ in 0..seconds * 100 {
            if done(self) {
                return;
            }
            self.step();
        }
        let works: Vec<_> = self.shop.stations.iter().map(|s| s.work).collect();
        panic!("never: {what}; {works:?}");
    }

    fn file(&mut self, name: &str, text: &str) -> u32 {
        let id = self.shop.begin_file(name, text.len() as u32).unwrap();
        for (i, piece) in text.as_bytes().chunks(100).enumerate() {
            assert!(self.shop.piece(id, i as u32 * 100, piece));
        }
        self.shop.end_file(id).unwrap();
        id
    }

    fn load(&mut self, i: usize, kind: &str, colour: &str) {
        self.shop.stations[i].loaded = Some(Material {
            kind: kind.into(),
            colour: colour.into(),
        });
    }
}

/// A small thing to print, `size` mm wide.
fn gcode(material: &str, layer: f32, size: u32) -> String {
    format!(
        "; filament_type = {material}\n; layer_height = {layer}\n; nozzle_diameter = 0.4\n\
         G28\nM83\nM109 S200\nG1 Z0.2 F600\nG1 X10 Y10 F9000\nG1 X{size} E1 F6000\n\
         G1 Y{size} E1\nG1 X10 E1\nG1 Y10 E1\nG1 Z10\n"
    )
}

fn part(name: &str, copies: u16, files: &[u32]) -> Part {
    Part {
        id: 0,
        name: name.into(),
        copies,
        files: files.to_vec(),
        wish: Wish::default(),
        made: 0,
        making: 0,
        held: false,
    }
}

fn package(name: &str, copies: u16, parts: Vec<Part>) -> Package {
    Package {
        id: 0,
        name: name.into(),
        copies,
        parts,
        held: false,
    }
}

#[test]
fn whole_lamps_come_off_two_printers_one_after_the_other() {
    let mut works = Works::new(vec![printer("Ada", 250.0, 100), printer("Bo", 250.0, 100)]);
    works.load(0, "PLA", "#ffffff");
    works.load(1, "PLA", "#ffffff");
    let base = works.file("base.gcode", &gcode("PLA", 0.2, 40));
    let arm = works.file("arm.gcode", &gcode("PLA", 0.2, 30));
    let id = works
        .shop
        .add(package(
            "Lamp",
            2,
            vec![part("Base", 1, &[base]), part("Arm", 2, &[arm])],
        ))
        .unwrap();
    // Nobody has said that the beds are clear.
    for _ in 0..50 {
        works.step();
    }
    assert!(works.shop.stations.iter().all(|s| s.work == Work::Unknown));
    works.shop.clear(0, true);
    works.shop.clear(1, true);

    // Six parts in all. Each time one is done, it is taken off.
    let mut order = Vec::new();
    while !works.shop.queue.packages[0].is_made() {
        works.until(300, "one is done", |w| {
            w.shop
                .stations
                .iter()
                .any(|s| matches!(s.work, Work::Done(..)))
        });
        for i in 0..2 {
            if let Work::Done(job, _) = works.shop.stations[i].work {
                order.push(works.shop.queue.part(&job).unwrap().name.clone());
                assert!(works.shop.clear(i, true));
            }
        }
        let whole = works.shop.queue.packages[0].whole();
        assert!(
            whole as usize >= order.len().saturating_sub(1) / 3,
            "{order:?}"
        );
    }
    assert_eq!(order.len(), 6);
    let mut first = order[..3].to_vec();
    first.sort();
    assert_eq!(first, ["Arm", "Arm", "Base"]);
    assert!(works.shop.remove(id) && works.shop.queue.packages.is_empty());
    assert_eq!(
        works.shop.queue.files.len(),
        2,
        "kept while it can be had back"
    );
}

#[test]
fn jobs_go_to_the_first_machine_that_can() {
    let mut works = Works::new(vec![
        printer("Mini", 100.0, 200),
        printer("Maxi", 250.0, 80),
        mill(),
    ]);
    works.load(0, "PLA", "#ffffff");
    works.load(1, "PLA", "#000000");
    let coarse = works.file("coarse", &gcode("PLA", 0.2, 50));
    let fine = works.file("fine", &gcode("PLA", 0.1, 50));
    let big = works.file("big", &gcode("PLA", 0.2, 150));
    let huge = works.file("huge", &gcode("PLA", 0.2, 400));
    let hot = works.file("hot", "; filament_type = PEEK\nM104 S400\nG1 X1 E1\n");
    let cut = works.file(
        "cut",
        "G21 G90\nM3 S9000\nG1 X30 Y30 Z-2 F600\nG0 Z5\nM30\n",
    );
    let mut black = part("black", 1, &[coarse]);
    black.wish.colour = "#000000".into();
    let fits: Vec<Fit> = [
        part("coarse", 1, &[coarse]),
        part("huge", 1, &[huge]),
        part("hot", 1, &[hot]),
        // Any of its files will do.
        part("either", 1, &[huge, big]),
    ]
    .iter()
    .map(|p| works.shop.best_fit(p))
    .collect();
    assert_eq!(
        fits,
        [
            Fit::Ready,
            Fit::Never(Never::Size),
            Fit::Never(Never::Heat),
            Fit::Ready
        ]
    );
    works
        .shop
        .add(package("Fine", 1, vec![part("fine", 1, &[fine])]));
    works.shop.add(package("Black", 1, vec![black]));
    works
        .shop
        .add(package("Coarse", 1, vec![part("coarse", 1, &[coarse])]));
    works
        .shop
        .add(package("Plate", 1, vec![part("plate", 1, &[cut])]));
    for i in 0..3 {
        works.shop.clear(i, true);
    }
    works.step();
    let names: Vec<_> = (0..3)
        .map(|i| match works.shop.stations[i].work {
            Work::Making(job) | Work::SetUp(job) => {
                works.shop.queue.part(&job).unwrap().name.clone()
            }
            _ => "nothing".into(),
        })
        .collect();
    // Only Maxi does thin layers, and only it has black; Mini goes on with what
    // it can do. The mill waits for a person to clamp the stock.
    assert_eq!(names, ["coarse", "fine", "plate"]);
    assert!(matches!(works.shop.stations[2].work, Work::SetUp(_)));
    let too_soon = works.with(|shop, drives| shop.set_up(2, drives[2]));
    assert_eq!(too_soon, Err(Refusal::NotHomed));
    works
        .with(|_, drives| drives[2].command(Command::Home([true; 3])))
        .unwrap();
    works.until(120, "the mill is home", |w| {
        w.rigs[2].status().homed == [true; 3]
            && w.rigs[2].status().state == State::Idle
            && !w.rigs[2].status().moving
    });
    works
        .with(|_, d| d[2].command(Command::Jog([50.0, 50.0, -20.0], 50.0)))
        .unwrap();
    works.until(30, "it is over the stock", |w| !w.rigs[2].status().moving);
    works
        .with(|_, d| d[2].command(Command::Zero([true; 3])))
        .unwrap();
    works
        .with(|shop, drives| shop.set_up(2, drives[2]))
        .unwrap();
    works.until(120, "everything is done", |w| {
        w.shop
            .stations
            .iter()
            .all(|s| matches!(s.work, Work::Done(..)))
    });
}

#[test]
fn walks_a_person_through_changing_the_material() {
    let mut works = Works::new(vec![printer("Ada", 250.0, 100)]);
    works.load(0, "PLA", "#ffffff");
    let clip = works.file("clip", &gcode("PETG", 0.2, 40));
    works
        .shop
        .add(package("Clip", 1, vec![part("clip", 1, &[clip])]));
    works.shop.clear(0, true);
    works.step();
    let (_, wanted) = works.shop.stations[0]
        .wants
        .clone()
        .expect("it asks for PETG");
    assert_eq!(wanted.kind, "PETG");

    assert!(works.with(|shop, d| shop.change_material(0, Some(wanted.clone()), d[0])));
    let step = |w: &Works| w.shop.stations[0].guide.as_ref().map(|g| g.step);
    assert_eq!(step(&works), Some(Step::HeatOld));
    works.until(60, "the old is out", |w| step(w) == Some(Step::TakeAway));
    assert!(works.shop.stations[0].loaded.is_none());
    let out = works.rigs[0].0.position()[3];
    assert!((out + 92.0).abs() < 0.5, "pulled back {out}");
    assert!(works.with(|shop, d| shop.guide_done(0, d[0])));
    works.until(60, "hot enough for the new", |w| {
        step(w) == Some(Step::PushIn)
    });
    assert!(works.rigs[0].0.blocks[0].now > 230.0);
    assert!(works.with(|shop, d| shop.guide_done(0, d[0])));
    works.until(120, "it comes out", |w| step(w) == Some(Step::Look));
    assert!(works.shop.guide_more(0));
    works.until(60, "some more", |w| step(w) == Some(Step::Look));
    assert!(works.with(|shop, d| shop.guide_done(0, d[0])));
    assert_eq!(works.shop.stations[0].loaded, Some(wanted));
    // And off it goes by itself.
    works.until(300, "the clip is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(..))
    });
    assert_eq!(works.rigs[0].0.motors.bad_pulses, 0);
}

#[test]
fn filament_that_runs_out_is_replaced_in_the_middle_of_a_print() {
    let mut works = Works::new(vec![printer("Ada", 250.0, 100)]);
    works.load(0, "PLA", "#ffffff");
    let ring = works.file("ring", &gcode("PLA", 0.2, 200));
    works
        .shop
        .add(package("Ring", 1, vec![part("ring", 1, &[ring])]));
    works.shop.clear(0, true);
    works.until(120, "it prints", |w| w.rigs[0].status().used > 1.0);
    works.rigs[0].0.no_filament = true;
    works.until(10, "it stops", |w| {
        w.rigs[0].status().state == State::Waiting(Reason::RanOut)
    });
    let white = works.shop.stations[0].loaded.clone();
    assert!(works.with(|shop, d| shop.change_material(0, white, d[0])));
    let step = |w: &Works| w.shop.stations[0].guide.as_ref().map(|g| g.step);
    works.until(60, "ready for the new spool", |w| {
        step(w) == Some(Step::PushIn)
    });
    works.rigs[0].0.no_filament = false;
    assert!(works.with(|shop, d| shop.guide_done(0, d[0])));
    works.until(120, "it comes out", |w| step(w) == Some(Step::Look));
    assert!(works.with(|shop, d| shop.guide_done(0, d[0])));
    works.until(120, "the ring is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(_, hs_cnc::Ended::Done))
    });
    let at = works.rigs[0].0.position();
    assert!(
        (at[0] - 10.0).abs() < 0.05 && (at[2] - 10.0).abs() < 0.05,
        "{at:?}"
    );
}

#[test]
fn what_goes_wrong_waits_for_a_person() {
    let mut works = Works::new(vec![printer("Ada", 250.0, 100)]);
    works.load(0, "PLA", "#ffffff");
    let bad = works.file("bad", &(gcode("PLA", 0.2, 40) + "G1 X1.2.3\n"));
    works
        .shop
        .add(package("Bad", 2, vec![part("bad", 1, &[bad])]));
    works.shop.clear(0, true);
    works.until(200, "it fails", |w| {
        matches!(w.shop.stations[0].work, Work::Done(..))
    });
    works.shop.clear(0, true);
    for _ in 0..100 {
        works.step();
    }
    assert_eq!(
        works.shop.stations[0].work,
        Work::Clear,
        "not tried again by itself"
    );
    assert_eq!(works.shop.queue.packages[0].parts[0].made, 0);

    // It is all still so after a restart, with something on the bed.
    works.shop.queue.packages[0].parts[0].held = false;
    works.until(200, "it tries again", |w| {
        matches!(w.shop.stations[0].work, Work::Making(_))
    });
    let bytes = works.shop.to_bytes();
    let mut again = Shop::new(vec![printer("Ada", 250.0, 100)], Memory::new(0));
    assert!(again.restore_bytes(&bytes, |_| true));
    assert_eq!(again.queue, works.shop.queue);
    assert_eq!(again.stations[0].loaded, works.shop.stations[0].loaded);
    assert!(matches!(
        again.stations[0].work,
        Work::Done(_, hs_cnc::Ended::Cancelled)
    ));
    for cut in 0..bytes.len() {
        let mut broken = Shop::new(vec![printer("Ada", 250.0, 100)], Memory::new(0));
        assert!(!broken.restore_bytes(&bytes[..cut], |_| true));
    }
    let mut lost = Shop::new(vec![printer("Ada", 250.0, 100)], Memory::new(0));
    assert!(lost.restore_bytes(&bytes, |_| false) && lost.queue.packages.is_empty());
    // Without the files, what is loaded is kept, and the bed is asked about.
    let few = works.shop.to_bytes_without_files();
    assert!(few.len() < 100);
    let mut empty = Shop::new(vec![printer("Ada", 250.0, 100)], Memory::new(0));
    assert!(empty.restore_bytes(&few, |_| true) && empty.queue.files.is_empty());
    assert_eq!(empty.stations[0].loaded, works.shop.stations[0].loaded);
    assert_eq!(empty.stations[0].work, Work::Unknown);
}

#[test]
fn requests_cannot_break_it() {
    let mut works = Works::new(vec![printer("Ada", 250.0, 100)]);
    let mut seed = 1u32;
    for _ in 0..200_000 {
        let mut roll = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let len = roll() as usize % 24;
        let mut request: Vec<u8> = (0..len).map(|_| (roll() % 6) as u8).collect();
        if let Some(op) = request.first_mut() {
            *op = (roll() % 12) as u8;
        }
        let answer = works.with(|shop, drives| shop.request(&request, drives));
        assert!(!answer.is_empty());
    }
    let answer = works.with(|shop, drives| shop.request(&[0], drives));
    assert!(answer[0] == 0 && std::str::from_utf8(&answer[1..]).is_ok());
}
