// SPDX-License-Identifier: AGPL-3.0-or-later

//! Time lapses on one printer. Those of a group are in `group.rs`.

mod works;

use hs_shop::{Files, Sees, Shop, Store, Work};
use hs_wire::{AnswerWhat as Said, FilamentWhat, RequestWhat as What};
use works::*;

/// A printer with a camera, and a print of so many layers about to begin.
fn filmed(card: &Card, count: u32) -> Works {
    let mut works = Works::with_files(vec![printer("Ada", 250.0, 80)], Store::Card(card.clone()));
    works.shop.camera = Some(CAMERA);
    works.load(0, "PLA", "#ffffff");
    works.with(|shop, drives| {
        assert_eq!(
            ask(shop, drives, filament(0, FilamentWhat::Films(true))),
            DONE
        );
    });
    let file = works.file("tower.gcode", &layers(count));
    let tower = package("Tower", 1, vec![part("tower", 1, &[file])]);
    works.shop.add(tower).unwrap();
    works.shop.clear(0, true);
    works
}

fn list(works: &mut Works) -> String {
    works.with(|shop, drives| match ask(shop, drives, What::Lapses) {
        Said::Json(json) => json,
        other => panic!("{other:?}"),
    })
}

/// The number after a name in JSON.
fn number(json: &str, name: &str) -> u32 {
    let (_, rest) = json.split_once(&format!("\"{name}\":")).expect(name);
    let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap();
    rest[..end].parse().unwrap()
}

fn is_done(works: &Works) -> bool {
    matches!(works.shop.stations[0].work, Work::Done(..))
}

/// Prints and films until there is nothing left to do.
fn run(works: &mut Works, len: usize) -> usize {
    let mut taken = 0;
    for _ in 0..200_000 {
        works.step();
        taken += usize::from(works.film(len));
        if is_done(works) {
            break;
        }
    }
    assert!(is_done(works));
    (0..20_000).for_each(|_| works.step());
    taken
}

#[test]
fn a_print_is_filmed_layer_by_layer_and_kept() {
    let card = Card::new(100 << 20);
    let mut works = filmed(&card, 60);
    let taken = run(&mut works, 70_000);
    assert!((58..=68).contains(&taken), "{taken}");
    let json = list(&mut works);
    assert!(json.contains("\"name\":\"tower\"") && json.contains("\"machine\":\"Ada\""));
    assert_eq!(number(&json, "pictures"), taken as u32);
    // The job, the film and what says that there is one: nothing else is left.
    assert_eq!(card.ids().len(), 3);
    let (id, len) = (number(&json, "id"), number(&json, "len"));
    let mut file = vec![0; len as usize];
    assert_eq!(card.clone().read(id, 0, &mut file), file.len());
    let seen = pictures(&file);
    assert_eq!(seen.len(), taken);
    assert!(seen.iter().all(|(_, len)| *len == 70_000));
    assert!(
        seen.windows(2)
            .all(|two| two[1].0 == two[0].0.wrapping_add(1))
    );

    // After a restart it is still there, and so is what others may have of it.
    let kept = works.shop.to_bytes();
    let again = |card: &Card| {
        let mut shop = Shop::new(vec![printer("Ada", 250.0, 80)], Store::Card(card.restart()));
        assert!(shop.restore_bytes(&kept));
        shop
    };
    let shop = again(&card);
    assert!(shop.stations[0].films);
    assert_eq!(shop.own_files().count(), 3);
    assert_eq!(card.ids().len(), 3);
    // Until somebody has enough of it.
    works.with(|shop, drives| {
        assert_eq!(ask(shop, drives, What::ForgetLapse(id)), DONE);
        assert_eq!(ask(shop, drives, What::ForgetLapse(id)), refused("gone"));
    });
    assert_eq!((card.ids().len(), list(&mut works)), (1, "[]".into()));
    // One whose file is gone is no more, and what remembers it is put right.
    assert_eq!(again(&card).own_files().count(), 1);
}

