// SPDX-License-Identifier: AGPL-3.0-or-later

//! The power goes, and what was being printed can go on when a person says so.

use hs_cnc::{Command, Ended, Reason, Refusal, State};
use hs_shop::{Drive, Job, Shop, Store, Work};
use hs_wire::{self as w, AnswerWhat as Said, CommandWhat as Do, FilamentWhat as On, Message};
use hs_wire::{RequestWhat as What, State as Kept};
use motion_sim::machine::{Machine, printer_profile};

mod works;
use works::*;

/// Ten layers of a square: a minute or so.
fn tall() -> String {
    let mut job = gcode("PLA", 0.2, 60);
    for layer in 2..=10 {
        let z = 0.2 * f64::from(layer);
        job = job.replace(
            "G1 Z10\n",
            &format!(
                ";LAYER_CHANGE\nG1 Z{z:.1} F600\nG1 X60 E2 F1500\nG1 Y60 E2\nG1 X10 E2\nG1 Y10 E2\nG1 Z10\n"
            ),
        );
    }
    job
}

fn ada() -> Vec<hs_shop::StationConfig> {
    vec![printer("Ada", 250.0, 100)]
}

/// A printer in the middle of the second of two.
fn printing(card: &Card) -> (Works, u32) {
    printing_of(card, &tall())
}

fn printing_of(card: &Card, text: &str) -> (Works, u32) {
    let mut works = Works::with_files(ada(), Store::Card(card.clone()));
    works.load(0, "PLA", "#ffffff");
    works.shop.clear(0, true);
    let file = works.file("ring.gcode", text);
    let ring = package("Ring", 2, vec![part("ring", 1, &[file])]);
    works.shop.add(ring).unwrap();
    works.until(300, "the first is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(_, Ended::Done))
    });
    assert!(!works.shop.can_go_on(0));
    works.shop.clear(0, true);
    works.until(300, "the second is half done", |w| {
        w.rigs[0].status().laying == 5
    });
    for _ in 0..150 {
        works.step();
    }
    (works, file)
}

/// The same after a restart, with the head where it was left.
fn again(before: &Works, card: &Card, kept: &[u8]) -> Works {
    let mut works = Works::with_files(ada(), Store::Card(card.restart()));
    let [x, y, z, _] = before.rigs[0].0.position();
    works.rigs[0].0 = Machine::new(printer_profile(), [x, y, z]);
    works.rigs[0].0.fed = true;
    assert!(works.shop.restore_bytes(kept));
    works
}

fn ask(works: &mut Works, what: What) -> Said {
    let request = w::Request { what: Some(what) }.to_bytes();
    let answer = works.with(|shop, drives| shop.request(true, &request, drives));
    w::Answer::decode(&answer).unwrap().what.unwrap()
}

fn tell(works: &mut Works, what: Do) -> Said {
    ask(
        works,
        What::Command(w::Command {
            machine: 0,
            what: Some(what),
        }),
    )
}

fn look(works: &mut Works) -> String {
    match ask(works, What::Look) {
        Said::Json(json) => json,
        other => panic!("{other:?}"),
    }
}

const DONE: Said = Said::Done;

fn job_of(works: &Works) -> Job {
    works.shop.stations[0].work.job().unwrap()
}

