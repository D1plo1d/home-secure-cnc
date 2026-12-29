// SPDX-License-Identifier: AGPL-3.0-or-later

//! Several devices that share a queue, over a network that loses packets.

use hs_cnc::Ended;
use hs_shop::{
    Change, Decision, END, Fit, Keeps, Material, Member, Memory, NewRoll, Package, Share, Shared,
    Shop, Store, Version, Which, Wish, Work, merge,
};
use std::collections::BTreeMap;

mod works;
use hs_wire::ChangePackageWhat as OfPackage;
use hs_wire::ChangePartWhat as OfPart;
use hs_wire::RequestWhat as What;
use hs_wire::{self as w, AnswerWhat as Said, Message};
use works::*;

type Known = BTreeMap<Vec<u8>, (Version, Vec<u8>)>;

/// What `hs_device` does with records: whatever it says is done is so for all, and it
/// says nothing while fewer than half can be reached.
#[derive(Default)]
struct Records {
    now: Known,
    count: u32,
    /// What each device has of them in its flash.
    told: Vec<Known>,
    standing: Vec<Option<bool>>,
    /// What devices ask, and when they are to hear.
    asked: Vec<(usize, Change, u32)>,
}

impl Records {
    fn apply(&mut self, change: &Change) -> Decision {
        assert!(change.key.len() <= 64);
        let now = self.now.get(&change.key).map(|(version, _)| *version);
        if now != change.was {
            return Decision::Changed;
        }
        self.count += 1;
        match &change.value {
            None => {
                self.now.remove(&change.key);
            }
            Some(value) => {
                assert!(value.len() <= 2048, "{}", value.len());
                let size = |(key, (_, value)): (&Vec<u8>, &(Version, Vec<u8>))| {
                    16 + key.len() + value.len()
                };
                if self.now.iter().map(size).sum::<usize>() + 16 + value.len() > 8192 {
                    return Decision::Full;
                }
                let version = (1, self.count);
                self.now
                    .insert(change.key.clone(), (version, value.clone()));
            }
        }
        Decision::Done
    }
}

/// Devices, each with a shop of its own.
struct Yard {
    now: u32,
    devices: Vec<Works>,
    /// Which can be reached.
    up: Vec<bool>,
    /// One packet in this many is lost.
    lose: u32,
    dice: u32,
    sent: Vec<usize>,
    /// What `hs_device` does: the file that each is getting, how much of it has
    /// come, and since when nothing has.
    getting: Vec<Option<(Shared, u32, u32)>>,
    records: Records,
    /// Devices of the group that make nothing, and are always there.
    others: usize,
    /// What each device has kept of its queue, which it writes down now and then.
    kept: Vec<Vec<u8>>,
}

fn id(i: usize) -> Member {
    [0xa0 + i as u8; 8]
}

impl Yard {
    fn new(devices: Vec<Works>) -> Self {
        let count = devices.len();
        let mut yard = Self {
            now: 1000,
            devices,
            up: vec![true; count],
            lose: 0,
            dice: 7,
            sent: vec![0; count],
            getting: vec![None; count],
            records: Records {
                told: vec![Known::new(); count],
                standing: vec![None; count],
                ..Records::default()
            },
            others: 1,
            kept: vec![Vec::new(); count],
        };
        (0..count).for_each(|i| yard.introduce(i));
        yard
    }

    /// Printers of one device each, with PLA on and nothing on the bed.
    fn printers(names: &[&str]) -> Self {
        let mut yard = Self::new(
            names
                .iter()
                .map(|name| {
                    let card = Card::new(10_000_000);
                    let mut works = Works::with_files(
                        vec![printer(name, 250.0, 80)],
                        Store::Card(card.clone()),
                    );
                    works.card = Some(card);
                    works.load(0, "PLA", "#ffffff");
                    works
                })
                .collect(),
        );
        for works in &mut yard.devices {
            works.shop.clear(0, true);
        }
        yard
    }

    /// Tells a device who is of the group.
    fn introduce(&mut self, i: usize) {
        let others: Vec<(Member, bool)> = (0..self.devices.len())
            .filter(|k| *k != i)
            .map(|k| (id(k), self.up[k] && self.up[i]))
            .collect();
        let random = u64::from(self.now).wrapping_mul(0x9e37_79b9_7f4a_7c15) + i as u64;
        self.devices[i].shop.set_group(id(i), &others, random);
    }

    fn chance(&mut self, of: u32) -> bool {
        self.dice = self
            .dice
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        (self.dice >> 8).is_multiple_of(of)
    }

    /// Whether what a device asks can be decided.
    fn decides(&self, i: usize) -> bool {
        let there = self.up.iter().filter(|up| **up).count() + self.others;
        self.up[i] && there * 2 > self.up.len() + self.others
    }

    /// Tells a device what the records are.
    fn tell(&mut self, i: usize) {
        let now = self.records.now.clone();
        let told = std::mem::replace(&mut self.records.told[i], now.clone());
        for key in told.keys().filter(|key| !now.contains_key(*key)) {
            self.shop(i).record(key, None);
        }
        for (key, (version, value)) in &now {
            if told.get(key).is_none_or(|(was, _)| was != version) {
                self.shop(i).record(key, Some((value, *version)));
            }
        }
    }

    fn agree(&mut self, i: usize) {
        let decides = self.decides(i);
        if self.records.standing[i] != Some(decides) {
            self.records.standing[i] = Some(decides);
            self.shop(i).set_standing(Some(decides));
        }
        if decides {
            if self.chance(4) {
                self.tell(i);
            }
            let now = self.now;
            let due = |(who, _, at): &(usize, Change, u32)| *who == i && *at <= now;
            while let Some(at) = self.records.asked.iter().position(due) {
                let (_, change, _) = self.records.asked.remove(at);
                let how = self.records.apply(&change);
                self.tell(i);
                self.shop(i).decided(&change, how);
            }
        }
        while self.records.asked.iter().filter(|a| a.0 == i).count() < 8
            && let Some(change) = self.shop(i).propose()
        {
            let at = self.now + 20 + (self.dice >> 9) % 200;
            self.chance(2);
            self.records.asked.push((i, change, at));
        }
    }

    fn cut(&mut self, i: usize, up: bool) {
        self.up[i] = up;
        (0..self.devices.len()).for_each(|k| self.introduce(k));
    }

    fn shop(&mut self, i: usize) -> &mut Shop<Store<Card>> {
        &mut self.devices[i].shop
    }

    fn step(&mut self) {
        self.now += 10;
        for i in 0..self.devices.len() {
            self.devices[i].step();
            if self.chance(30) {
                self.keep(i);
            }
            self.agree(i);
            self.bring(i);
            while let Some((to, packet)) = self.devices[i].shop.say(self.now) {
                assert!(packet.len() <= 1100, "{} bytes", packet.len());
                self.sent[i] += 1;
                let lost = self.lose > 0 && self.chance(self.lose);
                let k = usize::from(to[0] - 0xa0);
                if lost || !self.up[i] || !self.up[k] {
                    continue;
                }
                let now = self.now;
                self.devices[k].with(|shop, drives| shop.hear(now, id(i), &packet, drives));
            }
        }
    }

    /// Moves files as `hs_device` does: from any that has it, checked, and given up
    /// after a while without any.
    fn bring(&mut self, i: usize) {
        let wanted = self.devices[i].shop.wanted();
        let same = |g: &(Shared, u32, u32)| wanted.is_some_and(|(shared, _)| shared == g.0);
        if !self.getting[i].as_ref().is_some_and(same) {
            self.getting[i] = wanted.map(|(shared, _)| (shared, 0, self.now));
        }
        let Some((shared, at, since)) = self.getting[i] else {
            return;
        };
        let id: [u8; 32] = shared[..32].try_into().unwrap();
        let mut bytes = [0; 2048];
        let given = (0..self.devices.len())
            .filter(|k| *k != i && self.up[*k] && self.up[i])
            .find_map(|k| self.devices[k].shop.give(&id, at, &mut bytes));
        match given {
            Some((key, count)) if count > 0 => {
                assert_eq!(key, shared[32..64]);
                let end = at + count as u32;
                if self.devices[i].shop.arrived(&id, at, &bytes[..count]) {
                    self.getting[i] = Some((shared, end, self.now));
                    if end == u32::from_be_bytes(shared[64..].try_into().unwrap()) {
                        self.devices[i].shop.arrival_over(&id, true);
                    }
                }
            }
            _ if self.now - since > 20_000 => self.devices[i].shop.arrival_over(&id, false),
            _ => {}
        }
    }

