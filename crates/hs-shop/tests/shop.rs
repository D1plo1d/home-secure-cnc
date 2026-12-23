// SPDX-License-Identifier: AGPL-3.0-or-later

//! A shop full of machines that are not there.

use hs_cnc::{Command, Kind, Reason, Refusal, Settings, State, Status};
use hs_shop::{
    Can, Drive, Files, Fit, Keeps, Material, Memory, Never, NotSetUp, NotTaken, Package, Part,
    Shop, StationConfig, Stations, Step, Store, Wish, Work,
};
use motion_sim::machine::{Machine, mill_profile, printer_profile};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// A machine as the shop sees it.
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
    fn set_up(&mut self, settings: &Settings) -> bool {
        let ms = self.0.ms;
        self.0 = Machine::new(settings.profile, [30.0, 20.0, 5.0]);
        (self.0.fed, self.0.ms) = (true, ms);
        true
    }
}

/// A card that is not there either: its files, how much more fits, and whether it
/// is in.
#[derive(Clone)]
struct Card(Rc<RefCell<(Written, usize, bool)>>);

/// The files' lengths, and what is written of them.
type Written = BTreeMap<u32, (u32, Vec<u8>)>;

impl Card {
    fn new(room: usize) -> Self {
        Self(Rc::new(RefCell::new((BTreeMap::new(), room, true))))
    }
    /// What is not whole by the time that the power goes is gone.
    fn restart(&self) -> Self {
        let whole = |_: &u32, file: &mut (u32, Vec<u8>)| file.0 as usize == file.1.len();
        self.0.borrow_mut().0.retain(whole);
        self.clone()
    }
    fn ids(&self) -> Vec<u32> {
        self.0.borrow().0.keys().copied().collect()
    }
}

impl Files for Card {
    fn create(&mut self, id: u32, len: u32) -> bool {
        let mut card = self.0.borrow_mut();
        if card.2 {
            card.0.insert(id, (len, Vec::new()));
        }
        card.2
    }
    fn write(&mut self, id: u32, at: u32, bytes: &[u8]) -> bool {
        let mut card = self.0.borrow_mut();
        let (files, room, true) = &mut *card else {
            return false;
        };
        let file = &mut files.get_mut(&id).unwrap().1;
        assert_eq!(file.len(), at as usize);
        if *room < bytes.len() {
            return false;
        }
        *room -= bytes.len();
        file.extend_from_slice(bytes);
        true
    }
    fn read(&mut self, id: u32, at: u32, out: &mut [u8]) -> usize {
        let card = self.0.borrow();
        let Some((_, file)) = card.0.get(&id).filter(|_| card.2) else {
            return 0;
        };
        let rest = file.get(at as usize..).unwrap_or_default();
        let count = rest.len().min(out.len());
        out[..count].copy_from_slice(&rest[..count]);
        count
    }
    fn remove(&mut self, id: u32) {
        let mut card = self.0.borrow_mut();
        if card.2
            && let Some((_, file)) = card.0.remove(&id)
        {
            card.1 += file.len();
        }
    }
    fn list(&self) -> Vec<(u32, u32)> {
        let card = self.0.borrow();
        let whole = card.0.iter().filter(|(_, f)| f.0 as usize == f.1.len());
        whole.map(|(id, file)| (*id, file.0)).collect()
    }
    fn keeps(&self) -> Keeps {
        match self.0.borrow().2 {
            true => Keeps::Lasting,
            false => Keeps::Lost,
        }
    }
}

