// SPDX-License-Identifier: AGPL-3.0-or-later

//! What an assembly asks of the queue: the right filament, and to know what each print is for.

use hs_shop::{Fit, Material, NotTaken, Package, Piece, Store, Work};

mod works;
use hs_wire::ChangePartWhat as OfPart;
use hs_wire::{self as w, RequestWhat as What};
use works::*;

fn of(kind: &str, colour: &str, finish: &str) -> Material {
    Material {
        kind: kind.into(),
        colour: colour.into(),
        finish: finish.into(),
    }
}

#[test]
fn a_colour_may_be_near_enough_and_several_kinds_may_do() {
    let white = of("PETG", "#ffffff", "");
    for (on, near, will) in [
        (of("PETG", "#ffffff", ""), 0, true),
        (of("petg", "#FFFFFF", "silk"), 0, true),
        (of("PETG", "#f4f2ec", ""), 0, false),
        (of("PETG", "#f4f2ec", ""), 100, true),
        (of("PETG", "#8d9299", ""), 100, false),
        (of("PETG", "", ""), 100, false),
        (of("PLA", "#ffffff", ""), 100, false),
    ] {
        assert_eq!(on.serves(&white, near), will, "{on:?} {near}");
    }
    // Whoever asks for something shiny does not get what is not said to be.
    assert!(!of("PLA", "#ffffff", "").serves(&of("PLA", "", "silk"), 100));
    assert!(of("PLA", "#ffffff", "silk").serves(&of("", "", "silk"), 0));
    // Red is not orange, nor brown, however generous somebody is by default.
    let red = of("PLA", "#c8372d", "");
    for other in ["#e8782a", "#8a5a34", "#e58fb1", "#7a4fb3"] {
        assert!(!of("PLA", other, "").serves(&red, 100), "{other}");
    }
}

/// Two printers, one with black PLA on and one with nothing, and a part that has a file for PETG
/// and one for PLA.
fn shelf(any: &[Material], as_loaded: bool) -> Works {
    let mut works = Works::new(vec![printer("Ada", 250.0, 80), printer("Bo", 250.0, 80)]);
    works.load(0, "PLA", "#1c1c1e");
    let petg = works.file("petg", &gcode("PETG", 0.2, 30));
    let pla = works.file("pla", &gcode("PLA", 0.2, 30));
    let mut shelf = part("Shelf", 2, &[petg, pla]);
    shelf.wish.any = any.into();
    (shelf.wish.near, shelf.wish.as_loaded) = (100, as_loaded);
    works.shop.add(package("Shelf", 1, vec![shelf])).unwrap();
    works.shop.clear(0, true);
    works.shop.clear(1, true);
    works.step();
    works
}

