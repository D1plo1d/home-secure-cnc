// SPDX-License-Identifier: AGPL-3.0-or-later

//! Several devices that share a queue, over a network that loses packets.

use hs_cnc::Ended;
use hs_shop::{Fit, Keeps, Member, Memory, Shared, Shop, Store, Which, Wish, Work};

mod works;
use works::*;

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
            self.bring(i);
            while let Some((to, packet)) = self.devices[i].shop.say(self.now) {
                assert!(packet.len() <= 1100, "{} bytes", packet.len());
                self.sent[i] += 1;
                self.dice = self
                    .dice
                    .wrapping_mul(1_664_525)
                    .wrapping_add(1_013_904_223);
                let lost = self.lose > 0 && (self.dice >> 8).is_multiple_of(self.lose);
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

    /// Switches a device off and on again, with what it kept.
    fn restart(&mut self, i: usize) {
        let kept = self.devices[i].shop.to_bytes();
        let card = self.devices[i].card.clone().unwrap().restart();
        let config = self.devices[i].shop.stations[0].config.clone();
        let mut works = Works::with_files(vec![config], Store::Card(card.clone()));
        works.card = Some(card);
        assert!(works.shop.restore_bytes(&kept));
        self.devices[i] = works;
        self.introduce(i);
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
    assert_eq!(yard.shop(0).queue.packages[0].parts[0].making, 3);
    yard.tend(4000, |y| y.devices[0].shop.queue.packages[0].is_made());
    yard.run(20);
    let part = yard.shop(0).queue.packages[0].parts[0].clone();
    assert_eq!((part.made, part.making), (6, 0), "six, and not one more");
    assert!((0..3).all(|i| yard.work(i) == Work::Clear));
    // The second of each was made from the copy that was there: the file went over
    // once to each, but for what was lost.
    assert!(yard.sent[0] < 3 * 2 * text.len() / 1000 + 4000);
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
    let mut request = vec![5];
    request.extend_from_slice(&ids[3].to_be_bytes());
    request.extend_from_slice(&[2, 0, 0]);
    let done = yard.devices[1].with(|shop, drives| shop.request(&request, drives));
    assert_eq!(done, [0]);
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
    let part = &yard.shop(0).queue.packages[0].parts[0];
    assert_eq!((part.made, part.making), (1, 0));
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
    let ids = {
        let package = &yard.shop(0).queue.packages[0];
        (package.id, package.parts[0].id)
    };
    let mut give_up = vec![6];
    give_up.extend_from_slice(&ids.0.to_be_bytes());
    give_up.extend_from_slice(&ids.1.to_be_bytes());
    give_up.push(4);
    let ask =
        |yard: &mut Yard| yard.devices[0].with(|shop, drives| shop.request(&give_up, drives))[0];
    assert_eq!(ask(&mut yard), 2, "not while it is there");
    yard.cut(1, false);
    yard.run(20);
    assert_eq!(ask(&mut yard), 0);
    yard.shop(0).stations[0].resting = false;
    yard.until(60, "Ada makes it", |y| y.is_making(0));
    // What the other says about it later changes nothing.
    yard.until(400, "it is done", |y| matches!(y.work(1), Work::Done(..)));
    yard.shop(1).clear(0, true);
    yard.cut(1, true);
    yard.run(20);
    let part = &yard.shop(0).queue.packages[0].parts[0];
    assert_eq!(part.made, 0);
}

#[test]
fn what_is_lost_in_a_power_cut_is_made_again() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.shop(0).stations[0].resting = true;
    yard.run(6);
    let file = yard.devices[0].file("vase", &long(30));
    let parts = vec![part("vase", 1, &[file])];
    // Bo's power goes in the middle of the copy, and it had not kept anything.
    let before = yard.shop(1).to_bytes();
    yard.shop(0).add(package("Vase", 1, parts)).unwrap();
    yard.until(60, "Bo fetches it", |y| {
        matches!(y.work(1), Work::Fetching(_))
    });
    yard.restart(1);
    assert!(yard.shop(1).restore_bytes(&before));
    assert_eq!(yard.shop(0).queue.packages[0].parts[0].making, 1);
    yard.until(60, "Ada has heard", |y| {
        y.devices[0].shop.queue.packages[0].parts[0].making == 0
    });
    yard.shop(1).clear(0, true);
    yard.until(60, "Bo makes it after all", |y| y.is_making(1));

    // A home that goes away in the middle of the copy: it is given back, and
    // the printer does something else.
    let mut yard = Yard::printers(&["Ada", "Bo"]);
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
    assert_eq!(yard.shop(0).queue.packages[0].parts[0].making, 0);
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
    assert!(wants[0].as_ref().is_some_and(|(_, m)| m.kind == "ABS") && wants[1].is_none());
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
fn the_app_reaches_every_device_through_one() {
    let mut yard = Yard::printers(&["Ada", "Bo"]);
    yard.lose = 5;
    yard.run(8);
    let ask = |yard: &mut Yard, request: &[u8]| -> Vec<u8> {
        let mut whole = vec![0x11];
        whole.extend_from_slice(&id(1));
        whole.extend_from_slice(request);
        let ticket = yard.devices[0].with(|shop, drives| shop.request(&whole, drives));
        assert_eq!(ticket[0], 0);
        for _ in 0..2000 {
            yard.step();
            let again = [&[0x12][..], &ticket[1..]].concat();
            let answer = yard.devices[0].with(|shop, drives| shop.request(&again, drives));
            if answer != b"\x02not yet" {
                return answer;
            }
        }
        panic!("no answer");
    };
    let all = ask(&mut yard, &[0]);
    let text = String::from_utf8(all[2..].to_vec()).unwrap();
    assert!(
        all[..2] == [0, 0] && text.contains("\"name\":\"Bo\""),
        "{text}"
    );
    assert!(text.contains(&format!("\"id\":\"{}\",\"up\":true", "a0".repeat(8))));

    // A nudge of 10 mm is one of 10 mm, however often it is asked for.
    yard.lose = 2;
    let before = yard.devices[1].rigs[0].0.controller.steps()[0];
    let nudge = [&[8, 0, 14, 0][..], &10f32.to_be_bytes()].concat();
    assert_eq!(ask(&mut yard, &nudge), [0, 0]);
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
    let answer = ask(&mut yard, &[0x12, 0, 0, 0, 0]);
    assert_ne!(answer[0], 0);
    yard.cut(1, false);
    yard.run(20);
    let mut whole = vec![0x11];
    whole.extend_from_slice(&id(1));
    whole.push(0);
    let away = yard.devices[0].with(|shop, drives| shop.request(&whole, drives));
    assert_eq!(away, b"\x02away");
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