struct Works {
    shop: Shop<Store<Card>>,
    rigs: Vec<Rig>,
    card: Option<Card>,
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
        cura: String::new(),
        way: 80.0,
        slicing: String::new(),
        settings: String::new(),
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
        Self::with_files(stations, Store::Memory(Memory::new(1 << 20)))
    }

    fn with_files(stations: Vec<StationConfig>, files: Store<Card>) -> Self {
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
                Rig(machine)
            })
            .collect();
        Self {
            shop: Shop::new(stations, files),
            rigs,
            card: None,
        }
    }

    fn with<R>(&mut self, f: impl FnOnce(&mut Shop<Store<Card>>, &mut [&mut dyn Drive]) -> R) -> R {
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
        // Heating up takes a minute or three.
        for _ in 0..(seconds + 300) * 100 {
            if done(self) {
                return;
            }
            self.step();
        }
        let works: Vec<_> = self.shop.stations.iter().map(|s| s.work).collect();
        panic!("never: {what}; {works:?}");
    }

    fn file(&mut self, name: &str, text: &str) -> u32 {
        let id = self.shop.begin_file(name, text.len() as u32, None).unwrap();
        for (i, piece) in text.as_bytes().chunks(100).enumerate() {
            self.shop.piece(id, i as u32 * 100, piece).unwrap();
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
        .add(package("Fine", 1, vec![part("fine", 1, &[fine])]))
        .unwrap();
    works.shop.add(package("Black", 1, vec![black])).unwrap();
    works
        .shop
        .add(package("Coarse", 1, vec![part("coarse", 1, &[coarse])]))
        .unwrap();
    works
        .shop
        .add(package("Plate", 1, vec![part("plate", 1, &[cut])]))
        .unwrap();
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
        .add(package("Clip", 1, vec![part("clip", 1, &[clip])]))
        .unwrap();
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
        .add(package("Ring", 1, vec![part("ring", 1, &[ring])]))
        .unwrap();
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
        .add(package("Bad", 2, vec![part("bad", 1, &[bad])]))
        .unwrap();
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
            *op = (roll() % 17) as u8;
        }
        let answer = works.with(|shop, drives| shop.request(&request, drives));
        assert!(!answer.is_empty());
    }
    let answer = works.with(|shop, drives| shop.request(&[0], drives));
    assert!(answer[0] == 0 && std::str::from_utf8(&answer[1..]).is_ok());
}