#[test]
fn a_print_waits_for_a_person_and_goes_on() {
    let card = Card::new(1 << 24);
    let (mut works, file) = printing(&card);
    // Not everything has to be kept for this all the time.
    let revision = works.shop.revision();
    let kept = works.shop.to_bytes();
    let at = works.rigs[0].status().at;
    for _ in 0..300 {
        works.step();
    }
    assert_eq!(works.shop.revision(), revision);
    assert!(works.rigs[0].status().at > at);
    let last = works.rigs[0].status();

    let mut works = again(&works, &card, &kept);
    assert!(works.shop.can_go_on(0));
    let got = works.shop.got_to(0).unwrap() * last.len as f32;
    let at = last.at as f32;
    assert!((at - 200.0..=at).contains(&got), "{got} of {at}");
    let job = job_of(&works);
    assert_eq!(job.file, file);
    // Nothing happens by itself, for however long, and nothing that would do harm.
    let start = works.rigs[0].0.position();
    for _ in 0..2000 {
        works.step();
    }
    assert_eq!(works.rigs[0].0.position(), start);
    assert_eq!(works.rigs[0].status().heat_target, [0.0; 2]);
    assert!(look(&mut works).contains(r#""ended":"cancelled","goes":"#));
    for what in [
        Do::Home(7),
        Do::Level,
        Do::Resume,
        Do::Touches(0.1),
        Do::Extrude(w::Move {
            by: 5.0,
            speed: 1.0,
        }),
    ] {
        assert!(matches!(tell(&mut works, what), Said::Refused(_)));
    }
    let change = What::Filament(w::Filament {
        machine: 0,
        what: Some(On::Change(w::PutOn::default())),
    });
    assert!(matches!(ask(&mut works, change), Said::Refused(_)));

    // They have had a look.
    assert_eq!(tell(&mut works, Do::GoOn), DONE);
    assert_eq!(works.shop.stations[0].work, Work::Making(job));
    assert!(!works.shop.can_go_on(0) && works.shop.is_busy());
    assert!(matches!(tell(&mut works, Do::GoOn), Said::Refused(_)));
    let waits = |why| {
        move |w: &Works| {
            let status = w.rigs[0].status();
            status.state == State::Waiting(why) && !status.moving
        }
    };
    works.until(300, "it is over the print", waits(Reason::Height));
    assert!(look(&mut works).contains(r#""why":"height""#));
    // Down to a sheet on it.
    let top = 0.2 * f64::from(last.laying);
    for _ in 0..200 {
        if works.rigs[0].0.position()[2] < top + 0.13 {
            break;
        }
        assert_eq!(tell(&mut works, Do::Trim(-0.05)), DONE);
        works.until(5, "it has moved", waits(Reason::Height));
    }
    assert_eq!(tell(&mut works, Do::Touches(0.1)), DONE);
    works.until(300, "it is ready", waits(Reason::Returned));
    assert!(look(&mut works).contains(r#""why":"returned""#));
    assert_eq!(tell(&mut works, Do::Resume), DONE);
    works.until(600, "it is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(_, Ended::Done))
    });
    assert_eq!(works.rigs[0].status().ended, Some(Ended::Done));
    // Nothing of it is left on the card, and the second counts.
    assert_eq!(card.ids(), [file]);
    works.shop.clear(0, true);
    assert_eq!(works.shop.queue.packages[0].parts[0].made, 2);
}

#[test]
fn it_can_be_given_up_and_nothing_old_goes_on() {
    let card = Card::new(1 << 24);
    let (before, file) = printing(&card);
    let kept = before.shop.to_bytes();

    // Somebody takes it off instead.
    let mut works = again(&before, &card, &kept);
    assert!(works.shop.can_go_on(0));
    works.shop.clear(0, false);
    assert!(!works.shop.can_go_on(0));
    assert_eq!(card.ids(), [file]);
    assert!(works.shop.queue.packages[0].parts[0].held);
    // Even if the power goes before that is written down.
    let works = again(&before, &card, &kept);
    assert!(matches!(works.shop.stations[0].work, Work::Done(..)));
    assert!(!works.shop.can_go_on(0));
}

#[test]
fn the_power_can_go_again_on_the_way() {
    let card = Card::new(1 << 24);
    let (before, _) = printing(&card);
    let mut works = again(&before, &card, &before.shop.to_bytes());
    let got = works.shop.got_to(0);
    assert_eq!(tell(&mut works, Do::GoOn), DONE);
    works.until(300, "it is over the print", |w| {
        w.rigs[0].status().state == State::Waiting(Reason::Height)
    });
    let kept = works.shop.to_bytes();
    let mut works = again(&works, &card, &kept);
    assert_eq!(works.shop.got_to(0), got);
    // Given up on the way, it can be tried once more.
    assert_eq!(tell(&mut works, Do::GoOn), DONE);
    works.until(300, "it warms up", |w| {
        w.rigs[0].status().heating || w.rigs[0].status().heat[0] > 50.0
    });
    assert_eq!(tell(&mut works, Do::Cancel), DONE);
    works.until(60, "it has stopped", |w| {
        matches!(w.shop.stations[0].work, Work::Done(_, Ended::Cancelled))
    });
    assert_eq!(works.shop.got_to(0), got);
    assert!(works.shop.can_go_on(0));
    // Without the card there is no file to go on with.
    let kept = works.shop.to_bytes();
    let mut without = Shop::new(ada(), Store::<Card>::Memory(hs_shop::Memory::new(100_000)));
    assert!(without.restore_bytes(&kept));
    assert!(!without.can_go_on(0));
    // Nor if it is another job by now.
    let mut other = Kept::decode_delimited(&kept).unwrap();
    other.machines[0].on_bed.as_mut().unwrap().token += 1;
    let mut works = again(&works, &card, &other.to_delimited());
    assert!(!works.shop.can_go_on(0));
    let refused = works.with(|shop, d| shop.take_up(0, d[0]));
    assert_eq!(refused, Err(Refusal::Nothing));
}

#[test]
fn it_goes_on_after_a_stop_but_not_when_a_person_gives_up() {
    // This takes no card.
    for (command, goes) in [(Command::Stop, true), (Command::Cancel, false)] {
        let mut works = Works::new(ada());
        works.load(0, "PLA", "#ffffff");
        works.shop.clear(0, true);
        let file = works.file("ring.gcode", &tall());
        let ring = package("Ring", 1, vec![part("ring", 1, &[file])]);
        works.shop.add(ring).unwrap();
        works.until(300, "it prints", |w| w.rigs[0].status().laying == 4);
        works.with(|_, d| d[0].command(command)).unwrap();
        works.until(60, "it has stopped", |w| {
            matches!(w.shop.stations[0].work, Work::Done(_, Ended::Cancelled))
        });
        assert_eq!(works.shop.can_go_on(0), goes, "{command:?}");
        if goes {
            assert!(matches!(tell(&mut works, Do::GoOn), Said::Refused(_)));
            assert_eq!(tell(&mut works, Do::Clear), DONE);
            assert_eq!(tell(&mut works, Do::GoOn), DONE);
        }
    }
}

#[test]
fn it_goes_on_by_itself_if_it_knows_how_high_it_is() {
    for is_warm in [true, false] {
        let card = Card::new(1 << 24);
        let (mut before, _) = printing_of(&card, &format!("M190 S60\n{}", tall()));
        // The power goes, and it says so.
        let height = before.rigs[0].0.position()[2];
        before.rigs[0].1 = Some(height as f32);
        before.step();
        before.step();
        let wanted = before.rigs[0].status().heat_target[1];
        assert!(wanted > 40.0);
        let kept = before.shop.to_bytes();
        let mut works = again(&before, &card, &kept);
        works.rigs[0].0.blocks[1].now = if is_warm { wanted - 5.0 } else { wanted - 15.0 };
        assert!(works.shop.can_go_on(0));
        for _ in 0..2000 {
            works.step();
        }
        let goes = matches!(works.shop.stations[0].work, Work::Making(_));
        assert_eq!(goes, is_warm);
        if !is_warm {
            // What is on it may have come off, so somebody has to have a look.
            assert_eq!(tell(&mut works, Do::GoOn), DONE);
        }
        // Nobody shows it how high the print is.
        let asked = std::cell::Cell::new(false);
        works.until(900, "it is done", |w| {
            let status = w.rigs[0].status();
            asked.set(asked.get() | (status.state == State::Waiting(Reason::Height)));
            matches!(w.shop.stations[0].work, Work::Done(_, Ended::Done))
        });
        assert!(!asked.get());
    }
}

/// Goes on for so many minutes.
fn wait(works: &mut Works, minutes: u32) {
    for _ in 0..minutes * 60 * 100 {
        works.step();
    }
}

/// How hot the nozzle and the bed are asked to be.
fn asked(works: &Works) -> [f32; 2] {
    works.rigs[0].status().heat_target
}

/// In the middle of a print with a bed at 60 °C, which rests at `rests` in a pause.
fn warm(card: &Card, rests: f32) -> (Works, Vec<u8>) {
    let mut works = Works::with_files(ada(), Store::Card(card.clone()));
    works.load(0, "PLA", "#ffffff");
    works.shop.stations[0].bed_rests = rests;
    works.shop.clear(0, true);
    let file = works.file("ring.gcode", &tall().replace("G28", "M190 S60\nG28"));
    let ring = package("Ring", 1, vec![part("ring", 1, &[file])]);
    works.shop.add(ring).unwrap();
    works.until(900, "it prints", |w| w.rigs[0].status().laying == 4);
    let kept = works.shop.to_bytes();
    (works, kept)
}

/// The same after a restart, so soon that the nozzle is still this hot.
fn hot(before: &Works, card: &Card, kept: &[u8], nozzle: f32) -> Works {
    let mut works = again(before, card, kept);
    works.rigs[0].0.blocks[0].set(nozzle);
    works
}

#[test]
fn a_nozzle_that_is_still_hot_goes_off_the_print_by_itself() {
    let card = Card::new(1 << 24);
    let (before, kept) = warm(&card, 45.0);
    let start = before.rigs[0].0.position();
    let is_put = |works: &Works| works.rigs[0].0.position()[2] > start[2] + 1.0;
    let mut works = hot(&before, &card, &kept, 190.0);
    assert!(!works.shop.is_aside(0));
    works.until(20, "it is off the print", |w| w.shop.is_aside(0));
    assert!(is_put(&works));
    assert!(look(&mut works).contains(r#""aside":true"#));
    // It asks all the same, and the bed rests as before.
    assert!(works.shop.can_go_on(0));
    wait(&mut works, 2);
    assert_eq!(asked(&works), [0.0, 45.0]);
    let at = works.rigs[0].0.position();
    // Warmed by hand later, it stays where it is.
    assert_eq!(tell(&mut works, heat(0, 200.0)), DONE);
    wait(&mut works, 3);
    assert_eq!(works.rigs[0].0.position(), at);

    // The power goes again: it is known that it is off the print.
    let mut works = hot(&works, &card, &kept, 195.0);
    assert!(works.shop.is_aside(0));
    wait(&mut works, 1);
    assert_eq!(works.rigs[0].0.position()[..3], at[..3]);
    // And it goes on from there.
    assert_eq!(tell(&mut works, Do::GoOn), DONE);
    works.until(600, "it is over the print", |w| {
        let status = w.rigs[0].status();
        status.state == State::Waiting(Reason::Height) && !status.moving
    });

    // As far below its heat as somebody says, or never.
    for (parks, nozzle, goes) in [
        (30.0, 168.0, false),
        (20.0, 178.0, false),
        (20.0, 183.0, true),
        (0.0, 199.0, false),
    ] {
        let card = Card::new(1 << 24);
        let (mut before, _) = warm(&card, 0.0);
        let parks = On::Parks(parks);
        let what = Some(parks.clone());
        let choose = What::Filament(w::Filament { machine: 0, what });
        assert_eq!(ask(&mut before, choose), DONE);
        let kept = before.shop.to_bytes();
        let start = before.rigs[0].0.position();
        let mut works = hot(&before, &card, &kept, nozzle);
        wait(&mut works, 1);
        let moved = works.rigs[0].0.position()[..3] != start[..3];
        assert_eq!(moved, goes, "{parks:?} {nozzle}");
        assert_eq!(works.shop.is_aside(0), goes);
    }
    // One that knows nothing of the choice has the usual one.
    assert_eq!(before.shop.stations[0].parks, hs_shop::PARKS);

    // Nobody expects it to move after a Stop.
    let card = Card::new(1 << 24);
    let (mut before, kept) = warm(&card, 0.0);
    assert_eq!(tell(&mut before, Do::Stop), DONE);
    wait(&mut before, 1);
    let start = before.rigs[0].0.position();
    let mut works = hot(&before, &card, &kept, 199.0);
    wait(&mut works, 1);
    assert!(works.shop.can_go_on(0));
    assert_eq!(works.rigs[0].0.position()[..3], start[..3]);
}

fn heat(which: u32, to: f32) -> Do {
    Do::Heat(w::Heat { which, to })
}

#[test]
fn the_bed_can_stay_warm_until_somebody_has_answered() {
    let card = Card::new(1 << 24);
    let (before, kept) = warm(&card, 45.0);
    let mut works = again(&before, &card, &kept);
    let start = works.rigs[0].0.position();
    works.step();
    works.step();
    assert_eq!(asked(&works), [0.0, 45.0]);
    assert!(look(&mut works).contains(r#""keeps":45"#));
    // For as long as it takes, and nothing else.
    wait(&mut works, 25);
    assert_eq!(asked(&works), [0.0, 45.0]);
    assert!((works.rigs[0].status().heat[1] - 45.0).abs() < 2.0);
    assert_eq!(works.rigs[0].0.position(), start);
    // Hotter by hand, it goes back to that after a while.
    assert_eq!(tell(&mut works, heat(1, 60.0)), DONE);
    wait(&mut works, 1);
    assert_eq!(asked(&works), [0.0, 60.0]);
    wait(&mut works, 11);
    assert_eq!(asked(&works), [0.0, 45.0]);
    // Then it is as hot as the print had it, and rests again where a person is needed.
    assert_eq!(tell(&mut works, Do::GoOn), DONE);
    works.until(600, "it is over the print", |w| {
        let status = w.rigs[0].status();
        status.state == State::Waiting(Reason::Height) && !status.moving
    });
    assert_eq!(asked(&works)[1], 60.0);
    wait(&mut works, 11);
    assert_eq!(asked(&works), [0.0, 45.0]);
    assert_eq!(tell(&mut works, Do::Touches(0.1)), DONE);
    works.until(600, "it is ready", |w| {
        w.rigs[0].status().state == State::Waiting(Reason::Returned)
    });
    assert_eq!(asked(&works), [200.0, 60.0]);
    assert_eq!(tell(&mut works, Do::Resume), DONE);
    works.until(600, "it is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(_, Ended::Done))
    });
    wait(&mut works, 1);
    assert!(works.rigs[0].status().bed_rests == 0.0);

    // When it is taken off instead, the bed goes off.
    let card = Card::new(1 << 24);
    let (before, kept) = warm(&card, 45.0);
    let mut works = again(&before, &card, &kept);
    wait(&mut works, 1);
    assert_eq!(asked(&works), [0.0, 45.0]);
    works.shop.clear(0, false);
    works.step();
    assert_eq!(asked(&works), [0.0; 2]);
}

#[test]
fn the_bed_stays_cold_unless_it_should_be_warm() {
    // Not if somebody does not want that, and no hotter than it was.
    for (rests, bed) in [(0.0, 0.0), (90.0, 60.0), (hs_shop::AS_PRINTED, 60.0)] {
        let card = Card::new(1 << 24);
        let (before, kept) = warm(&card, rests);
        let mut works = again(&before, &card, &kept);
        wait(&mut works, 1);
        assert_eq!(asked(&works), [0.0, bed], "{rests}");
    }
    // Nor under a print that had a cold one.
    let card = Card::new(1 << 24);
    let (mut before, _) = printing(&card);
    before.shop.stations[0].bed_rests = 45.0;
    let mut works = again(&before, &card, &before.shop.to_bytes());
    wait(&mut works, 1);
    assert!(works.shop.can_go_on(0));
    assert_eq!(asked(&works), [0.0; 2]);

    // Nor for longer than a day, also after the next power cut.
    let card = Card::new(1 << 24);
    let (before, kept) = warm(&card, hs_shop::AS_PRINTED);
    let mut works = again(&before, &card, &kept);
    wait(&mut works, 1);
    works.rigs[0].0.sleep(24);
    wait(&mut works, 1);
    assert_eq!(asked(&works), [0.0, 60.0]);
    wait(&mut works, 12);
    assert_eq!(asked(&works), [0.0; 2]);
    assert!(works.shop.can_go_on(0));
    let mut works = again(&works, &card, &kept);
    wait(&mut works, 1);
    assert_eq!(asked(&works), [0.0; 2]);

    // Somebody lets it cool: it stays so, also after the next power cut.
    let card = Card::new(1 << 24);
    let (before, kept) = warm(&card, 45.0);
    let mut works = again(&before, &card, &kept);
    wait(&mut works, 1);
    assert_eq!(tell(&mut works, heat(1, 0.0)), DONE);
    wait(&mut works, 1);
    assert_eq!(asked(&works), [0.0; 2]);
    let mut works = again(&works, &card, &kept);
    wait(&mut works, 1);
    assert!(works.shop.can_go_on(0));
    assert_eq!(asked(&works), [0.0; 2]);

    // The same if the machine was stopped: in the print, or while it kept its bed warm.
    for waits in [false, true] {
        let card = Card::new(1 << 24);
        let (mut works, kept) = warm(&card, 45.0);
        if waits {
            works = again(&works, &card, &kept);
            wait(&mut works, 1);
            assert_eq!(asked(&works), [0.0, 45.0]);
        }
        assert_eq!(tell(&mut works, Do::Stop), DONE);
        wait(&mut works, 1);
        assert_eq!(tell(&mut works, Do::Clear), DONE);
        wait(&mut works, 1);
        assert_eq!(asked(&works), [0.0; 2], "{waits}");
        let mut works = again(&works, &card, &kept);
        wait(&mut works, 1);
        assert!(works.shop.can_go_on(0));
        assert_eq!(asked(&works), [0.0; 2], "{waits}");
    }
}

/// Another with the same on it.
fn same(card: &Card) -> Card {
    let copy = Card::new(1 << 24);
    copy.0.borrow_mut().0 = card.0.borrow().0.clone();
    *copy.1.borrow_mut() = card.1.borrow().clone();
    copy
}

#[test]
fn it_is_known_at_every_moment() {
    let card = Card::new(1 << 24);
    let (before, _) = printing(&card);
    let kept = before.shop.to_bytes();
    // The power goes while something is just being written: at first into the file that there
    // is, and once it has gone on into the other.
    for goes_on in [false, true] {
        for after in 0..14 {
            let copy = same(&card);
            let mut works = again(&before, &copy, &kept);
            let old = works.shop.got_to(0).unwrap();
            if goes_on {
                // As if it had been the whole time.
                assert_eq!(tell(&mut works, Do::GoOn), DONE);
                works.until(300, "it is over the print", |w| {
                    let status = w.rigs[0].status();
                    status.state == State::Waiting(Reason::Height) && !status.moving
                });
            }
            // It is written down once it is ready as well, which begins the other file.
            copy.2.set(Some(after));
            if goes_on {
                assert_eq!(tell(&mut works, Do::Touches(0.1)), DONE);
                works.until(300, "it is ready", |w| {
                    w.rigs[0].status().state == State::Waiting(Reason::Returned)
                });
                assert_eq!(tell(&mut works, Do::Resume), DONE);
                for _ in 0..2500 {
                    works.step();
                }
                assert_eq!(copy.2.get(), Some(0));
            }
            let works = again(&works, &copy, &kept);
            let got = works.shop.got_to(0);
            assert!(got.is_some_and(|got| got >= old), "{after}: {got:?}, {old}");
            assert!(got > Some(old) || !goes_on || after < 10, "{after}");
        }
    }
}

#[test]
fn a_print_longer_than_one_file_of_places_and_a_card_that_fills_up() {
    // Eight minutes: more than are in a file of them.
    let card = Card::new(1 << 24);
    let mut works = Works::with_files(ada(), Store::Card(card.clone()));
    works.load(0, "PLA", "#ffffff");
    works.shop.clear(0, true);
    let mut slow = String::from("G28\nM83\nM109 S200\nG1 X10 Y10 Z0.2 F6000\n");
    for k in 0..300 {
        // A line a second.
        let x = if k % 2 == 0 { 12 } else { 10 };
        slow += &format!(
            "G1 X{x} E0.1 F120\nG1 Y{:.1} E0.1\n",
            10.0 + 0.5 * f64::from(k + 1)
        );
    }
    let file = works.file("slow.gcode", &slow);
    works
        .shop
        .add(package("Slow", 1, vec![part("slow", 1, &[file])]))
        .unwrap();
    let kept = |works: &Works| works.shop.to_bytes();
    works.until(300, "it prints", |w| w.rigs[0].status().laying > 0);
    let bytes = kept(&works);
    let mut most = 0;
    // Whenever the power goes, it is known where it was a second before.
    for n in 0..18 {
        for _ in 0..1700 {
            works.step();
        }
        let status = works.rigs[0].status();
        assert!(status.job, "{n}: it is over already");
        let copy = same(&card);
        most = most.max(copy.ids().len());
        let again = again(&works, &copy, &bytes);
        let got = again.shop.got_to(0).unwrap() * status.len as f32;
        let behind = status.at as f32 - got;
        assert!((0.0..60.0).contains(&behind), "{n}: {behind}");
    }
    // Now there is no more room. What is known by then is not lost.
    card.0.borrow_mut().1 = 0;
    assert!(most <= 2, "{most}");
    for _ in 0..1000 {
        works.step();
    }
    assert!(works.rigs[0].status().job, "it prints on all the same");
    let again = again(&works, &card, &bytes);
    assert!(again.shop.can_go_on(0));
}

#[test]
fn a_layer_that_begins_is_written_down_at_once() {
    let card = Card::new(1 << 24);
    let mut works = Works::with_files(ada(), Store::Card(card.clone()));
    works.load(0, "PLA", "#ffffff");
    works.shop.clear(0, true);
    // Layers that follow each other quickly.
    let mut job = gcode("PLA", 0.2, 60).replace("G1 Z10\n", "");
    for layer in 2..=40 {
        let (z, x) = (0.2 * f64::from(layer), 40 + layer % 2 * 4);
        job += &format!(";LAYER_CHANGE\nG1 Z{z:.1} F1200\nG1 X{x} E0.2 F6000\n");
    }
    let file = works.file("quick.gcode", &job);
    let quick = package("Quick", 1, vec![part("quick", 1, &[file])]);
    works.shop.add(quick).unwrap();
    works.until(300, "it prints", |w| w.rigs[0].status().laying == 3);
    let kept = works.shop.to_bytes();
    let layers = |bytes: usize| job[..bytes].matches(";LAYER_CHANGE").count();
    let (mut late, mut most) = (0, 0);
    while works.rigs[0].status().laying < 35 {
        works.step();
        let status = works.rigs[0].status();
        let then = again(&works, &card, &kept);
        let noted = then.shop.got_to(0).unwrap() * status.len as f32;
        let is_late = layers(noted.round() as usize + 1) + 1 < status.laying as usize;
        late = if is_late { late + 1 } else { 0 };
        most = most.max(late);
    }
    assert!(
        most <= 2,
        "for {most} looks it was still in the layer below"
    );
}