    fn run(&mut self, seconds: u32) {
        (0..seconds * 100).for_each(|_| self.step());
    }

    fn until(&mut self, seconds: u32, what: &str, done: impl Fn(&Self) -> bool) {
        for _ in 0..seconds * 100 {
            if done(self) {
                return;
            }
            self.step();
        }
        let works: Vec<_> = self
            .devices
            .iter()
            .map(|d| d.shop.stations[0].work)
            .collect();
        panic!("never: {what}; {works:?}");
    }

    fn work(&self, i: usize) -> Work {
        self.devices[i].shop.stations[0].work
    }

    fn is_making(&self, i: usize) -> bool {
        matches!(self.work(i), Work::Making(_))
    }

    /// Takes off whatever is done, for so long.
    fn tend(&mut self, seconds: u32, done: impl Fn(&Self) -> bool) {
        for _ in 0..seconds * 100 {
            if done(self) {
                return;
            }
            for i in 0..self.devices.len() {
                if matches!(self.work(i), Work::Done(_, Ended::Done)) {
                    assert!(self.shop(i).clear(0, true));
                }
            }
            self.step();
        }
        panic!("never done");
    }

    fn keep(&mut self, i: usize) {
        self.kept[i] = self.shop(i).to_bytes();
        self.shop(i).kept();
    }

    /// Switches a device off and on again, with what it kept.
    fn restart(&mut self, i: usize) {
        self.keep(i);
        self.cut_power(i);
    }

    /// The same, and it had no time to write anything down.
    fn cut_power(&mut self, i: usize) {
        let kept = self.kept[i].clone();
        let card = self.devices[i].card.clone().unwrap().restart();
        let config = self.devices[i].shop.stations[0].config.clone();
        let mut works = Works::with_files(vec![config], Store::Card(card.clone()));
        works.card = Some(card);
        assert!(works.shop.restore_bytes(&kept));
        self.devices[i] = works;
        self.wake(i);
    }

    /// Has a device that has just been switched on told what it needs to know.
    fn wake(&mut self, i: usize) {
        self.introduce(i);
        // What it had asked was decided or not: it does not hear.
        let asked = std::mem::take(&mut self.records.asked);
        for (who, change, at) in asked {
            if who != i {
                self.records.asked.push((who, change, at));
            } else if self.decides(i) && self.chance(2) {
                self.records.apply(&change);
            }
        }
        self.records.standing[i] = None;
        for (key, (version, value)) in self.records.told[i].clone() {
            self.shop(i).record(&key, Some((&value, version)));
        }
    }

    fn first(&self, i: usize) -> &Package {
        &self.devices[i].shop.queue.packages[0]
    }
}

/// So long that it does not fit a few packets: with comments, as slicers write.
fn long(size: u32) -> String {
    let mut text = gcode("PLA", 0.2, size);
    for i in 0..3000 {
        text += &format!("; line {i} of something that is not of any use\n");
    }
    text
}

#[test]
fn a_queue_added_on_one_printer_is_made_by_all_of_them() {
    let mut yard = Yard::printers(&["Ada", "Bo", "Cy"]);
    yard.lose = 8;
    yard.run(2);
    let text = long(40);
    let file = yard.devices[0].file("lamp.gcode", &text);
    let parts = vec![part("lamp", 6, &[file])];
    yard.shop(0).add(package("Lamps", 1, parts)).unwrap();
    yard.until(60, "all three make one", |y| (0..3).all(|i| y.is_making(i)));
    // The copies are whole.
    for i in [1, 2] {
        let Work::Making(job) = yard.work(i) else {
            unreachable!()
        };
        assert_eq!(job.home, id(0));
        assert!((0..3).all(|k| yard.first(k).parts[0].making == 3));
        let file = yard.shop(i).queue.file(job.file).unwrap().clone();
        assert_eq!(
            (file.name.as_str(), file.len),
            ("lamp.gcode", text.len() as u32)
        );
        let card = yard.devices[i].card.clone().unwrap();
        assert_eq!(card.0.borrow().0[&job.file].1, text.as_bytes());
        assert_eq!(
            yard.shop(i).stations[0].guest.as_ref().unwrap().part,
            "lamp"
        );
    }
    yard.tend(4000, |y| y.devices[0].shop.queue.packages[0].is_made());
    yard.run(20);
    let part = yard.shop(0).queue.packages[0].parts[0].clone();
    assert_eq!((part.made, part.making), (6, 0), "six, and not one more");
    assert!((0..3).all(|i| yard.work(i) == Work::Clear));
}

#[test]
fn the_order_is_that_of_all_queues_together() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    // Neither may start yet.
    yard.shop(0).stations[0].resting = true;
    yard.shop(1).stations[0].resting = true;
    yard.run(6);
    let mut ids = Vec::new();
    for (i, name) in [(0, "first"), (1, "second"), (0, "third"), (1, "fourth")] {
        let file = yard.devices[i].file(name, &gcode("PLA", 0.2, 30));
        let parts = vec![part(name, 1, &[file])];
        ids.push(yard.shop(i).add(package(name, 1, parts)).unwrap());
        yard.run(6);
    }
    // The last one is wanted first after all.
    let first = What::ChangePackage(w::ChangePackage {
        package: ids[3],
        what: Some(w::ChangePackageWhat::MoveTo(0)),
    });
    let done = yard.devices[1].with(|shop, drives| ask(shop, drives, first));
    assert_eq!(done, DONE);
    yard.run(6);

    // One printer makes them all, wherever they were added.
    yard.shop(0).stations[0].resting = false;
    let mut order = Vec::new();
    for _ in 0..4 {
        yard.until(400, "one is done", |y| matches!(y.work(0), Work::Done(..)));
        let Work::Done(job, _) = yard.work(0) else {
            unreachable!()
        };
        order.push(yard.shop(0).queue.file(job.file).unwrap().name.clone());
        yard.shop(0).clear(0, true);
    }
    assert_eq!(order, ["fourth", "first", "second", "third"]);
    yard.run(20);
    for i in 0..2 {
        assert!(yard.shop(i).queue.packages.iter().all(|p| p.is_made()));
    }
}

#[test]
fn a_printer_that_drops_off_goes_on_and_says_so_later() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.shop(0).stations[0].resting = true;
    yard.run(6);
    let file = yard.devices[0].file("vase", &long(30));
    let parts = vec![part("vase", 1, &[file])];
    let package = yard.shop(0).add(package("Vase", 1, parts)).unwrap();
    yard.until(60, "Bo makes it", |y| y.is_making(1));

    // Out of reach, it goes on. Nobody else begins the same part.
    yard.cut(1, false);
    yard.shop(0).stations[0].resting = false;
    yard.until(400, "it is done", |y| matches!(y.work(1), Work::Done(..)));
    yard.shop(1).clear(0, true);
    yard.run(60);
    assert_eq!(yard.work(0), Work::Clear, "Ada has begun it as well");
    assert!(!yard.shop(0).remove(package), "it is being made");
    // Even if both are switched off in between.
    yard.restart(0);
    yard.restart(1);
    yard.shop(0).clear(0, true);
    yard.shop(1).clear(0, true);
    yard.run(30);
    assert_eq!(yard.work(0), Work::Clear);
    yard.cut(1, true);
    yard.run(20);
    for i in 0..2 {
        let part = &yard.first(i).parts[0];
        assert_eq!((part.made, part.making), (1, 0));
    }
}

/// A request of the app about the first part of the first package.
fn about(yard: &mut Yard, i: usize, what: OfPart) -> Said {
    let (package, part) = (yard.first(i).id, yard.first(i).parts[0].id);
    let what = What::ChangePart(w::ChangePart {
        package,
        part,
        what: Some(what),
    });
    yard.devices[i].with(|shop, drives| ask(shop, drives, what))
}

fn change(yard: &mut Yard, i: usize, what: OfPackage) -> Said {
    let what = What::ChangePackage(w::ChangePackage {
        package: yard.first(i).id,
        what: Some(what),
    });
    yard.devices[i].with(|shop, drives| ask(shop, drives, what))
}