#[test]
fn a_restart_with_the_card_in_and_without_it() {
    let ada = || vec![printer("Ada", 250.0, 100)];
    let card = Card::new(1 << 20);
    let mut works = Works::with_files(ada(), Store::Card(card.clone()));
    works.load(0, "PLA", "#ffffff");
    works.shop.clear(0, true);
    let ring = works.file("ring.gcode", &gcode("PLA", 0.2, 40));
    let clip = works.file("clip.gcode", &gcode("PLA", 0.2, 30));
    let gone = works.file("gone.gcode", &gcode("PLA", 0.2, 20));
    let parts = vec![part("ring", 2, &[ring]), part("clip", 1, &[clip])];
    works.shop.add(package("Lamp", 1, parts)).unwrap();
    let last = package("Gone", 1, vec![part("gone", 1, &[gone])]);
    let last = works.shop.add(last).unwrap();
    works.until(200, "it starts", |w| {
        matches!(w.shop.stations[0].work, Work::Making(_))
    });
    let before = works.shop.to_bytes();
    // Taken away, but not kept yet when the power goes.
    let loose = works.file("loose.gcode", &gcode("PLA", 0.2, 10));
    let half = works.shop.begin_file("half.gcode", 1000, None).unwrap();
    assert_eq!(card.ids(), [ring, clip, gone, loose, half]);
    let queue = works.shop.queue.clone();

    let again = |bytes: &[u8], files| {
        let mut shop = Shop::new(ada(), files);
        assert!(shop.restore_bytes(bytes));
        shop
    };
    // Nonsense changes nothing, on the card neither.
    for cut in 0..before.len() {
        let mut broken = Shop::new(ada(), Store::Card(card.clone()));
        assert!(!broken.restore_bytes(&before[..cut]));
    }
    assert_eq!(card.ids().len(), 5);

    // Without the card, what is loaded is known, and the queue waits.
    let mut shop = again(&before, Store::Memory(Memory::new(9999)));
    assert!(shop.queue.packages.is_empty() && shop.queue.files.is_empty());
    assert_eq!(shop.stations[0].loaded, works.shop.stations[0].loaded);
    assert_eq!(shop.stations[0].work, Work::Unknown);
    let other = shop.begin_file("other.gcode", 3, None).unwrap();
    assert!(other > gone, "no number is used twice");
    shop.piece(other, 0, b"G28").unwrap();
    shop.end_file(other).unwrap();
    shop.add(package("Other", 1, vec![part("other", 1, &[other])]))
        .unwrap();
    shop.stations[0].loaded = None;
    let without = shop.to_bytes();

    // With it again, all is as it was, but for what never was in the queue.
    let mut shop = again(&without, Store::Card(card.restart()));
    assert_eq!(shop.stations[0].loaded, None);
    assert_eq!(card.ids(), [ring, clip, gone]);
    assert_eq!(shop.queue.packages.len(), 2);
    assert_eq!(shop.queue.files, queue.files[..3]);
    assert!(shop.queue.next_id >= other);
    // Had it been in all along, the bed would not be empty.
    let shop2 = again(&before, Store::Card(card.clone()));
    let ended = hs_cnc::Ended::Cancelled;
    assert!(matches!(shop2.stations[0].work, Work::Done(_, e) if e == ended));
    assert_eq!(shop2.queue.packages, works.shop.queue.packages);

    // A file that is gone takes its part with it, and that its package.
    assert!(shop.remove(last));
    let after = shop.to_bytes();
    let shop = again(&after, Store::Card(card.clone()));
    assert_eq!(card.ids(), [ring, clip]);
    assert_eq!(shop.queue.packages.len(), 1);
    card.clone().remove(ring);
    let shop = again(&after, Store::Card(card.clone()));
    assert_eq!(shop.queue.packages[0].parts.len(), 1);

    // Another card, or one given up.
    let shop = again(&after, Store::Card(Card::new(0)));
    assert!(shop.queue.packages.is_empty() && shop.queue.files.is_empty());
    let mut shop = again(&after, Store::Memory(Memory::new(0)));
    assert!(shop.forget_away() && !shop.forget_away());
    let shop = again(&shop.to_bytes(), Store::Card(card.clone()));
    assert!(shop.queue.packages.is_empty() && card.ids().is_empty());
}

#[test]
fn a_card_taken_out_in_the_middle_of_a_print() {
    let card = Card::new(1 << 20);
    let mut works = Works::with_files(vec![printer("Ada", 250.0, 100)], Store::Card(card.clone()));
    works.load(0, "PLA", "#ffffff");
    works.shop.clear(0, true);
    let ring = works.file("ring.gcode", &gcode("PLA", 0.2, 60).repeat(300));
    let ring = package("Ring", 3, vec![part("ring", 1, &[ring])]);
    works.shop.add(ring).unwrap();
    works.until(200, "it prints", |w| {
        w.rigs[0].0.controller.status().at > 900
    });
    let half = works.shop.begin_file("half.gcode", 1000, None).unwrap();
    works.shop.piece(half, 0, b"G28\n").unwrap();

    card.0.borrow_mut().2 = false;
    assert_eq!(works.shop.piece(half, 4, b"M84\n"), Err(NotTaken::CardLost));
    assert_eq!(
        works.shop.begin_file("no", 9, None),
        Err(NotTaken::CardLost)
    );
    let revision = works.shop.revision();
    works.step();
    assert_ne!(works.shop.revision(), revision, "the app hears of it");
    works.until(200, "it stops", |w| {
        matches!(
            w.shop.stations[0].work,
            Work::Done(_, hs_cnc::Ended::Cancelled)
        )
    });
    // The heaters are off, and nothing else is begun.
    works.shop.clear(0, false);
    works.shop.queue.packages[0].parts[0].held = false;
    for _ in 0..200 {
        works.step();
    }
    assert_eq!(works.shop.stations[0].work, Work::Clear);
    assert_eq!(works.rigs[0].0.controller.status().heat_target, [0.0; 2]);

    // The queue is kept, for when the card is back.
    let kept = works.shop.to_bytes();
    card.0.borrow_mut().2 = true;
    let mut again = Shop::new(vec![printer("Ada", 250.0, 100)], Store::Card(card));
    assert!(again.restore_bytes(&kept));
    assert_eq!(again.queue.packages, works.shop.queue.packages);
}

