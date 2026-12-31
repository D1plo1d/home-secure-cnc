// SPDX-License-Identifier: AGPL-3.0-or-later

//! What sensors have measured, sample by sample, until somebody fetches it.

mod works;

use hs_cnc::{ANGLE_TAPE, Shaken, Shaking, Taped};
use hs_shop::{Files, Keeps, Memory, Shop, Store};
use hs_wire::{self as w, AnswerWhat as Said, RequestWhat as What};
use works::*;

/// Bytes in each of its files.
const REEL: usize = 256 << 10;

/// A printer with an accelerometer, and with a sensor that says how far a motor has turned.
fn measured(files: Store<Card>) -> Works {
    let ender = include_str!("../../hs-cnc/tests/ender3-v2.cfg");
    let settings = format!(
        "[mcu EBB]\nserial: usb\n\
         [adxl345 head]\ncs_pin: EBB:PB12\naxes_map: -x, z, y\n\
         [resonance_tester]\naccel_chip: adxl345 head\nprobe_points: 100, 100, 20\n\
         [angle x]\nsensor_type: tle5012b\ncs_pin: EBB:PB2\nstepper: stepper_x\n{ender}"
    );
    let mut works = Works::with_files(vec![printer("", 1.0, 1)], files.clone());
    works.shop = Shop::new(Vec::new(), files);
    works.shop.set_most_machines(1);
    let what = What::SetUp(w::SetUp {
        machine: None,
        name: "Ada".into(),
        model: String::new(),
        cura: String::new(),
        slicing: "{}".into(),
        settings,
        ..w::SetUp::default()
    });
    let said = works.with(|shop, drives| ask(shop, drives, what));
    assert_eq!(said, Said::Number(0));
    works
}

impl Works {
    fn say(&mut self, line: &str) {
        let what = Some(w::CommandWhat::Say(line.into()));
        let tell = What::Command(w::Command { machine: 0, what });
        let said = self.with(|shop, drives| ask(shop, drives, tell));
        assert!(!matches!(said, Said::Wrong(_)), "{said:?}");
        (0..20).for_each(|_| self.step());
    }

    /// So many samples of one of its sensors, 32 at a time, that say which they are.
    fn measure(&mut self, which: u8, count: u32) {
        for first in (0..count).step_by(32) {
            for n in first..count.min(first + 32) {
                let sample = Taped::Sample([n as i16, (n >> 16) as i16, -2]);
                self.rigs[0].4.push_back(Shaken::Tape(which, sample));
            }
            self.step();
        }
    }

    fn tape(&mut self, which: u8, taped: Taped) {
        self.rigs[0].4.push_back(Shaken::Tape(which, taped));
        self.step();
    }

    fn list(&mut self) -> String {
        match self.with(|shop, drives| ask(shop, drives, What::Recordings)) {
            Said::Json(json) => json,
            other => panic!("{other:?}"),
        }
    }

    /// Until all of it is written.
    fn rest(&mut self) -> String {
        for _ in 0..1000 {
            self.step();
            if !self.list().contains("\"ready\":false") {
                break;
            }
        }
        self.list()
    }

    /// All that is in the first of a list.
    fn read(&mut self, json: &str) -> Vec<u8> {
        let (_, files) = json.split_once("\"files\":[").unwrap();
        let (files, _) = files.split_once(']').unwrap();
        let mut all = Vec::new();
        for file in files.split(',').map(|id| id.parse().unwrap()) {
            for at in (0..REEL as u32).step_by(32 << 10) {
                let read = What::ReadFile(w::ReadFile { file, at });
                match self.with(|shop, drives| ask(shop, drives, read)) {
                    Said::Piece(piece) => all.extend(piece.data),
                    other => panic!("{other:?}"),
                }
            }
        }
        all.truncate(number(json, "len"));
        all
    }
}

/// The number after a name in JSON.
fn number(json: &str, name: &str) -> usize {
    let (_, rest) = json.split_once(&format!("\"{name}\":")).expect(name);
    let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap();
    rest[..end].parse().unwrap()
}

fn card(card: &Card) -> Store<Card> {
    Store::Card(card.clone())
}