#[test]
fn a_printer_that_never_comes_back_is_given_up_by_a_person() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.shop(0).stations[0].resting = true;
    yard.run(6);
    let file = yard.devices[0].file("vase", &long(30));
    let parts = vec![part("vase", 1, &[file])];
    yard.shop(0).add(package("Vase", 1, parts)).unwrap();
    yard.until(60, "Bo makes it", |y| y.is_making(1));
    let not_now = refused("not now");
    assert_eq!(
        about(&mut yard, 0, OfPart::NotBeingMade),
        not_now,
        "not while it is there"
    );
    yard.cut(1, false);
    yard.run(20);
    let all = yard.devices[0].with(look);
    assert!(
        all.contains("\"lent\":[{\"name\":\"Bo\",\"up\":false}]"),
        "{all}"
    );
    assert_eq!(about(&mut yard, 0, OfPart::NotBeingMade), DONE);
    yard.shop(0).stations[0].resting = false;
    yard.until(60, "Ada makes it", |y| y.is_making(0));
    // What the other says about it later changes nothing.
    yard.until(400, "it is done", |y| matches!(y.work(1), Work::Done(..)));
    yard.shop(1).clear(0, true);
    yard.cut(1, true);
    yard.run(20);
    assert_eq!(yard.first(0).parts[0].made, 0);
}

#[test]
fn what_is_lost_in_a_power_cut_is_made_again() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.shop(0).stations[0].resting = true;
    yard.run(6);
    let file = yard.devices[0].file("vase", &long(30));
    let parts = vec![part("vase", 1, &[file])];
    // Bo's power goes in the middle of the copy, and it had not kept anything.
    yard.shop(0).add(package("Vase", 1, parts)).unwrap();
    yard.until(60, "Bo fetches it", |y| {
        matches!(y.work(1), Work::Fetching(_)) && y.first(0).parts[0].making == 1
    });
    yard.restart(1);
    yard.until(60, "Ada has heard", |y| y.first(0).parts[0].making == 0);
    yard.shop(1).clear(0, true);
    yard.until(60, "Bo makes it after all", |y| y.is_making(1));

    // The only one with the file goes away in the middle of the copy: it is given
    // back, and the printer does something else.
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.others = 2;
    yard.shop(0).stations[0].resting = true;
    yard.run(6);
    let file = yard.devices[0].file("vase", &long(30));
    let parts = vec![part("vase", 1, &[file])];
    yard.shop(0).add(package("Vase", 1, parts)).unwrap();
    yard.until(60, "Bo fetches it", |y| {
        matches!(y.work(1), Work::Fetching(_))
    });
    yard.cut(0, false);
    yard.until(60, "Bo gives up", |y| y.work(1) == Work::Clear);
    let file = yard.devices[1].file("cup", &gcode("PLA", 0.2, 30));
    let parts = vec![part("cup", 1, &[file])];
    yard.shop(1).add(package("Cup", 1, parts)).unwrap();
    yard.until(60, "Bo makes its own", |y| y.is_making(1));
    yard.cut(0, true);
    yard.run(30);
    assert_eq!(yard.first(0).parts[0].making, 0);
}

#[test]
fn a_queue_outlives_the_printer_that_it_was_added_on() {
    let mut yard = Yard::printers(&["Ada", "Bo", "Cy"]);
    yard.run(6);
    let file = yard.devices[0].file("lamp", &long(40));
    let parts = vec![part("lamp", 6, &[file])];
    yard.shop(0).add(package("Lamps", 1, parts)).unwrap();
    yard.until(60, "all three make one", |y| (0..3).all(|i| y.is_making(i)));
    // Ada comes to rest, and is never seen again.
    yard.until(400, "it is done", |y| matches!(y.work(0), Work::Done(..)));
    yard.shop(0).stations[0].resting = true;
    yard.shop(0).clear(0, true);
    yard.run(5);
    yard.cut(0, false);
    yard.tend(400, |y| {
        y.first(1).parts[0].made == 3 && y.is_making(1) && y.is_making(2)
    });
    // Nor are the others as they were: a power cut for all.
    yard.restart(1);
    yard.restart(2);
    assert_eq!(yard.shop(1).queue.packages[0].name, "Lamps");
    for i in [1, 2] {
        assert!(matches!(yard.work(i), Work::Done(_, Ended::Cancelled)));
        assert!(yard.shop(i).clear(0, false));
    }
    yard.run(5);
    assert!(yard.first(1).parts[0].held && yard.first(2).parts[0].held);
    assert_eq!(about(&mut yard, 2, OfPart::GoOn), DONE);
    yard.until(60, "both go on", |y| y.is_making(1) && y.is_making(2));
    yard.tend(4000, |y| y.first(1).is_made() && y.first(2).is_made());
    yard.run(20);
    let part = &yard.first(2).parts[0];
    assert_eq!((part.made, part.making), (6, 0));
}

#[test]
fn a_printer_that_is_cut_off_begins_only_what_nobody_else_knows_of() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.shop(0).stations[0].resting = true;
    yard.shop(1).stations[0].resting = true;
    yard.run(6);
    let vase = yard.devices[0].file("vase", &gcode("PLA", 0.2, 30));
    let parts = vec![part("vase", 2, &[vase])];
    yard.shop(0).add(package("Vase", 1, parts)).unwrap();
    yard.run(10);
    assert!(matches!(yard.first(1).share, Share::Shared(_)));

    yard.cut(0, false);
    yard.run(5);
    yard.shop(0).stations[0].resting = false;
    yard.run(60);
    assert_eq!(yard.work(0), Work::Clear, "it is the group's");
    assert!(yard.shop(0).stations[0].wants.is_none());
    let apart = refused("apart");
    assert_eq!(about(&mut yard, 0, OfPart::Copies(9)), apart);
    assert_eq!(change(&mut yard, 0, OfPackage::Remove), apart);
    assert_eq!(yard.first(0).parts[0].copies, 2);

    // What is added now is Ada's alone, and made though it is behind the other.
    let cup = yard.devices[0].file("cup", &gcode("PLA", 0.2, 30));
    let parts = vec![part("cup", 3, &[cup])];
    yard.shop(0).add(package("Cup", 1, parts)).unwrap();
    yard.until(60, "Ada makes a cup", |y| y.is_making(0));
    let name = |y: &Yard, i: usize| y.devices[i].shop.stations[0].work.job().map(|j| j.file);
    assert_eq!(name(&yard, 0), Some(cup));
    assert_eq!(yard.shop(1).queue.packages.len(), 1);

    // Back again, the rest is everybody's: what is being made is made once.
    yard.cut(0, true);
    yard.shop(1).stations[0].resting = false;
    yard.until(60, "Bo makes a vase", |y| {
        y.is_making(1) && y.devices[1].shop.queue.packages.len() == 2
    });
    let cups = &yard.shop(1).queue.packages[1];
    assert_eq!((cups.name.as_str(), cups.parts[0].making), ("Cup", 1));
    yard.tend(4000, |y| {
        let made = |shop: &Shop<_>| shop.queue.packages.iter().all(|p| p.is_made());
        made(&y.devices[0].shop) && made(&y.devices[1].shop)
    });
    for i in 0..2 {
        let made: Vec<u16> = yard
            .shop(i)
            .queue
            .packages
            .iter()
            .map(|p| p.parts[0].made)
            .collect();
        assert_eq!(made, [2, 3]);
    }
}

#[test]
fn of_two_neither_goes_on_without_the_other() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.others = 0;
    yard.run(6);
    let file = yard.devices[0].file("vase", &gcode("PLA", 0.2, 30));
    let parts = vec![part("vase", 3, &[file])];
    yard.shop(0).add(package("Vase", 1, parts)).unwrap();
    yard.until(60, "both make one", |y| y.is_making(0) && y.is_making(1));
    yard.cut(1, false);
    yard.until(400, "they are done", |y| {
        (0..2).all(|i| matches!(y.work(i), Work::Done(..)))
    });
    yard.shop(0).clear(0, true);
    yard.shop(1).clear(0, true);
    yard.run(100);
    assert!((0..2).all(|i| yard.work(i) == Work::Clear));
    let all = yard.devices[0].with(look);
    assert!(all.contains("\"decides\":false"));
    // One of them is told to go on: here, that there is somebody else.
    yard.others = 1;
    yard.until(60, "Ada makes the last", |y| y.is_making(0));
    yard.cut(1, true);
    yard.tend(4000, |y| y.first(0).is_made() && y.first(1).is_made());
    assert_eq!(yard.first(1).parts[0].made, 3);
}