#[test]
fn a_print_waits_for_no_picture() {
    let slow = |pictures: bool| {
        let card = Card::new(100 << 20);
        let mut works = filmed(&card, 40);
        let mut steps = 0;
        while !is_done(&works) {
            works.step();
            steps += 1;
            if pictures {
                works.film(300_000);
            }
        }
        (steps, card, works)
    };
    let (with, ..) = slow(true);
    let (without, card, mut works) = slow(false);
    assert_eq!(with, without);
    // The camera never sent any: there is nothing worth keeping.
    (0..100).for_each(|_| works.step());
    assert_eq!((card.ids().len(), list(&mut works)), (1, "[]".into()));
}

#[test]
fn it_ends_with_its_room_and_lasts_until_then() {
    let card = Card::new(100 << 20);
    let mut works = filmed(&card, 300);
    // 300 of a quarter of a megabyte would be twice as much as there may be.
    let taken = run(&mut works, 250_000) as u32;
    let json = list(&mut works);
    assert!(number(&json, "len") <= 32 << 20);
    assert!(
        (90..=135).contains(&number(&json, "pictures")),
        "{taken} {json}"
    );
}

#[test]
fn without_room_or_card_there_is_a_print_all_the_same() {
    // The card is full after a few pictures.
    let card = Card::new(1 << 20);
    let mut works = filmed(&card, 60);
    run(&mut works, 70_000);
    assert_eq!((card.ids().len(), list(&mut works)), (1, "[]".into()));
    // Taken out in the middle.
    let card = Card::new(100 << 20);
    let mut works = filmed(&card, 60);
    for _ in 0..20_000 {
        works.step();
        works.film(70_000);
    }
    card.0.borrow_mut().2 = false;
    (0..5000).for_each(|_| works.step());
    assert_eq!(list(&mut works), "[]");
    // Switched off, there is nothing at all.
    let card = Card::new(100 << 20);
    let mut works = filmed(&card, 20);
    works.shop.stations[0].films = false;
    assert_eq!(run(&mut works, 70_000), 0);
    assert_eq!(card.ids().len(), 1);
}

#[test]
fn a_camera_of_its_own_is_remembered_and_is_not_always_there() {
    let card = Card::new(100 << 20);
    let mut works = filmed(&card, 20);
    let through = |camera: &[u8]| {
        What::LookThrough(hs_wire::Through {
            camera: camera.to_vec(),
            name: "Bench".into(),
        })
    };
    works.with(|shop, drives| {
        assert_eq!(ask(shop, drives, through(&[7; 8])), DONE);
        assert_eq!(shop.looks_through(), Some([7; 8]));
        // Until it is found there is none, and the one that is plugged in does not count.
        assert_eq!(shop.camera, None);
        shop.set_sees([7; 8], Sees::Well(CAMERA));
        assert_eq!(shop.camera, Some(CAMERA));
        assert_ne!(ask(shop, drives, through(&[7; 5])), DONE);
        assert_eq!(shop.looks_through(), Some([7; 8]));
    });
    let mut again = Shop::new(vec![printer("Ada", 250.0, 80)], Store::Card(card.restart()));
    assert!(again.restore_bytes(&works.shop.to_bytes()));
    assert_eq!(again.looks_through(), Some([7; 8]));
    // It goes away in the middle of a print, which nobody waits for.
    let mut taken = 0;
    for _ in 0..200_000 {
        works.step();
        taken += usize::from(works.film(50_000));
        if taken == 10 {
            works.shop.set_sees([7; 8], Sees::Away);
            assert_eq!(works.shop.camera, None);
            break;
        }
    }
    for _ in 0..200_000 {
        works.step();
        if is_done(&works) {
            break;
        }
    }
    assert!(is_done(&works));
    works.with(|shop, drives| assert_eq!(ask(shop, drives, through(&[])), DONE));
    assert_eq!(works.shop.looks_through(), None);
}