#[test]
fn a_full_card_and_a_full_queue() {
    let card = Card::new(1000);
    let mut works = Works::with_files(vec![printer("Ada", 250.0, 100)], Store::Card(card.clone()));
    let id = works.shop.begin_file("large.gcode", 3000, None).unwrap();
    works.shop.piece(id, 0, &[b'\n'; 900]).unwrap();
    assert_eq!(works.shop.piece(id, 0, b"G28"), Err(NotTaken::OutOfOrder));
    assert_eq!(
        works.shop.piece(id, 900, &[b'\n'; 900]),
        Err(NotTaken::NoRoom)
    );
    assert_eq!(works.shop.piece(id, 900, b"G28"), Err(NotTaken::OutOfOrder));
    assert!(card.ids().is_empty());

    // Whatever is asked for, what there is to keep stays below what can be.
    works.shop.set_most_kept(16_000);
    let long = "ü".repeat(120);
    let mut full = 0;
    for i in 0..400 {
        let asked = works.shop.begin_file(&long, 3, None).and_then(|id| {
            works.shop.piece(id, 0, b"G28")?;
            works.shop.end_file(id).unwrap();
            let parts = (0..i % 5 + 1).map(|_| part(&long, 1, &[id; 9])).collect();
            works.shop.add(package(&long, 1, parts))
        });
        match asked {
            Ok(_) => assert!(i < 200, "it fills up"),
            Err(why) => {
                assert_eq!(why, NotTaken::QueueFull);
                full += 1;
            }
        }
        works.shop.stations[0].loaded = Some(Material {
            kind: long.clone(),
            colour: long.clone(),
        });
        assert!(works.shop.to_bytes().len() <= 16_000);
    }
    assert!(full > 200, "{full}");
    // Taking something out makes room again.
    for _ in 0..4 {
        let first = works.shop.queue.packages[0].id;
        assert!(works.shop.remove(first));
    }
    works.shop.begin_file("small", 3, None).unwrap();
}

const ENDER: &str = include_str!("../../hs-cnc/tests/ender3-v2.cfg");

fn described(name: &str, slicing: &str, settings: &str) -> (StationConfig, Settings) {
    let words = ["Creality Ender-3", "creality_ender3", slicing, settings].map(String::from);
    let [model, cura, slicing, settings] = words;
    StationConfig::read(name.into(), model, cura, slicing, settings).unwrap()
}

/// A device with nothing set up on it, which can drive `most` machines.
fn bare(most: usize, files: Store<Card>) -> Works {
    let mut works = Works::with_files(vec![printer("", 1.0, 1); most], files);
    works.shop = Shop::new(Vec::new(), works.shop_files());
    works.shop.set_most_machines(most);
    works
}

impl Works {
    /// Files like those it has: the card's, or as much memory.
    fn shop_files(&self) -> Store<Card> {
        match &self.card {
            Some(card) => Store::Card(card.clone()),
            None => Store::Memory(Memory::new(1 << 20)),
        }
    }

    fn set_up(
        &mut self,
        i: Option<usize>,
        machine: (StationConfig, Settings),
    ) -> Result<usize, NotSetUp> {
        self.with(|shop, drives| shop.set_up_machine(i, machine, drives))
    }
}