#[test]
fn a_group_takes_over_what_is_being_made() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    // Ada is on its own at first.
    yard.shop(0).set_group(id(0), &[], 1);
    yard.records.standing[0] = Some(true);
    let file = yard.devices[0].file("vase", &gcode("PLA", 0.2, 30));
    let parts = vec![part("vase", 4, &[file])];
    yard.shop(0).add(package("Vase", 1, parts)).unwrap();
    for _ in 0..200 {
        yard.devices[0].step();
    }
    assert!(yard.is_making(0) && yard.first(0).share == Share::Own);
    yard.records.standing[0] = None;
    yard.introduce(0);
    yard.until(60, "Bo makes the second", |y| y.is_making(1));
    assert_eq!(yard.first(1).parts[0].making, 2);
    yard.tend(4000, |y| y.first(0).is_made() && y.first(1).is_made());
    yard.run(20);
    let part = &yard.first(1).parts[0];
    assert_eq!((part.made, part.making), (4, 0));
}

#[test]
fn any_of_them_changes_what_there_is_to_make() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.shop(0).stations[0].resting = true;
    yard.shop(1).stations[0].resting = true;
    yard.run(6);
    let file = yard.devices[0].file("vase", &gcode("PLA", 0.2, 30));
    let parts = vec![part("vase", 1, &[file])];
    yard.shop(0).add(package("Vase", 1, parts)).unwrap();
    yard.run(10);
    // It is seen at once where it is done, and soon everywhere.
    assert_eq!(change(&mut yard, 1, OfPackage::Copies(5)), DONE);
    assert_eq!(yard.first(1).copies, 5);
    assert_eq!(change(&mut yard, 0, OfPackage::Hold(true)), DONE);
    assert_eq!(about(&mut yard, 1, OfPart::Copies(2)), DONE);
    let wish = OfPart::Wish(w::Wish {
        kind: "PETG".into(),
        colour: "#ff0000".into(),
        machine: Some(w::Machine {
            device: id(1).into(),
            number: 0,
        }),
        ..w::Wish::default()
    });
    assert_eq!(about(&mut yard, 1, wish), DONE);
    yard.run(5);
    for i in 0..2 {
        let vase = yard.first(i);
        assert_eq!((vase.copies, vase.held, vase.parts[0].copies), (5, true, 2));
        let wish = &vase.parts[0].wish;
        let device = if i == 1 { hs_shop::HERE } else { id(1) };
        assert_eq!(wish.station, Some(Which { device, i: 0 }));
        assert_eq!(wish.kind, "PETG");
    }
    // Taken out on one, it is gone from all, and can be had back with what was made.
    let gone = yard.first(1).id;
    assert!(yard.shop(1).remove(gone));
    assert!(yard.shop(1).queue.packages.is_empty());
    yard.run(10);
    assert!(yard.shop(0).queue.packages.is_empty() && yard.records.now.is_empty());
    assert!(yard.shop(1).restore(gone));
    yard.run(10);
    assert_eq!(yard.first(0).copies, 5);
    assert_eq!(yard.first(0).parts[0].wish.kind, "PETG");
}

#[test]
fn a_group_with_no_room_for_more_says_so() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.shop(0).stations[0].resting = true;
    yard.shop(1).stations[0].resting = true;
    yard.run(6);
    let file = yard.devices[0].file("vase", &gcode("PLA", 0.2, 30));
    let mut count = 0;
    let why = loop {
        let parts = vec![part("vase", 1, &[file])];
        match yard.shop(count % 2).add(package("Vase", 1, parts.clone())) {
            Ok(_) => count += 1,
            Err(why) if count % 2 == 0 => break why,
            Err(_) => count += 1,
        }
        yard.run(1);
        assert!(count < 200);
    };
    assert_eq!(why, hs_shop::NotTaken::GroupFull);
    let there = yard.shop(1).queue.packages.len();
    assert!(there > 30, "{there}");
    // All that was taken is the group's, and what there is can still be made.
    for i in 0..2 {
        let mut all = yard.shop(i).queue.packages.iter();
        assert!(all.all(|p| matches!(p.share, Share::Shared(_))));
        yard.shop(i).stations[0].resting = false;
    }
    yard.until(60, "both make one", |y| y.is_making(0) && y.is_making(1));
}

/// Printers come and go, lose their power and what they had asked, and packets, and a
/// person takes everything off: in the end there is exactly what was asked for, and
/// nothing was begun more often than that.
#[test]
fn whatever_happens_each_copy_is_made_once() {
    // More of them, when something about it changes: SEEDS=0..40.
    let seeds = std::env::var("SEEDS").unwrap_or("0..2".into());
    let (from, to) = seeds.split_once("..").unwrap();
    for seed in from.parse::<u32>().unwrap()..to.parse().unwrap() {
        let mut yard = Yard::printers(&["Ada", "Bo", "Cy", "Di"]);
        (yard.dice, yard.lose) = (seed * 7919 + 1, 6);
        yard.others = (seed % 2) as usize;
        yard.run(3);
        let mut wanted = Vec::new();
        for (i, copies) in [(0usize, 3u16), (1, 5), (2, 1), (0, 4)] {
            let name = format!("{i}-{copies}");
            let file = yard.devices[i].file(&name, &gcode("PLA", 0.2, 15 + 5 * u32::from(copies)));
            // Some of them are several of the same thing: there it matters which one each is for.
            let (sets, each) = if i == 0 { (copies, 1) } else { (1, copies) };
            let parts = vec![part(&name, each, &[file])];
            yard.shop(i).add(package(&name, sets, parts)).unwrap();
            wanted.push((name, copies));
        }
        // How often each was begun, less those that a power cut has spoilt.
        let mut begun: BTreeMap<String, i32> = BTreeMap::new();
        let mut before = [None; 4];
        for step in 0..400_000 {
            if step > 60_000 && step % 100 == 0 {
                for i in 0..4 {
                    if !yard.up[i] {
                        yard.cut(i, true);
                    }
                }
            }
            if yard.chance(3000) && step < 60_000 {
                let i = (yard.dice >> 12) as usize % 4;
                match yard.chance(3) {
                    true => yard.cut_power(i),
                    false => {
                        let up = !yard.up[i];
                        yard.cut(i, up);
                    }
                }
            }
            for i in 0..4 {
                let job = match yard.work(i) {
                    Work::Making(job) => Some((job.home, job.package)),
                    _ => None,
                };
                let name = |y: &Yard| {
                    let station = &y.devices[i].shop.stations[0];
                    let guest = station.guest.as_ref().map(|names| names.part.clone());
                    guest.unwrap_or_else(|| {
                        let job = station.work.job().unwrap();
                        y.devices[i]
                            .shop
                            .queue
                            .package_of(&job)
                            .unwrap()
                            .name
                            .clone()
                    })
                };
                if job.is_some() && before[i].is_none() {
                    *begun.entry(name(&yard)).or_default() += 1;
                }
                before[i] = job;
                match yard.work(i) {
                    Work::Done(_, Ended::Done) => assert!(yard.shop(i).clear(0, true)),
                    Work::Done(_, _) => {
                        // It was spoilt, and may be made again.
                        *begun.entry(name(&yard)).or_default() -= 1;
                        assert!(yard.shop(i).clear(0, false));
                    }
                    Work::Unknown => assert!(yard.shop(i).clear(0, true)),
                    _ => {}
                }
            }
            for at in 0..yard.shop(0).queue.packages.len() {
                let package = &yard.shop(0).queue.packages[at];
                if package.parts[0].held {
                    let go_on = What::ChangePart(w::ChangePart {
                        package: package.id,
                        part: package.parts[0].id,
                        what: Some(OfPart::GoOn),
                    });
                    yard.devices[0].with(|shop, drives| ask(shop, drives, go_on));
                }
            }
            yard.step();
            for (name, copies) in &wanted {
                let begun = begun.get(name).copied().unwrap_or(0);
                assert!(begun <= i32::from(*copies), "{name} at {step} of {seed}");
            }
            let all = |y: &Yard| {
                y.devices.iter().all(|d| {
                    let packages = &d.shop.queue.packages;
                    packages.len() == 4 && packages.iter().all(|p| p.is_made())
                })
            };
            if step > 60_000 && all(&yard) {
                break;
            }
        }
        yard.run(20);
        for i in 0..4 {
            for (name, copies) in &wanted {
                let packages = &yard.shop(i).queue.packages;
                let one = packages.iter().find(|p| p.name == *name);
                let part = &one
                    .unwrap_or_else(|| panic!("{name} is gone from {i}"))
                    .parts[0];
                assert_eq!(
                    (part.made, part.making),
                    (*copies, 0),
                    "{name} on {i}, {seed}"
                );
                assert_eq!(
                    part.sets,
                    one.unwrap().parts[0].for_each(*copies)[..part.sets.len()]
                );
                assert_eq!(
                    part.sets.iter().sum::<u16>(),
                    *copies,
                    "{name}: {:?}",
                    part.sets
                );
            }
        }
    }
}

