// SPDX-License-Identifier: AGPL-3.0-or-later

//! The tags of spools, which a reader behind the board of a Prusa CORE One reads and writes. The reader is made up
//! (`src/tag.rs`), and the board that it hangs on has Klipper's own code for boards and `xbuddy/puppybus_long.c`.

use hs_boards::Wiring;
use hs_cnc::{Boards, Ended};
use motion_sim::board::{Sim, built};
use motion_sim::machine::Machine;
use motion_sim::tag::{Field, Reader, Tag};

const ONE: &str = include_str!("../../printers/prusa/coreone.cfg");
const USED: (u8, u16) = (2, 0);

/// One that has just been switched on, with a reader.
fn on(tag: Option<Tag>) -> Option<Machine> {
    let Some(path) = built() else {
        assert!(std::env::var("OWN_BOARD").is_err(), "no board there");
        return None;
    };
    let mut out = None;
    let (settings, wiring) = Wiring::read(ONE, &mut out).expect("the settings make sense");
    let mut boards = Sim::new(&path, settings, wiring, 0);
    let there = &mut boards.prusa().unwrap().reader;
    (there.there, there.tag) = (true, tag);
    let mut m = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
    m.set_macros(ONE).expect("there are none");
    assert!(m.until(10, |m| m.controller.status().boards == Boards::Ready));
    Some(m)
}

fn reader(m: &mut Machine) -> &mut Reader {
    &mut m.boards.as_mut().unwrap().prusa().unwrap().reader
}

fn tag(m: &Machine) -> Option<&hs_boards::Tag> {
    m.boards.as_ref().unwrap().boards.tag()
}

#[test]
fn what_is_on_a_spool_is_read() {
    let Some(mut m) = on(Some(Tag::petg(1, 212.0))) else {
        return;
    };
    assert!(m.until(10, |m| tag(m).is_some()), "{:?}", reader(&mut m));
    let is = tag(&m).unwrap().clone();
    println!("{is:?}");
    assert_eq!((is.kind.as_str(), is.finish), ("PETG", "matte"));
    assert_eq!(
        (is.brand.as_str(), is.name.as_str()),
        ("Prusament", "PETG Jet Black")
    );
    assert_eq!(is.colour, Some([0x24, 0x24, 0x26]));
    assert_eq!(
        (is.full, is.used, is.heat),
        (1012.0, 212.0, Some([240.0, 260.0]))
    );
    assert!((is.length - 331_290.0).abs() < 200.0, "{}", is.length);
    let reads = reader(&mut m).reads;
    m.run(3000);
    assert_eq!(reader(&mut m).reads, reads);

    // Another one, of which nobody says as much, and which the reader has some trouble with.
    let mut other = Tag::petg(9, 0.0);
    other.fields = [((1, 9), Field::Int(3)), ((1, 16), Field::Float(750.0))].into();
    let there = reader(&mut m);
    (there.tag, there.fails) = (Some(other), 3);
    assert!(m.until(20, |m| tag(m).is_some_and(|is| is.uid[0] == 9)));
    let is = tag(&m).unwrap();
    assert_eq!(
        (is.kind.as_str(), is.name.as_str(), is.full),
        ("ABS", "", 750.0)
    );
    // None, and one of something else.
    reader(&mut m).tag = None;
    assert!(m.until(5, |m| tag(m).is_none()));
    reader(&mut m).tag = Some(Tag {
        uid: [7; 8],
        ..Tag::default()
    });
    assert!(m.until(5, |m| tag(m).is_some_and(|is| is.kind.is_empty())));
    // So many times that it would have no room if it were not told to forget them.
    for i in 0..12 {
        reader(&mut m).tag = Some(Tag::petg(20 + i, 0.0));
        assert!(
            m.until(20, |m| tag(m).is_some_and(|is| is.uid[0] == 20 + i)),
            "{i}"
        );
    }
}

#[test]
fn how_much_is_gone_is_written_on_it() {
    let Some(mut m) = on(Some(Tag::petg(1, 212.0))) else {
        return;
    };
    assert!(m.until(10, |m| tag(m).is_some()));
    let uid = tag(&m).unwrap().uid;
    let writes = |m: &mut Machine, grams: f32| {
        m.boards.as_mut().unwrap().boards.is_used(uid, grams);
        m.until(10, |m| tag(m).is_some_and(|is| is.used == grams))
    };
    let used = |m: &mut Machine| reader(m).tag.as_ref().unwrap().fields[&USED].clone();
    assert!(writes(&mut m, 230.5));
    assert_eq!(used(&mut m), Field::Float(230.5));
    // Also if that goes wrong at first, and while it prints.
    reader(&mut m).fails = 2;
    m.start("G90\nM83\nG92 X10 Y10 Z10 E0\nSET_KINEMATIC_POSITION X=100 Y=100 Z=10\nG1 X150 F900\nG1 X100\n");
    assert!(writes(&mut m, 240.0));
    assert_eq!(used(&mut m), Field::Float(240.0));
    assert!(m.finish(60));
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    // Nobody can write on this one, and nothing else comes of that.
    reader(&mut m).tag.as_mut().unwrap().is_locked = true;
    assert!(!writes(&mut m, 250.0));
    assert_eq!(used(&mut m), Field::Float(240.0));

    // The extension board begins anew, or this chip does: all is read again.
    let there = m.boards.as_mut().unwrap().prusa().unwrap();
    (there.runs, there.config) = (false, [0; 13]);
    m.run(1500);
    assert!(m.until(20, |m| tag(m).is_some_and(|is| is.used == 240.0)));
}