#[test]
fn a_chip_that_drives_one_machine_takes_no_second() {
    let mut works = bare(1, Store::Memory(Memory::new(1 << 20)));
    works.step();
    assert_eq!(works.shop.stations.len(), 0);
    let ender = || described("Ada", "", ENDER);
    assert_eq!(works.set_up(None, ender()), Ok(0));
    assert_eq!(works.shop.stations[0].config.can.max, [235.0, 235.0, 250.0]);
    assert_eq!(works.set_up(None, ender()), Err(NotSetUp::Full));
    assert_eq!(works.set_up(Some(1), ender()), Err(NotSetUp::Full));
    assert_eq!(works.set_up(Some(7), ender()), Err(NotSetUp::Nothing));

    // It prints.
    works.load(0, "PLA", "#ffffff");
    works.shop.clear(0, true);
    let ring = works.file("ring.gcode", &gcode("PLA", 0.2, 40));
    let ring = package("Ring", 1, vec![part("ring", 1, &[ring])]);
    works.shop.add(ring).unwrap();
    works.until(100, "it starts", |w| {
        matches!(w.shop.stations[0].work, Work::Making(_))
    });
    // Its settings stay as they are meanwhile, but for its name and how things
    // are sliced for it.
    let larger = ENDER.replace("position_max: 235", "position_max: 300");
    let large = || described("Ada", "", &larger);
    assert_eq!(works.set_up(Some(0), large()), Err(NotSetUp::Busy));
    let removed = works.with(|shop, drives| shop.remove_machine(0, drives));
    assert_eq!(removed, Err(NotSetUp::Busy));
    assert_eq!(works.set_up(Some(0), described("Bea", "{}", ENDER)), Ok(0));
    assert_eq!(works.shop.stations[0].config.name, "Bea");
    assert!(matches!(works.shop.stations[0].work, Work::Making(_)));
    works.until(200, "it is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(..))
    });
    works.shop.clear(0, true);
    works.until(20, "it rests", |w| !w.rigs[0].0.controller.status().moving);
    assert_eq!(works.set_up(Some(0), large()), Ok(0));
    assert_eq!(works.shop.stations[0].config.can.max[0], 300.0);

    // Another one takes its place once it is gone.
    works
        .with(|shop, drives| shop.remove_machine(0, drives))
        .unwrap();
    assert!(works.shop.stations.is_empty());
    works.step();
    assert_eq!(works.set_up(None, ender()), Ok(0));
}