#[test]
fn two_halves_that_went_on_apart_lose_nothing() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.run(6);
    let file = yard.devices[0].file("vase", &gcode("PLA", 0.2, 30));
    let parts = vec![part("vase", 4, &[file])];
    yard.shop(0).add(package("Vase", 1, parts)).unwrap();
    yard.until(60, "both make one", |y| y.is_making(0) && y.is_making(1));
    let of_part = |known: &Known| {
        let (key, (_, value)) = known.iter().find(|(key, _)| key.len() > 13).unwrap();
        (key.clone(), value.clone())
    };
    let (key, before) = of_part(&yard.records.now);
    // On one side Ada finishes hers and begins another, on the other Bo does.
    let mut sides = Vec::new();
    for i in 0..2 {
        let mut side = Yard::printers(&["Ada", "Bo"]);
        side.records.now = yard.records.now.clone();
        side.records.count = 100;
        // The one that is there is the one it was.
        std::mem::swap(&mut side.devices[i], &mut yard.devices[i]);
        side.getting[i] = None;
        side.introduce(i);
        side.up[1 - i] = false;
        side.others = 2;
        side.until(400, "it is done", |y| matches!(y.work(i), Work::Done(..)));
        side.shop(i).clear(0, true);
        side.until(60, "the next", |y| y.is_making(i));
        sides.push(of_part(&side.records.now).1);
        std::mem::swap(&mut side.devices[i], &mut yard.devices[i]);
    }
    assert!(sides[0] != before && sides[1] != before && sides[0] != sides[1]);
    let one = merge(&key, Some(&sides[0]), Some(&sides[1])).unwrap();
    let again = merge(&key, Some(&one), Some(&sides[1])).unwrap();
    assert_eq!(one, again);
    assert_eq!(merge(&key, Some(&one), None), None);
    // With that, both know it all: two are made, and two are being made.
    yard.records.now.insert(key, ((9, 1), one));
    yard.records.told = vec![yard.records.now.clone(); 2];
    for i in 0..2 {
        yard.records.standing[i] = None;
        yard.introduce(i);
        for (key, (version, value)) in yard.records.now.clone() {
            yard.shop(i).record(&key, Some((&value, version)));
        }
    }
    yard.run(5);
    for i in 0..2 {
        let part = &yard.first(i).parts[0];
        assert_eq!((part.made, part.making), (2, 2), "{i}");
    }
}

#[test]
fn material_wishes_and_files_for_one_printer_hold_across_devices() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.devices[1].load(0, "PETG", "#ff0000");
    yard.run(6);
    let petg = yard.devices[0].file("petg", &gcode("PETG", 0.2, 30));
    let abs = yard.devices[0].file("abs", &gcode("ABS", 0.2, 30));
    let mut mine = part("mine", 1, &[petg]);
    mine.wish = Wish {
        station: Some(Which {
            device: id(1),
            i: 0,
        }),
        ..Wish::default()
    };
    let parts = vec![mine, part("hot", 1, &[abs])];
    yard.shop(0).add(package("Two", 1, parts)).unwrap();
    yard.until(60, "Bo has the one that suits it", |y| y.is_making(1));
    yard.run(20);
    // One of them asks for the other material, and not both.
    let wants: Vec<_> = (0..2)
        .map(|i| yard.shop(i).stations[0].wants.clone())
        .collect();
    assert!(
        wants[0]
            .as_ref()
            .is_some_and(|want| want.material.kind == "ABS")
            && wants[1].is_none()
    );
    let first = yard.shop(0).queue.packages[0].parts[0].clone();
    assert_eq!(
        yard.shop(0).best_fit(&first),
        Fit::Ready,
        "with Bo's in mind"
    );
    // Once Bo is free it is Bo's, if Bo has it on.
    yard.until(400, "it is done", |y| matches!(y.work(1), Work::Done(..)));
    yard.shop(1).clear(0, true);
    yard.devices[1].load(0, "ABS", "");
    yard.until(60, "Bo makes the other", |y| y.is_making(1));
    yard.run(6);
    assert!(yard.shop(0).stations[0].wants.is_none());

    // A file sliced for Ada alone is not for Bo.
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.run(6);
    let text = gcode("PLA", 0.2, 30);
    let only = Some(vec![Which::here(0)]);
    let file = yard
        .shop(0)
        .begin_file("own", text.len() as u32, only)
        .unwrap();
    yard.shop(0).piece(file, 0, text.as_bytes()).unwrap();
    yard.shop(0).end_file(file).unwrap();
    let parts = vec![part("own", 2, &[file])];
    yard.shop(0).add(package("Own", 1, parts)).unwrap();
    yard.run(30);
    assert!(yard.is_making(0) && yard.work(1) == Work::Clear);
}

#[test]
fn a_print_goes_to_the_printer_with_enough_on_its_roll() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    let roll = |yard: &mut Yard, i: usize, left: f32| {
        let material = Material {
            kind: "PLA".into(),
            colour: "#ffffff".into(),
            finish: String::new(),
        };
        let new = NewRoll {
            left: Some(left),
            ..NewRoll::default()
        };
        let roll = yard.shop(i).add_roll(material, new);
        assert!(yard.shop(i).is_loaded(0, 0, Some(roll)));
        roll
    };
    roll(&mut yard, 0, END + 1.0);
    let full = roll(&mut yard, 1, 100_000.0);
    yard.run(6);
    // It takes 4 mm.
    let ring = yard.devices[0].file("ring", &gcode("PLA", 0.2, 30));
    let parts = vec![part("ring", 2, &[ring])];
    yard.shop(0).add(package("Rings", 1, parts)).unwrap();
    yard.until(60, "Bo makes it", |y| y.is_making(1));
    yard.run(20);
    // Bo can make the other as well, so nobody has to do anything.
    assert_eq!(yard.work(0), Work::Clear);
    assert!(yard.shop(0).stations[0].wants.is_none());
    // Once Bo's will not do either, one of them asks for another roll.
    yard.shop(1).set_left(full, Some(END));
    yard.until(400, "it is done", |y| matches!(y.work(1), Work::Done(..)));
    yard.shop(1).clear(0, true);
    yard.run(20);
    let asks = |yard: &mut Yard, i: usize| yard.shop(i).stations[0].wants.is_some();
    assert!(asks(&mut yard, 0) != asks(&mut yard, 1));
}

#[test]
fn the_app_reaches_every_device_through_one() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.lose = 5;
    yard.run(8);
    let through = |what: What| {
        What::PassOn(w::PassOn {
            device: id(1).into(),
            group: None,
            request: w::Request { what: Some(what) }.to_bytes(),
        })
    };
    let there = |yard: &mut Yard, what: What| -> Said {
        let what = through(what);
        let ticket = yard.devices[0].with(|shop, drives| ask(shop, drives, what));
        let Said::Number(number) = ticket else {
            panic!("{ticket:?}");
        };
        for _ in 0..2000 {
            yard.step();
            let again = What::AnswerOf(w::Ticket { number });
            match yard.devices[0].with(|shop, drives| ask(shop, drives, again)) {
                Said::Refused(why) if why == "not yet" => {}
                Said::PassedOn(answer) => {
                    let answer = w::Answer::decode(&answer[..]).unwrap();
                    return answer.what.unwrap();
                }
                other => panic!("{other:?}"),
            }
        }
        panic!("no answer");
    };
    let Said::Json(text) = there(&mut yard, What::Look) else {
        panic!("it is JSON");
    };
    assert!(text.contains("\"name\":\"Bo\""), "{text}");
    assert!(text.contains(&format!("\"id\":\"{}\",\"up\":true", "a0".repeat(8))));

    // A nudge of 10 mm is one of 10 mm, however often it is asked for.
    yard.lose = 2;
    let before = yard.devices[1].rigs[0].0.controller.steps()[0];
    let nudge = w::CommandWhat::Nudge(w::OfMotor {
        motor: 0,
        by: 10.0,
        speed: 0.0,
    });
    assert_eq!(there(&mut yard, command(0, nudge)), DONE);
    yard.run(20);
    let went = yard.devices[1].rigs[0].0.controller.steps()[0] - before;
    let per_mm = motion_sim::machine::printer_profile()
        .engine
        .machine
        .steppers[0]
        .steps_per_mm;
    assert!((went as f32 / per_mm - 10.0).abs() < 0.1, "{went}");

    // What it says about itself comes too, while the app looks.
    yard.lose = 0;
    let mut heard = false;
    for _ in 0..200 {
        yard.step();
        yard.devices[1].with(|shop, drives| shop.event(drives));
        let event = yard.devices[0].with(|shop, drives| shop.event(drives));
        let from = format!("{{\"from\":\"{}\",\"rev\":", "a1".repeat(8));
        heard |= event.is_some_and(|event| event.starts_with(from.as_bytes()));
    }
    assert!(heard);

    // Not through a second one, and not to one that is away.
    let nothing = Said::NotUnderstood;
    assert_eq!(
        there(&mut yard, What::AnswerOf(w::Ticket { number: 0 })),
        nothing
    );
    assert_eq!(there(&mut yard, through(What::Look)), nothing);
    // Nor with what only the owner may do, whom the other one cannot tell.
    let offer = What::OfferSlicer(w::OfferSlicer {
        approved: true,
        ..Default::default()
    });
    assert_eq!(there(&mut yard, offer), refused("owner"));
    yard.cut(1, false);
    yard.run(20);
    let look = through(What::Look);
    let away = yard.devices[0].with(|shop, drives| ask(shop, drives, look));
    assert_eq!(away, refused("away"));
}