#[test]
fn a_part_goes_where_what_will_do_is_on() {
    // Best would be PETG, but black PLA will do, and is there.
    let any = [of("PETG", "#1a1a1a", ""), of("PLA", "#1a1a1a", "")];
    let works = shelf(&any, false);
    let job = works.shop.stations[0].work.job().expect("Ada begins");
    assert_eq!(works.shop.queue.file(job.file).unwrap().name, "pla");
    // The other is asked for what is best, unless nobody is to be asked: Ada sees to it then.
    assert_eq!(works.shop.stations[1].wants, None, "Ada has it on");

    let white = [of("PETG", "#ffffff", "")];
    let mut works = shelf(&white, false);
    let fit = |works: &Works| works.shop.best_fit(&works.shop.queue.packages[0].parts[0]);
    assert_eq!(fit(&works), Fit::Load(white[0].clone()));
    let asks = works.shop.stations.iter().filter(|s| s.wants.is_some());
    assert_eq!(asks.count(), 2, "there are two to make");
    // Something that is near enough is put on.
    works.load(1, "PETG", "#f0eee8");
    works.step();
    assert!(matches!(works.shop.stations[1].work, Work::Making(_)));

    let mut works = shelf(&white, true);
    assert_eq!(fit(&works), Fit::Wait(white[0].clone()));
    assert!(works.shop.stations.iter().all(|s| s.wants.is_none()));
    let json = works.with(|shop, drives| look(shop, drives));
    assert!(json.contains(r##""fit":"wait","load":{"kind":"PETG","colour":"#ffffff"}"##));
    works.load(1, "PETG", "#ffffff");
    works.step();
    assert!(matches!(works.shop.stations[1].work, Work::Making(_)));

    // Printers of before all this leave it alone: they would take any colour.
    let files = &works.shop.queue.files;
    assert!(files.iter().all(|file| file.needs.version == 2));
}

#[test]
fn a_replacement_is_for_the_one_that_lacks_it_also_after_a_restart() {
    let card = Card::new(1 << 20);
    let stations = || vec![printer("Ada", 250.0, 80)];
    let mut works = Works::with_files(stations(), Store::Card(card.clone()));
    works.load(0, "PLA", "#ffffff");
    let leg = works.file("leg", &gcode("PLA", 0.2, 20));
    let begin = works.shop.begin_book("stool.assembly", 3).unwrap();
    works.shop.piece(begin, 0, b"PK!").unwrap();
    works.shop.end_file(begin).unwrap();
    let mut stool = package("Stool", 3, vec![part("Leg", 1, &[leg])]);
    stool.parts[0].pieces = vec![Piece {
        part: "leg".into(),
        count: 1,
    }];
    stool.book = Some(begin);
    let id = works.shop.add(stool).unwrap();
    works.shop.clear(0, true);
    for set in 0..2 {
        works.until(100, "one is done", |w| {
            matches!(w.shop.stations[0].work, Work::Done(..))
        });
        assert_eq!(works.shop.stations[0].work.job().unwrap().set, set);
        assert!(works.shop.clear(0, true));
        works.step();
    }
    let break_one = |works: &mut Works, set| {
        let part = works.shop.queue.packages[0].parts[0].id;
        let what = Some(OfPart::OneMoreFor(set));
        let change = What::ChangePart(w::ChangePart {
            package: id,
            part,
            what,
        });
        works.with(|shop, drives| ask(shop, drives, change))
    };
    assert_eq!(break_one(&mut works, 0), DONE);
    let stands = |package: &Package| (package.whole(), package.parts[0].for_each(3));
    assert_eq!(stands(&works.shop.queue.packages[0]), (1, vec![0, 1, 0]));

    // The power goes. What was being made is for the third, and what is next for the first.
    let bytes = works.shop.to_bytes();
    let mut works = Works::with_files(stations(), Store::Card(card.restart()));
    assert!(works.shop.restore_bytes(&bytes));
    works.load(0, "PLA", "#ffffff");
    let stool = &works.shop.queue.packages[0];
    assert_eq!(
        (stands(stool), stool.book),
        ((1, vec![0, 1, 0]), Some(begin))
    );
    assert_eq!(stool.parts[0].pieces[0].part, "leg");
    assert_eq!(works.shop.stations[0].work.job().unwrap().set, 2);
    assert_eq!(works.shop.queue.file(begin).unwrap().len, 3);
    works.shop.clear(0, false);
    let json = works.with(|shop, drives| look(shop, drives));
    assert!(json.contains(r#""sets":[0,1,0],"taking":[],"pieces":[{"part":"leg","count":1}]"#));
    // It did not come out, so a person says to go on.
    works.shop.queue.packages[0].parts[0].held = false;
    works.step();
    assert_eq!(works.shop.stations[0].work.job().unwrap().set, 0);

    // Fewer legs than there were: what is over is for whichever lacks one.
    let part = &mut works.shop.queue.packages[0].parts[0];
    (part.made, part.sets, part.copies) = (5, vec![4, 1], 2);
    assert_eq!(part.for_each(3), [2, 2, 1]);
}

#[test]
fn what_makes_no_sense_is_not_taken() {
    let mut works = Works::new(vec![printer("Ada", 250.0, 80)]);
    let leg = works.file("leg", &gcode("PLA", 0.2, 20));
    let mut stool = package("Stool", 1, vec![part("Leg", 1, &[leg])]);
    stool.book = Some(999);
    assert_eq!(works.shop.add(stool.clone()), Err(NotTaken::Incomplete));
    stool.book = None;
    stool.parts[0].wish.any = vec![of("PLA", "#ffffff", ""); 60];
    assert_eq!(works.shop.add(stool.clone()), Err(NotTaken::Incomplete));
    // Very many: which one each is for is only known of the first 250.
    stool.parts[0].wish.any.clear();
    stool.copies = u16::MAX;
    works.shop.add(stool).unwrap();
    works.load(0, "PLA", "#ffffff");
    works.shop.clear(0, true);
    works.step();
    assert!(matches!(works.shop.stations[0].work, Work::Making(_)));
    assert_eq!(
        works.shop.queue.packages[0].parts[0]
            .for_each(u16::MAX)
            .len(),
        250
    );
}