#[test]
fn what_was_sliced_for_some_is_made_by_no_others() {
    let card = Card::new(1 << 20);
    let mut works = bare(3, Store::Card(card.clone()));
    works.card = Some(card.clone());
    works.shop = Shop::new(Vec::new(), works.shop_files());
    works.shop.set_most_machines(3);
    for name in ["Ada", "Bo", "Cy"] {
        works
            .set_up(None, described(name, "{\"wall_line_count\":4}", ENDER))
            .unwrap();
    }
    let text = gcode("PLA", 0.2, 40);
    let mut file = |only| {
        let id = works
            .shop
            .begin_file("ring", text.len() as u32, Some(Stations(only)))
            .unwrap();
        works.shop.piece(id, 0, text.as_bytes()).unwrap();
        works.shop.end_file(id).unwrap();
        id
    };
    let (first, last) = (file(0b001), file(0b110));
    works
        .shop
        .add(package("Ring", 2, vec![part("ring", 1, &[first, last])]))
        .unwrap();
    works
        .shop
        .add(package("Lone", 1, vec![part("lone", 1, &[first])]))
        .unwrap();
    works.shop.learn_code(
        4_006_381_333_931,
        Material {
            kind: "PETG".into(),
            colour: "#0000ff".into(),
        },
    );
    // Two of them can start, each from its own.
    for i in [1, 2] {
        works.load(i, "PLA", "#ffffff");
        works.shop.clear(i, true);
    }
    works.until(100, "both start", |w| {
        [1, 2]
            .iter()
            .all(|i| matches!(w.shop.stations[*i].work, Work::Making(job) if job.file == last))
    });
    works.until(200, "both are done", |w| {
        [1, 2]
            .iter()
            .all(|i| matches!(w.shop.stations[*i].work, Work::Done(..)))
    });
    works.shop.clear(1, true);
    works.shop.clear(2, true);
    for _ in 0..100 {
        works.step();
    }
    assert_eq!(
        works.shop.stations[1].work,
        Work::Clear,
        "nothing here is for it"
    );

    // All of it is still so after a restart.
    let kept = works.shop.to_bytes();
    works.shop = Shop::new(Vec::new(), Store::Card(card.restart()));
    works.shop.set_most_machines(3);
    let empty = works.shop.to_bytes();
    for cut in 0..kept.len() {
        assert!(!works.shop.restore_bytes(&kept[..cut]));
    }
    assert_eq!(works.shop.to_bytes(), empty);
    assert!(works.shop.restore_bytes(&kept));
    let names: Vec<_> = works
        .shop
        .stations
        .iter()
        .map(|s| s.config.name.as_str())
        .collect();
    assert_eq!(names, ["Ada", "Bo", "Cy"]);
    assert_eq!(
        works.shop.stations[2].config.slicing,
        "{\"wall_line_count\":4}"
    );
    assert_eq!(works.shop.stations[2].config.can.max, [235.0, 235.0, 250.0]);
    assert_eq!(works.shop.code(4_006_381_333_931).unwrap().kind, "PETG");
    assert_eq!(works.shop.code(1), None);
    works.step();

    // With the first one gone, the others move up, and what is for them with
    // them. What was only for the first is for nobody.
    works.until(20, "they rest", |w| {
        w.rigs.iter().all(|r| !r.0.controller.status().moving)
    });
    works
        .with(|shop, drives| shop.remove_machine(0, drives))
        .unwrap();
    let only: Vec<_> = works.shop.queue.files.iter().map(|f| f.only).collect();
    assert_eq!(only, [Some(Stations(0)), Some(Stations(0b011))]);
    let lone = works.shop.queue.packages.last().unwrap().parts[0].clone();
    assert_eq!(works.shop.best_fit(&lone), Fit::Never(Never::Sliced));

    // No more machines than the device can drive, whatever was kept.
    let mut small = Shop::new(Vec::new(), Store::Card(card));
    small.set_most_machines(1);
    assert!(small.restore_bytes(&kept));
    assert_eq!(small.stations.len(), 1);
}

#[test]
fn setting_up_as_the_app_asks_for_it() {
    let mut works = bare(1, Store::Memory(Memory::new(1 << 20)));
    works.shop.set_most_kept(16_000);
    let ask = |i: u8, settings: &str| {
        let mut request = vec![0x0d, i];
        for word in ["Ada", "Creality Ender-3", "creality_ender3"] {
            request.push(word.len() as u8);
            request.extend_from_slice(word.as_bytes());
        }
        for text in ["{}", settings] {
            request.extend_from_slice(&(text.len() as u16).to_be_bytes());
            request.extend_from_slice(text.as_bytes());
        }
        request
    };
    let mut say = |request: &[u8]| works.with(|shop, drives| shop.request(request, drives));
    let wrong = say(&ask(
        255,
        &ENDER.replace("microsteps: 16\nrotation_distance: 8", ""),
    ));
    assert_eq!(wrong, b"\x00\x01stepper_z|rotation_distance|missing");
    assert_eq!(say(&ask(255, ENDER)), [0, 0, 0]);
    assert_eq!(say(&ask(255, ENDER)), b"\x02one more");
    assert_eq!(&say(&[0x0f, 0])[1..], ENDER.as_bytes());
    let all = String::from_utf8(say(&[0])).unwrap();
    for word in [
        "\"most\":1",
        "\"slicing\":\"{}\"",
        "\"own\":true",
        "\"pressed\":[0,0,0]",
    ] {
        assert!(all.contains(word), "{word} in {all}");
    }
    // Which way does it turn?
    let mut nudge = vec![0x08, 0, 14, 2];
    nudge.extend_from_slice(&10f32.to_be_bytes());
    assert_eq!(say(&nudge), [0]);
    assert_eq!(say(&nudge), b"\x02busy");
    works.until(10, "it has moved", |w| {
        (w.rigs[0].0.motors.position()[2] - 10.0).abs() < 0.01
    });
}