#[test]
fn a_home_without_room_or_card_does_no_harm() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    // Bo has no card, and little memory.
    let mut small = Works::with_files(
        vec![printer("Bo", 250.0, 80)],
        Store::Memory(Memory::new(20_000)),
    );
    small.load(0, "PLA", "#ffffff");
    small.shop.clear(0, true);
    yard.devices[1] = small;
    yard.introduce(1);
    yard.shop(0).stations[0].resting = true;
    yard.run(6);
    let big = yard.devices[0].file("big", &long(30));
    let little = yard.devices[0].file("little", &gcode("PLA", 0.2, 30));
    for (name, file) in [("big", big), ("little", little)] {
        let parts = vec![part(name, 1, &[file])];
        yard.shop(0).add(package(name, 1, parts)).unwrap();
    }
    yard.run(30);
    let open: Vec<u16> = yard
        .shop(0)
        .queue
        .packages
        .iter()
        .map(|p| p.parts[0].making)
        .collect();
    assert_eq!(open[0], 0, "given back");
    // Ada's card is pulled out: there is nothing to be had from her.
    yard.devices[0].card.clone().unwrap().0.borrow_mut().2 = false;
    yard.run(90);
    assert_eq!(yard.shop(0).stations.len(), 1);
    assert!(!yard.is_making(1));
    let _ = Keeps::Lost;
}

/// What one device says to another, the other way round.
fn told(yard: &mut Yard, i: usize, packet: &w::Packet) {
    let (now, packet) = (yard.now, packet.to_bytes());
    yard.devices[i].with(|shop, drives| shop.hear(now, id(1 - i), &packet, drives));
}

#[test]
fn a_printer_whose_software_is_too_new_is_said_to_be() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.run(8);
    let around = |yard: &mut Yard| {
        let all = yard.devices[0].with(look);
        let at = all.find("\"others\":").unwrap();
        all[at..all.find("\"most\"").unwrap()].to_string()
    };
    assert!(around(&mut yard).contains("\"up\":true"));
    // It has been brought up to date, to a version that has dropped the one from here.
    yard.up[1] = false;
    let hello = |lowest, highest| w::Packet {
        wants: 0,
        what: Some(w::PacketWhat::Hello(w::Hello {
            lowest,
            highest,
            name: "Bo".into(),
            revision: 9,
            ..Default::default()
        })),
    };
    told(&mut yard, 0, &hello(6, 7));
    let says = around(&mut yard);
    assert!(says.contains("\"up\":false") && says.contains("\"apart\":\"newer\""));
    assert!(says.contains("\"names\":[\"Bo\"]"), "{says}");
    // Nothing that it says is taken for something else.
    let event = w::PacketWhat::Event("{\"rev\":1}".into());
    told(
        &mut yard,
        0,
        &w::Packet {
            what: Some(event),
            wants: 0,
        },
    );
    let heard = yard.devices[0].with(|shop, drives| shop.event(drives));
    assert!(heard.is_none_or(|event| !event.starts_with(b"{\"from\"")));
    // One that has only added to it is understood.
    told(&mut yard, 0, &hello(1, 5));
    let says = around(&mut yard);
    assert!(
        says.contains("\"up\":true") && !says.contains("apart"),
        "{says}"
    );
    // What makes no sense changes nothing.
    let now = yard.now;
    for packet in [&[][..], &[3, 1, 2], &[0x1a, 200], &[0x7a, 1, 0]] {
        yard.devices[0].with(|shop, drives| shop.hear(now, id(1), packet, drives));
    }
    assert_eq!(around(&mut yard), says);
}

#[test]
fn what_a_newer_printer_has_said_of_a_part_stays_when_an_older_one_makes_it() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.shop(0).stations[0].resting = true;
    yard.shop(1).stations[0].resting = true;
    yard.run(6);
    let file = yard.devices[0].file("vase", &gcode("PLA", 0.2, 30));
    let parts = vec![part("vase", 2, &[file])];
    yard.shop(0).add(package("Vase", 1, parts)).unwrap();
    yard.run(20);
    // So that there is a record of the part too.
    assert_eq!(about(&mut yard, 0, OfPart::Copies(4)), DONE);
    yard.run(20);
    // Newer devices have put something into every record, by a number not used yet.
    let new = [0xfa, 0x01, 3, b'n', b'e', b'w'];
    for (_, value) in yard.records.now.values_mut() {
        value.extend_from_slice(&new);
    }
    for i in 0..2 {
        yard.records.told[i] = yard.records.now.clone();
        yard.restart(i);
        yard.shop(i).clear(0, true);
    }
    yard.run(8);
    assert_eq!(
        about(&mut yard, 0, OfPart::Copies(3)),
        DONE,
        "it is understood"
    );
    yard.run(20);
    yard.shop(1).stations[0].resting = false;
    yard.until(200, "Bo makes one", |y| y.is_making(1));
    let records = &yard.records.now;
    assert!(records.len() >= 2);
    for (key, (_, value)) in records {
        assert!(value.ends_with(&new), "{key:?} has lost it: {value:?}");
    }
}

#[test]
fn a_time_lapse_outlives_the_printer_that_took_it() {
    let lapses = |yard: &mut Yard, i: usize| {
        yard.devices[i].with(|shop, drives| match ask(shop, drives, What::Lapses) {
            Said::Json(json) => json,
            other => panic!("{other:?}"),
        })
    };
    let mut yard = Yard::printers(&["Ada", "Bo", "Cy"]);
    yard.run(6);
    for works in &mut yard.devices[1..] {
        works.shop.stations[0].resting = true;
    }
    yard.shop(0).camera = Some(CAMERA);
    yard.shop(0).stations[0].films = true;
    let file = yard.devices[0].file("tower", &layers(30));
    let parts = vec![part("tower", 1, &[file])];
    yard.shop(0).add(package("Tower", 1, parts)).unwrap();
    for _ in 0..200_000 {
        yard.step();
        yard.devices[0].film(20_000);
        if matches!(yard.work(0), Work::Done(..)) {
            break;
        }
    }
    yard.run(60);
    let told = lapses(&mut yard, 0);
    assert!(told.contains("\"here\":true"), "{told}");
    // All know of it, and can say what to keep copies of.
    let told = lapses(&mut yard, 1);
    assert!(
        told.contains("\"machine\":\"Ada\"") && told.contains("\"here\":false"),
        "{told}"
    );
    let own: Vec<Shared> = yard.shop(0).own_files().copied().collect();
    for i in [1, 2] {
        let theirs: Vec<Shared> = yard.shop(i).own_files().copied().collect();
        assert!(own.iter().all(|file| theirs.contains(file)));
    }
    // Somebody looks at it on another printer, which fetches it.
    let id = |json: &str| -> u32 {
        let (_, rest) = json.split_once("\"id\":").unwrap();
        rest.split(',').next().unwrap().parse().unwrap()
    };
    let fetch = What::FetchLapse(id(&told));
    yard.devices[1].with(|shop, drives| assert_eq!(ask(shop, drives, fetch), DONE));
    yard.run(10);
    let told = lapses(&mut yard, 1);
    assert!(told.contains("\"here\":true"), "{told}");
    let read = w::ReadFile {
        file: id(&told),
        at: 0,
    };
    let piece = yard.devices[1].with(|shop, drives| ask(shop, drives, What::ReadFile(read)));
    assert!(matches!(piece, Said::Piece(piece) if piece.data.starts_with(b"HSFILM1\n")));
    // Ada is gone for good. The third gets it from the second, even after a power cut.
    yard.cut(0, false);
    yard.run(5);
    yard.restart(1);
    yard.restart(2);
    yard.run(70);
    let told = lapses(&mut yard, 2);
    let fetch = What::FetchLapse(id(&told));
    yard.devices[2].with(|shop, drives| assert_eq!(ask(shop, drives, fetch), DONE));
    yard.run(20);
    assert!(lapses(&mut yard, 2).contains("\"here\":true"));
    // Nobody but a person says that the lot can go.
    let forget = || What::ForgetLapsesOf(id_of(0).to_vec());
    yard.devices[1].with(|shop, drives| assert_eq!(ask(shop, drives, forget()), DONE));
    yard.run(70);
    for i in [1, 2] {
        assert_eq!(lapses(&mut yard, i), "[]");
        assert!(
            !yard.devices[i]
                .card
                .as_ref()
                .unwrap()
                .ids()
                .contains(&id(&told))
        );
    }
}