#[test]
fn what_was_measured_can_be_fetched_until_the_restart() {
    let there = Card::new(100 << 20);
    let mut works = measured(card(&there));
    let before = there.ids().len();
    works.say("ACCELEROMETER_MEASURE CHIP=head");
    works.tape(0, Taped::Begins);
    works.measure(0, 50_000);
    assert!(works.list().contains("\"ready\":false"));
    works.tape(0, Taped::Skips(7));
    works.measure(0, 100);
    works.say("ACCELEROMETER_MEASURE CHIP=head NAME=one");
    works.tape(0, Taped::Ends(3200.5, 12_000_034));
    let json = works.rest();
    for part in [
        "\"name\":\"adxl345-head-one\",\"machine\":\"Ada\",\"of\":\"adxl345 head\",\"count\":50107",
        "\"cut\":false,\"ready\":true,\"hertz\":\"3200.5\",\"from\":\"12.000034\",\"map\":[0,\"-",
    ] {
        assert!(json.contains(part), "{part}: {json}");
    }
    let all = works.read(&json);
    let samples: Vec<[i16; 3]> = all
        .as_chunks::<6>()
        .0
        .iter()
        .map(|six| [0, 2, 4].map(|at| i16::from_le_bytes([six[at], six[at + 1]])))
        .collect();
    assert_eq!(samples.len(), 50_102);
    let is_right = |(n, sample): (usize, &[i16; 3])| *sample == [n as i16, (n >> 16) as i16, -2];
    assert!(samples[..50_000].iter().enumerate().all(is_right));
    assert_eq!(samples[50_000..50_002], [[i16::MIN; 3], [7, 0, 0]]);
    assert!(samples[50_002..].iter().enumerate().all(is_right));

    // One of an angle has two bytes for each. No board answers `ANGLE_MEASURE` here, which would give it a name.
    works.tape(ANGLE_TAPE, Taped::Begins);
    works.measure(ANGLE_TAPE, 1000);
    works.tape(ANGLE_TAPE, Taped::Ends(2500.0, 5));
    let json = works.rest();
    assert!(
        json.starts_with("[{\"id\":") && json.contains("\"name\":\"angle-x\""),
        "{json}"
    );
    assert_eq!(works.read(&json).len(), 2000);

    // What is deleted is gone from the card.
    let id = number(&json, "id") as u32;
    let forget =
        |works: &mut Works| works.with(|shop, drives| ask(shop, drives, What::ForgetRecording(id)));
    assert_eq!(forget(&mut works), DONE);
    assert_eq!(forget(&mut works), refused("gone"));
    assert_eq!(there.ids().len(), before + 2);
    // As with Klipper they are gone after a restart.
    let kept = works.shop.to_bytes();
    let mut shop = Shop::new(Vec::new(), Store::Card(there.restart()));
    shop.set_most_machines(1);
    assert!(shop.restore_bytes(&kept));
    assert_eq!(there.ids().len(), before);
}

#[test]
fn a_test_leaves_its_samples_if_there_is_a_card() {
    let test = |files: Store<Card>, line: &str| {
        let is_lasting = files.keeps() == Keeps::Lasting;
        let mut works = measured(files);
        works.say(line);
        works.tape(0, Taped::Begins);
        works.rigs[0].4.push_back(Shaken::Begins(Shaking {
            along: [0.0, 1.0, 0.0],
            axis: 1,
            chip: 0,
            finds: true,
            is_first: true,
            is_last: true,
            most: 100.0,
            smooth: 0.0,
            corner: 5.0,
            at: None,
            is_named: false,
            pass: None,
        }));
        works.measure(0, 5000);
        works.rigs[0].4.push_back(Shaken::Ends(3200.0));
        works.tape(0, Taped::Ends(3200.0, 0));
        (works.rest(), is_lasting)
    };
    let memory = || Store::Memory(Memory::new(4 << 20));
    let (json, is_lasting) = test(card(&Card::new(100 << 20)), "SHAPER_CALIBRATE NAME=a");
    assert!(
        is_lasting && json.contains("\"name\":\"raw_data_y_a\""),
        "{json}"
    );
    // In memory they would take the place of what is to be made, unless somebody wants them.
    let (json, is_lasting) = test(memory(), "SHAPER_CALIBRATE NAME=a");
    assert!(!is_lasting && json == "[]", "{json}");
    let line = "TEST_RESONANCES AXIS=Y OUTPUT=raw_data NAME=b";
    let (json, _) = test(memory(), line);
    assert!(json.contains("\"name\":\"raw_data_y_b\""), "{json}");
}

#[test]
fn a_recording_that_nobody_ends_fills_no_card() {
    let mut works = measured(Store::Memory(Memory::new(8 << 20)));
    let mut make = |name: &str, count: u32| {
        works.say("ACCELEROMETER_MEASURE");
        works.tape(0, Taped::Begins);
        works.measure(0, count);
        works.say(&format!("ACCELEROMETER_MEASURE NAME={name}"));
        works.tape(0, Taped::Ends(3200.0, 0));
        works.rest()
    };
    // The oldest goes for it, and then it is cut short.
    make("old", 1000);
    let json = make("long", 700_000);
    assert!(
        !json.contains("-old") && json.contains("\"cut\":true"),
        "{json}"
    );
    assert!(json.contains("\"ready\":true"), "{json}");
    assert_eq!(number(&json, "len"), 3 << 20);
    // One of a sensor that says nothing is none, and that is said.
    let json = make("none", 0);
    assert!(!json.contains("-none"), "{json}");
    // And there are never more than twenty.
    (0..25).for_each(|n| _ = make(&format!("n{n}"), 10));
    let json = works.list();
    assert_eq!(json.matches("\"id\"").count(), 12, "{json}");
}