fn id_of(i: usize) -> Member {
    id(i)
}

/// Which copy of the package each printer makes something for.
fn sets(yard: &Yard) -> Vec<u16> {
    let work = (0..yard.devices.len()).filter_map(|i| yard.work(i).job());
    let mut sets: Vec<u16> = work.map(|job| job.set).collect();
    sets.sort_unstable();
    sets
}

#[test]
fn everybody_knows_which_lamp_each_print_is_for() {
    let mut yard = Yard::printers(&["Ada", "Bo", "Cy"]);
    yard.run(6);
    let arm = yard.devices[0].file("arm", &gcode("PLA", 0.2, 30));
    let begin = What::BeginFile(w::BeginFile {
        name: "lamp.assembly".into(),
        len: 5000,
        only: Vec::new(),
        book: true,
    });
    let Said::Number(book) = yard.devices[0].with(|shop, drives| ask(shop, drives, begin)) else {
        panic!("it is not taken");
    };
    // It is no G-code, whatever is in it.
    let bytes = "G1 X900 E5\n".repeat(500).into_bytes();
    yard.shop(0).piece(book, 0, &bytes[..5000]).unwrap();
    assert_eq!(yard.shop(0).end_file(book).unwrap().needs.max[0], 0.0);
    let mut lamp = package("Lamp", 3, vec![part("Arm", 2, &[arm])]);
    lamp.parts[0].pieces = vec![hs_shop::Piece {
        part: "arm".into(),
        count: 4,
    }];
    lamp.book = Some(book);
    yard.shop(0).add(lamp).unwrap();
    yard.until(60, "all are at work", |y| (0..3).all(|i| y.is_making(i)));
    // Two for the first lamp, and one for the second.
    assert_eq!(sets(&yard), [0, 0, 1]);
    yard.run(6);
    for i in 0..3 {
        let part = &yard.first(i).parts[0];
        let mut taking = part.taking.clone();
        taking.sort_unstable();
        assert_eq!((taking, &*part.pieces[0].part), (vec![0, 0, 1], "arm"));
    }
    // The next two are for the second and the third.
    yard.until(300, "all are done", |y| {
        (0..3).all(|i| matches!(y.work(i), Work::Done(..)))
    });
    let of_first = (0..3).find(|i| yard.work(*i).job().unwrap().set == 0);
    (0..3).for_each(|i| assert!(yard.shop(i).clear(0, true)));
    yard.until(60, "they go on", |y| (0..3).all(|i| y.is_making(i)));
    assert_eq!(sets(&yard), [1, 2, 2]);
    yard.run(6);
    for i in 0..3 {
        let lamp = yard.first(i);
        assert_eq!((lamp.whole(), &lamp.parts[0].sets[..]), (1, &[2, 1][..]));
    }
    // One of the first lamp's breaks: the next one is for that.
    assert_eq!(about(&mut yard, 1, OfPart::OneMoreFor(0)), DONE);
    assert_eq!(
        about(&mut yard, 1, OfPart::OneMoreFor(2)),
        DONE,
        "it has none"
    );
    yard.run(6);
    assert_eq!(yard.first(2).parts[0].sets, [1, 1]);
    // One printer loses its power, and what it made is spoilt.
    yard.restart(2);
    yard.run(6);
    assert!(yard.shop(2).clear(0, false));
    assert_eq!(about(&mut yard, 2, OfPart::GoOn), DONE);
    yard.tend(4000, |y| (0..3).all(|i| y.first(i).is_made()));
    yard.run(20);
    for i in 0..3 {
        let part = &yard.first(i).parts[0];
        assert_eq!((part.made, &part.sets[..]), (6, &[2, 2, 2][..]), "{i}");
    }
    assert!(of_first.is_some());

    // Its instructions come from whoever has them.
    let id = yard.first(2).book.unwrap();
    let here = |y: &Yard| y.devices[2].shop.queue.file(id).unwrap().here;
    assert!(!here(&yard));
    let fetch = What::FetchFile(id);
    assert_eq!(
        yard.devices[2].with(|shop, drives| ask(shop, drives, fetch)),
        DONE
    );
    yard.until(30, "they are here", here);
}

#[test]
fn halves_that_went_on_apart_agree_on_what_each_has_made_for_which() {
    let record = |device: u8, made: &[u32], bad: &[u32]| {
        let device = vec![device; 8];
        let count = w::Count {
            device: device.clone(),
            made: made.iter().sum(),
            bad: bad.iter().sum(),
        };
        let placed = w::MadeFor {
            device,
            made: made.into(),
            bad: bad.into(),
        };
        w::Tally {
            copies: 2,
            counts: vec![count],
            placed: vec![placed],
            ..w::Tally::default()
        }
    };
    let key = [&b"q"[..], &[1; 8], &7u32.to_be_bytes(), &[0, 0]].concat();
    let (mut ours, theirs) = (record(1, &[2, 1], &[]), record(2, &[0, 1, 2], &[0, 0, 1]));
    ours.placed.push(record(2, &[0, 1], &[]).placed.remove(0));
    ours.counts.push(record(2, &[0, 1], &[]).counts.remove(0));
    let one = merge(&key, Some(&ours.to_bytes()), Some(&theirs.to_bytes())).unwrap();
    let merged = w::Tally::decode(&one).unwrap();
    let of = |device: u8| {
        let mut placed = merged.placed.iter();
        placed.find(|p| p.device == [device; 8]).unwrap().clone()
    };
    assert_eq!(of(1).made, [2, 1]);
    assert_eq!((of(2).made, of(2).bad), (vec![0, 1, 2], vec![0, 0, 1]));
    assert_eq!(
        merge(&key, Some(&one), Some(&theirs.to_bytes())).unwrap(),
        one
    );
}

/// Two printers whose admin has said that members may do what they usually may, and helpers
/// only add things; asked for through the first of them.
#[test]
fn members_do_what_their_role_says_on_every_printer() {
    use hs_access::make::{Somebody, Told, access};
    use hs_access::{Here, People, Who};
    use hs_proto::access::For;

    let one = |n: u8, name| Somebody {
        seed: [n; 32],
        identity: [n; 32],
        name,
    };
    let (ann, sam, kid) = (one(1, "Ann"), one(2, "Sam"), one(3, "Kid"));
    let key = hs_card::FleetKey::from_seed(&ann.seed).public();
    let usual: Vec<&str> = hs_shop::PERMISSIONS
        .iter()
        .filter(|(_, _, usual)| *usual)
        .map(|(what, ..)| *what)
        .collect();
    assert_eq!(
        usual,
        [
            "printer.look",
            "printer.add",
            "printer.queue",
            "printer.run"
        ]
    );
    let paper = access(
        &Told {
            fleet: key.id().0,
            serial: 1,
            roles: &[
                (1, For::PEOPLE, &usual),
                (2, For::PEOPLE, &["printer.look", "printer.add"]),
            ],
            people: &[(ann, 0, &[]), (sam, 1, &[]), (kid, 2, &[])],
            ..Told::default()
        },
        &ann,
    );
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    let mut papers = Vec::new();
    for i in 0..2 {
        let here = Here {
            device: id(i),
            cell: 5,
        };
        let mut people = People::new(&key, here, 8);
        people.take(&paper).unwrap();
        yard.shop(i).set_people(Some(&people));
        papers.push(people);
    }
    yard.run(8);
    let asked = |yard: &mut Yard, who: &Somebody, what: What| -> Said {
        let asker = papers[0].asker(papers[0].admits(&who.identity, None).unwrap(), None);
        let (asker, what) = (asker.unwrap(), w::Request { what: Some(what) });
        let answer = yard.devices[0]
            .with(|shop, drives| shop.request_from(&asker, &what.to_bytes(), drives));
        w::Answer::decode(&answer).unwrap().what.unwrap()
    };
    // Asked of Bo, through Ada.
    let there = |yard: &mut Yard, who: &Somebody, what: What| -> Said {
        let on = What::PassOn(w::PassOn {
            device: id(1).into(),
            group: None,
            request: w::Request { what: Some(what) }.to_bytes(),
        });
        let Said::Number(number) = asked(yard, who, on) else {
            panic!("it is passed on");
        };
        for _ in 0..2000 {
            yard.step();
            match asked(yard, who, What::AnswerOf(w::Ticket { number })) {
                Said::Refused(why) if why == "not yet" => {}
                Said::PassedOn(answer) => return w::Answer::decode(&answer).unwrap().what.unwrap(),
                other => panic!("{other:?}"),
            }
        }
        panic!("no answer");
    };
    let refused = Said::Refused("may not".into());
    let part = |what| {
        What::ChangePart(w::ChangePart {
            package: 1,
            part: 1,
            what: Some(what),
        })
    };
    let rest = || {
        What::Filament(w::Filament {
            machine: 0,
            what: Some(w::FilamentWhat::Resting(true)),
        })
    };
    type Ask<'a> = &'a dyn Fn(&mut Yard, &Somebody, What) -> Said;
    for ask in [&asked as Ask<'_>, &there] {
        // Work is only taken back, or said not to be made, by an admin.
        for what in [OfPart::TakeBack, OfPart::NotBeingMade] {
            assert_eq!(ask(&mut yard, &sam, part(what.clone())), refused);
            assert_ne!(ask(&mut yard, &ann, part(what)), refused);
        }
        assert_ne!(ask(&mut yard, &sam, part(OfPart::GoOn)), refused);
        assert_eq!(ask(&mut yard, &kid, part(OfPart::GoOn)), refused);
        assert_eq!(ask(&mut yard, &kid, rest()), refused);
        assert_eq!(
            ask(&mut yard, &sam, What::TakeAway(w::OfMachine { machine: 9 })),
            refused
        );
        // Whoever sees that something goes wrong can stop it.
        assert_ne!(
            ask(&mut yard, &kid, command(0, w::CommandWhat::Stop)),
            refused
        );
        // The app is told what not to offer, and an admin that they may everything.
        let may = |said: Said| match said {
            Said::Json(json) => json.split_once("\"may\":[").map(|(_, may)| {
                let (may, _) = may.split_once(']').unwrap();
                may.to_string()
            }),
            other => panic!("{other:?}"),
        };
        let kids = may(ask(&mut yard, &kid, What::Look));
        assert_eq!(kids.unwrap(), "\"printer.look\",\"printer.add\"");
        assert_eq!(may(ask(&mut yard, &ann, What::Look)), None);
    }
    assert_ne!(there(&mut yard, &sam, rest()), refused);

    // One that Bo has not heard of may nothing there, whatever Ada says.
    let mut fewer = People::new(&key, papers[1].here(), 8);
    let told = Told {
        fleet: key.id().0,
        serial: 2,
        people: &[(ann, 0, &[])],
        ..Told::default()
    };
    fewer.take(&access(&told, &ann)).unwrap();
    yard.shop(1).set_people(Some(&fewer));
    assert_eq!(there(&mut yard, &sam, What::Look), refused);
    assert_eq!(
        papers[0].admits(&sam.identity, None),
        Some(Who::Person(sam.identity))
    );
}

/// Whoever may watch one thing sees how that stands, on whichever printer makes it, and
/// nothing of what else there is.
#[test]
fn a_guest_watches_one_print_and_learns_of_no_other() {
    use hs_access::make::{Somebody, Told, access, pass};
    use hs_access::{Here, Pass, People, Sort};
    use hs_proto::Repeated;
    use hs_proto::access::{Grant, Place};

    let one = |n: u8, name| Somebody {
        seed: [n; 32],
        identity: [n; 32],
        name,
    };
    let (ann, guest) = (one(1, "Ann"), one(9, "Vase"));
    let key = hs_card::FleetKey::from_seed(&ann.seed).public();
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.run(8);
    let long = layers(300);
    for name in ["ring", "vase"] {
        let file = yard.devices[0].file(name, &long);
        let parts = vec![part(name, 1, &[file])];
        yard.shop(0).add(package(name, 1, parts)).unwrap();
    }
    yard.until(120, "both print", |y| y.is_making(0) && y.is_making(1));
    yard.run(20);
    let told = Told {
        fleet: key.id().0,
        serial: 1,
        people: &[(ann, 0, &[])],
        ..Told::default()
    };
    let paper = access(&told, &ann);
    let look = |yard: &mut Yard, i: usize, thing: &[u8], what: What| -> Said {
        let here = Here {
            device: id(i),
            cell: 5,
        };
        let mut people = People::new(&key, here, 8);
        people.take(&paper).unwrap();
        let grants = [Grant {
            what: "printer.look",
            under: &[],
        }];
        let place = [Place {
            device: &[],
            cell: 5,
        }];
        let given = Pass {
            id: &[1; 16],
            serial: 1,
            by: &ann.identity,
            name: "Vase",
            sort: Sort::GUEST,
            holder: &guest.identity,
            may: Repeated::Of(&grants),
            place: Repeated::Of(&place),
            thing,
            ..Pass::default()
        };
        people.take(&pass(key.id().0, given, &ann)).unwrap();
        let asker = people.asker(people.admits(&guest.identity, None).unwrap(), None);
        let request = w::Request { what: Some(what) }.to_bytes();
        let answer = yard.devices[i]
            .with(|shop, drives| shop.request_from(&asker.unwrap(), &request, drives));
        w::Answer::decode(&answer).unwrap().what.unwrap()
    };
    // As the app has it, which says it when it asks for a pass.
    let Said::Json(all) = yard.devices[0].with(|shop, drives| ask(shop, drives, What::Look)) else {
        panic!("it is JSON");
    };
    let known = yard.shop(0).can_repeat();
    let (_, vase) = known.iter().find(|(name, _)| name == "vase").unwrap();
    let vase = String::from_utf8(vase.clone()).unwrap();
    assert!(all.contains(&format!("\"key\":\"{vase}\"")));
    let mut shown = 0;
    for i in 0..2 {
        let Said::Json(json) = look(&mut yard, i, vase.as_bytes(), What::Look) else {
            panic!("it is JSON");
        };
        assert!(
            json.contains("\"name\":\"vase\"") && !json.contains("ring"),
            "{json}"
        );
        shown += json.matches("\"goes\":true").count();
        // Another one is not even known to be there, nor is one that there never was.
        let Said::Json(none) = look(&mut yard, i, b"00-0000000009", What::Look) else {
            panic!("it is JSON");
        };
        assert_eq!(none, "{\"guest\":true}");
    }
    assert_eq!(shown, 1, "one of them makes it");
    let on = What::PassOn(w::PassOn {
        device: id(1).into(),
        group: None,
        request: w::Request {
            what: Some(What::Look),
        }
        .to_bytes(),
    });
    let refused = Said::Refused("may not".into());
    for what in [
        on,
        What::AnswerOf(w::Ticket { number: 1 }),
        What::Lapses,
        What::Rolls,
        command(0, w::CommandWhat::Stop),
    ] {
        assert_eq!(look(&mut yard, 0, vase.as_bytes(), what), refused);
    }

    // Others hear that something is done, once, and one more can be made of it.
    yard.until(2000, "they are done", |y| {
        (0..2).all(|i| matches!(y.work(i), Work::Done(..)))
    });
    for i in 0..2 {
        assert_eq!(yard.shop(i).happened(), Some("printer.done"));
        assert_eq!(yard.shop(i).happened(), None);
    }
    let again = yard.shop(0).can_repeat();
    let (_, with) = again.iter().find(|(name, _)| name == "vase").unwrap();
    assert_eq!(*with, vase.as_bytes());
    assert!(yard.shop(0).again(with) && !yard.shop(0).again(b"gone"));
    yard.run(20);
    let packages = &yard.shop(0).queue.packages;
    let copies = packages.iter().find(|p| p.name == "vase").unwrap().copies;
    assert_eq!(copies, 2);
}
