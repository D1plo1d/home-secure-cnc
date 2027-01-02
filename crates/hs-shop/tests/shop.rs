// SPDX-License-Identifier: AGPL-3.0-or-later

//! A shop full of machines that are not there.

use hs_cnc::{Command, Ended, Kind, NOZZLE, Reason, Refusal, State, Trouble};
use hs_shop::{
    AS_PRINTED, Drive, END, Files, Fit, Material, Memory, Never, NewRoll, NotSetUp, NotTaken,
    RollId, Shape, Shop, Size, StationConfig, Step, Store, Which, Work, roll_id,
};

mod works;
use hs_wire::RequestWhat as What;
use hs_wire::{self as w, AnswerWhat as Said, CommandWhat as Do, FilamentWhat as On, Message};
use works::*;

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
    let wanted = works.shop.stations[0].wants.clone();
    let wanted = wanted.expect("it asks for PETG").material;
    assert_eq!(wanted.kind, "PETG");

    assert!(works.with(|shop, d| shop.change_material(0, Some(wanted.clone()), d[0])));
    let step = |w: &Works| w.shop.stations[0].guide.as_ref().map(|g| g.step);
    assert_eq!(step(&works), Some(Step::HeatOld));
    works.until(60, "the old is out", |w| step(w) == Some(Step::TakeAway));
    assert!(works.shop.stations[0].spots[0].loaded.is_none());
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
    assert_eq!(works.shop.stations[0].spots[0].loaded, Some(wanted));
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
    let white = works.shop.stations[0].spots[0].loaded.clone();
    assert!(works.with(|shop, d| shop.change_material(0, white, d[0])));
    let step = |w: &Works| w.shop.stations[0].guide.as_ref().map(|g| g.step);
    works.until(60, "the piece that is left is out", |w| {
        step(w) == Some(Step::TakeAway)
    });
    assert!(works.with(|shop, d| shop.guide_done(0, d[0])));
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

fn red(works: &mut Works, left: Option<f32>) -> RollId {
    let material = Material {
        kind: "PLA".into(),
        colour: "#c8372d".into(),
        finish: String::new(),
    };
    let new = NewRoll {
        name: "Prusament Lipstick Red".into(),
        size: Size {
            full: 335_000.0,
            weight: 2.98,
        },
        left,
        id: None,
        tag: None,
        hot: 0.0,
    };
    works.shop.add_roll(material, new)
}

fn step_of(works: &Works) -> Option<Step> {
    works.shop.stations[0].guide.as_ref().map(|g| g.step)
}

/// A person does their part of a change, step by step, until it is over.
fn walk(works: &mut Works, empty: bool) {
    while step_of(works).is_some() {
        works.until(200, "its turn is a person's", |w| {
            matches!(step_of(w), Some(Step::TakeAway | Step::PushIn | Step::Look))
        });
        let done = match step_of(works) {
            Some(Step::TakeAway) => works.with(|shop, d| shop.taken_away(0, empty, d[0])),
            at => {
                if at == Some(Step::PushIn) {
                    works.rigs[0].0.no_filament = false;
                }
                works.with(|shop, d| shop.guide_done(0, d[0]))
            }
        };
        assert!(done);
    }
}

fn left(works: &Works, id: RollId) -> f32 {
    works.shop.roll(id).unwrap().left.unwrap()
}

#[test]
fn a_roll_is_known_again_by_its_name() {
    let mut works = Works::new(vec![printer("Ada", 250.0, 100)]);
    let id = red(&mut works, Some(100_000.0));
    assert_eq!(id.len(), 4);
    assert_eq!(
        roll_id(&String::from_utf8(id.to_vec()).unwrap().to_lowercase()),
        Some(id)
    );
    assert!(works.shop.is_loaded(0, 0, Some(id)));
    let ring = works.file("ring", &gcode("PLA", 0.2, 200));
    works
        .shop
        .add(package("Ring", 1, vec![part("ring", 1, &[ring])]))
        .unwrap();
    works.shop.clear(0, true);
    works.until(200, "the ring is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(..))
    });
    let used = works.rigs[0].0.position()[3] as f32;
    assert!(used > 3.0);
    assert!((left(&works, id) - (100_000.0 - used)).abs() < 0.1);
    works.shop.clear(0, true);

    // It comes off for no reason. What was in the machine is on it again.
    assert!(works.with(|shop, d| shop.change_roll(0, 0, None, d[0])));
    works.until(200, "it is out", |w| step_of(w) == Some(Step::TakeAway));
    let guide = works.shop.stations[0].guide.clone().unwrap();
    assert_eq!((guide.old, guide.spent), (Some(id), false));
    assert!((left(&works, id) - (100_000.0 - used + 92.0)).abs() < 0.2);
    assert!(works.with(|shop, d| shop.guide_done(0, d[0])));
    assert!(
        works.shop.stations[0].spots[0].roll.is_none()
            && works.shop.stations[0].spots[0].loaded.is_none()
    );

    // The power goes, and somebody comes back with it.
    let kept = works.shop.to_bytes();
    let mut works = Works::new(vec![printer("Ada", 250.0, 100)]);
    assert!(works.shop.restore_bytes(&kept));
    let before = left(&works, id);
    assert!((before - (100_000.0 - used + 92.0)).abs() < 0.2);
    assert_eq!(works.shop.roll(id).unwrap().name, "Prusament Lipstick Red");
    assert!(works.with(|shop, d| shop.change_roll(0, 0, Some(id), d[0])));
    walk(&mut works, false);
    let station = &works.shop.stations[0];
    assert_eq!(station.spots[0].roll, Some(id));
    assert_eq!(station.spots[0].loaded.as_ref().unwrap().colour, "#c8372d");
    let pushed = before - left(&works, id);
    assert!((pushed - 140.0).abs() < 0.2, "through and clean: {pushed}");
    // Again after a restart, with the roll on.
    let kept = works.shop.to_bytes();
    let mut works = Works::new(vec![printer("Ada", 250.0, 100)]);
    assert!(works.shop.restore_bytes(&kept));
    assert_eq!(works.shop.stations[0].spots[0].roll, Some(id));

    // Pulled out by hand, without a word.
    works.until(1, "it looks", |w| w.rigs[0].0.ms > 500);
    works.rigs[0].0.no_filament = true;
    works.until(1, "it is noticed", |w| {
        w.shop.stations[0].off == Some(id) && w.shop.stations[0].spots[0].loaded.is_none()
    });
    assert!(works.shop.off_seen(0, false) && works.shop.roll(id).is_some());
}

/// What is on a spool with a tag is counted on that, too, so that another printer knows.
#[test]
fn a_roll_with_a_tag_says_how_much_is_left() {
    let mut works = Works::new(vec![printer("Ada", 250.0, 100)]);
    let tag = hs_boards::Tag {
        uid: [1, 2, 3, 4, 5, 6, 7, 0xe0],
        kind: "PA11".into(),
        full: 1000.0,
        used: 200.0,
        length: 330_000.0,
        heat: Some([280.0, 290.0]),
        ..hs_boards::Tag::default()
    };
    works.rigs[0].3.0 = Some(tag.clone());
    works.run(2);
    // As the app would have it.
    assert_eq!(works.shop.stations[0].tag, Some(tag.clone()));
    let material = Material {
        kind: "PA11".into(),
        ..Material::default()
    };
    let new = NewRoll {
        size: Size {
            full: 330_000.0,
            weight: 3.03,
        },
        left: Some(264_000.0),
        tag: Some(tag.uid),
        hot: 285.0,
        ..NewRoll::default()
    };
    let id = works.shop.add_roll(material, new);
    assert!(works.with(|shop, d| shop.change_roll(0, 0, Some(id), d[0])));
    // As hot as its tag says.
    assert_eq!(works.shop.stations[0].guide.as_ref().unwrap().hot, 285.0);
    walk(&mut works, false);
    works.run(5);
    // Some was pushed through: 140 mm are not half a gram.
    assert!(works.rigs[0].3.1.is_empty());
    assert!(works.shop.set_left(id, Some(230_000.0)));
    works.run(5);
    let told = works.rigs[0].3.1.clone();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!((told[0] - 303.0).abs() < 0.1, "{told:?}");

    // It comes off, somebody uses it elsewhere, the power goes, and it is back.
    works.rigs[0].3.0 = None;
    assert!(works.with(|shop, d| shop.change_roll(0, 0, None, d[0])));
    works.until(200, "it is out", |w| step_of(w) == Some(Step::TakeAway));
    assert!(works.with(|shop, d| shop.guide_done(0, d[0])));
    let kept = works.shop.to_bytes();
    let mut works = Works::new(vec![printer("Ada", 250.0, 100)]);
    assert!(works.shop.restore_bytes(&kept));
    works.rigs[0].3.0 = Some(hs_boards::Tag {
        used: 500.0,
        ..tag.clone()
    });
    works.run(2);
    assert!(works.rigs[0].3.1.is_empty());
    assert!(works.shop.is_loaded(0, 0, Some(id)));
    assert!((left(&works, id) - 165_000.0).abs() < 1.0);
    // Another one beside it is nobody's business.
    works.rigs[0].3.0 = Some(hs_boards::Tag { uid: [9; 8], ..tag });
    assert!(works.shop.set_left(id, Some(100_000.0)));
    works.run(5);
    assert!(works.rigs[0].3.1.is_empty());
}

#[test]
fn asks_for_another_roll_before_a_print_that_needs_more() {
    let mut works = Works::new(vec![printer("Ada", 250.0, 100)]);
    let id = red(&mut works, Some(END + 3.0));
    assert!(works.shop.is_loaded(0, 0, Some(id)));
    // It takes 4 mm.
    let ring = works.file("ring", &gcode("PLA", 0.2, 200));
    let dot =
        "; filament_type = PLA\nG28\nM83\nM109 S200\nG1 Z0.2 F600\nG1 X10 Y10 F9000\nG1 X12 E1\n";
    let dot = works.file("dot", dot);
    let add = |works: &mut Works, name: &str, file| {
        works
            .shop
            .add(package(name, 1, vec![part(name, 1, &[file])]))
            .unwrap()
    };
    let first = add(&mut works, "Ring", ring);
    works.shop.clear(0, true);
    works.step();
    let state = |works: &mut Works| works.with(look);
    assert_eq!(works.shop.stations[0].work, Work::Clear);
    let wanted = works.shop.stations[0].wants.clone().unwrap().material;
    assert_eq!(wanted.kind, "PLA");
    let all = state(&mut works);
    assert!(all.contains(r#""need":4,"short":true"#), "{all}");

    // Something smaller can be made meanwhile.
    add(&mut works, "Dot", dot);
    works.until(200, "the dot is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(..))
    });
    works.shop.clear(0, true);
    works.step();
    works.step();
    assert!(works.shop.stations[0].wants.is_some());

    // A person says to begin all the same, once.
    assert!(works.shop.start_anyway(0));
    works.until(200, "the ring is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(..))
    });
    works.shop.clear(0, true);
    works.shop.remove(first);
    add(&mut works, "Another", ring);
    works.step();
    works.step();
    assert!(works.shop.stations[0].wants.is_some());
    // Or always.
    let swaps = works.with(|shop, d| ask(shop, d, filament(0, On::Swaps(true))));
    assert_eq!(swaps, DONE);
    works.step();
    works.step();
    assert!(matches!(works.shop.stations[0].work, Work::Making(_)));

    // But not with nothing at all.
    works.until(200, "it is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(..))
    });
    works.rigs[0].0.no_filament = true;
    for _ in 0..50 {
        works.step();
    }
    works.shop.clear(0, true);
    add(&mut works, "More", ring);
    works.step();
    works.step();
    assert!(works.shop.stations[0].wants.is_some());
    assert_eq!(works.shop.stations[0].off, Some(id));
}

#[test]
fn a_roll_that_runs_out_is_swapped_for_another_that_is_known() {
    let mut works = Works::new(vec![printer("Ada", 250.0, 100)]);
    let (old, new) = (red(&mut works, Some(50_000.0)), red(&mut works, None));
    assert!(works.shop.is_loaded(0, 0, Some(old)));
    let ring = works.file("ring", &gcode("PLA", 0.2, 200));
    works
        .shop
        .add(package("Ring", 1, vec![part("ring", 1, &[ring])]))
        .unwrap();
    works.shop.clear(0, true);
    works.until(120, "it prints", |w| w.rigs[0].status().used > 1.0);
    works.rigs[0].0.no_filament = true;
    works.until(20, "it stops", |w| {
        w.rigs[0].status().state == State::Waiting(Reason::RanOut)
    });
    let go_on = works.with(|shop, d| ask(shop, d, command(0, Do::Resume)));
    assert_eq!(go_on, refused("no filament"));
    // It takes a person so long to come that the heaters are off.
    for _ in 0..12 * 60 * 100 {
        works.step();
    }
    assert_eq!(works.rigs[0].status().heat_target, [0.0; 2]);
    // The roll that is on cannot be put on.
    assert!(!works.with(|shop, d| shop.change_roll(0, 0, Some(old), d[0])));
    assert!(works.with(|shop, d| shop.change_roll(0, 0, Some(new), d[0])));
    works.until(200, "the piece that was left is out", |w| {
        step_of(w) == Some(Step::TakeAway)
    });
    assert!(works.shop.stations[0].guide.as_ref().unwrap().spent);
    walk(&mut works, true);
    assert!(works.shop.roll(old).is_none(), "nothing is on it");
    assert_eq!(works.shop.stations[0].spots[0].roll, Some(new));
    works.until(200, "the ring is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(_, Ended::Done))
    });
    assert_eq!(works.shop.roll(new).unwrap().left, None);
    assert_eq!(works.rigs[0].0.motors.bad_pulses, 0);
}

#[test]
fn the_bed_stays_warm_while_a_print_waits() {
    let mut works = Works::new(vec![printer("Ada", 250.0, 100)]);
    let (old, new) = (red(&mut works, None), red(&mut works, None));
    assert!(works.shop.is_loaded(0, 0, Some(old)));
    let rests = |works: &mut Works, to: f32| {
        works.with(|shop, d| ask(shop, d, filament(0, On::BedRests(to))))
    };
    // Nobody has chosen, also not on one that was set up before there was a choice.
    assert_eq!(works.shop.stations[0].bed_rests, AS_PRINTED);
    assert_eq!(rests(&mut works, 900.0), refused("too hot"));
    assert_eq!(rests(&mut works, 0.0), DONE);
    let mut again = Works::new(vec![printer("Ada", 250.0, 100)]);
    assert!(again.shop.restore_bytes(&works.shop.to_bytes()));
    assert_eq!(again.shop.stations[0].bed_rests, 0.0);
    assert_eq!(rests(&mut works, 45.0), DONE);
    // It is kept.
    let mut again = Works::new(vec![printer("Ada", 250.0, 100)]);
    assert!(again.shop.restore_bytes(&works.shop.to_bytes()));
    assert_eq!(again.shop.stations[0].bed_rests, 45.0);

    let warm = gcode("PLA", 0.2, 200).replace("G28", "M190 S60\nG28");
    let ring = works.file("ring", &warm);
    works
        .shop
        .add(package("Ring", 1, vec![part("ring", 1, &[ring])]))
        .unwrap();
    works.shop.clear(0, true);
    let bed = |works: &Works| works.rigs[0].status().heat_target[1];
    let wait = |works: &mut Works, minutes: u32| {
        for _ in 0..minutes * 60 * 100 {
            works.step();
        }
    };
    works.until(600, "it prints", |w| w.rigs[0].status().used > 1.0);
    // Whatever it waits for, here because somebody has paused it.
    let tell = |works: &mut Works, what: Do| {
        let answer = works.with(|shop, d| ask(shop, d, command(0, what)));
        assert_eq!(answer, DONE);
    };
    for (to, is) in [(45.0, 45.0), (0.0, 0.0), (AS_PRINTED, 60.0)] {
        assert_eq!(rests(&mut works, to), DONE);
        tell(&mut works, Do::Pause);
        wait(&mut works, 11);
        let status = works.rigs[0].status();
        assert_eq!(status.heat_target, [0.0, is], "{to}");
        assert_eq!(status.bed_is_off(), is == 0.0);
        // For a day, until whoever comes the next day has seen it.
        works.rigs[0].0.sleep(23);
        wait(&mut works, 1);
        assert_eq!(bed(&works), is, "{to}");
        works.rigs[0].0.sleep(1);
        wait(&mut works, 1);
        assert_eq!(bed(&works), 0.0, "{to}");
        assert!(works.rigs[0].status().bed_is_off());
        // It is as warm as before when it goes on.
        tell(&mut works, Do::Resume);
        works.until(900, "it goes on", |w| {
            w.rigs[0].status().state == State::Running
        });
        assert_eq!(bed(&works), 60.0, "{to}");
    }
    assert_eq!(rests(&mut works, 45.0), DONE);

    works.rigs[0].0.no_filament = true;
    works.until(20, "it stops", |w| {
        w.rigs[0].status().state == State::Waiting(Reason::RanOut)
    });
    wait(&mut works, 9);
    assert_eq!(bed(&works), 60.0, "somebody may come at once");
    wait(&mut works, 60);
    let status = works.rigs[0].status();
    assert_eq!(status.heat_target, [0.0, 45.0]);
    assert!((status.heat[1] - 45.0).abs() < 1.0, "{:?}", status.heat);
    // From the phone, while it waits. Never hotter than for the print.
    for (to, is) in [(50.0, 50.0), (0.0, 0.0), (80.0, 60.0), (45.0, 45.0)] {
        assert_eq!(rests(&mut works, to), DONE);
        works.step();
        works.step();
        assert_eq!(bed(&works), is);
    }

    // It warms up while a person changes the roll.
    assert!(works.with(|shop, d| shop.change_roll(0, 0, Some(new), d[0])));
    works.step();
    assert_eq!(bed(&works), 60.0);
    // Who leaves in the middle of that finds it resting again.
    wait(&mut works, 20);
    assert_eq!(bed(&works), 45.0);
    walk(&mut works, true);
    works.until(600, "the ring is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(_, Ended::Done))
    });
    assert_eq!(bed(&works), 0.0);
}

#[test]
fn without_a_switch_the_count_says_when_a_roll_is_empty() {
    let mut works = Works::new(vec![printer("Ada", 250.0, 100)]);
    let mut profile = motion_sim::machine::printer_profile();
    profile.sensor = hs_cnc::FilamentSensor::None;
    works.rigs[0].0 = motion_sim::machine::Machine::new(profile, [30.0, 20.0, 5.0]);
    works.rigs[0].0.fed = true;
    let id = red(&mut works, Some(END + 1.0));
    assert!(works.shop.is_loaded(0, 0, Some(id)));
    let ring = works.file("ring", &gcode("PLA", 0.2, 200));
    works
        .shop
        .add(package("Ring", 1, vec![part("ring", 1, &[ring])]))
        .unwrap();
    works.shop.stations[0].swaps = true;
    works.shop.clear(0, true);
    works.until(120, "it stops", |w| {
        w.rigs[0].status().state == State::Waiting(Reason::Low)
    });
    // There is more on it than anybody thought.
    assert!(works.with(|shop, d| shop.carry_on(0, d[0])));
    assert_eq!(works.shop.roll(id).unwrap().left, None);
    works.until(120, "the ring is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(_, Ended::Done))
    });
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
    let (mut done, mut no) = (0, 0);
    for _ in 0..200_000 {
        let mut roll = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        // One of the requests that there are, or soon will be, with fields that are now and
        // then what they should be, and some that are cut short.
        let mut inside = Vec::new();
        for _ in 0..roll() % 5 {
            let field = roll() % 23;
            match roll() % 4 {
                0 => inside.extend([(field << 3) as u8, (roll() % 6) as u8]),
                1 => {
                    inside.extend([(field << 3 | 5) as u8]);
                    inside.extend(((roll() % 300) as f32 - 100.0).to_le_bytes());
                }
                2 => inside.extend([(field << 3 | 2) as u8, 0]),
                _ => inside.extend([(field << 3 | 2) as u8, 2, 8, (roll() % 6) as u8]),
            }
        }
        inside.truncate(inside.len().saturating_sub((roll() % 40 == 0).into()));
        let mut request = vec![(1 + roll() % 27) << 3 | 2, inside.len() as u32];
        if request[0] > 127 {
            request.splice(0..1, [request[0] & 127 | 128, request[0] >> 7]);
        }
        let mut request: Vec<u8> = request.into_iter().map(|byte| byte as u8).collect();
        request.extend(inside);
        let answer = works.with(|shop, drives| shop.request(true, &request, drives));
        match w::Answer::decode(&answer[..]).unwrap().what.unwrap() {
            Said::NotUnderstood => {}
            Said::Refused(_) => no += 1,
            _ => done += 1,
        }
    }
    assert!(done > 10_000 && no > 10_000, "{done} done, {no} refused");
    assert!(works.with(look).ends_with('}'));
}

#[test]
fn another_language_is_kept() {
    let ada = || vec![printer("Ada", 250.0, 100)];
    let mut works = Works::new(ada());
    let mut choose = |code: &str, seen| {
        let code = code.into();
        let tongue = w::RequestWhat::Tongue(w::Tongue { code, seen });
        works.with(|shop, drives| ask(shop, drives, tongue))
    };
    for code in ["de\"", "Deutschland"] {
        assert!(matches!(choose(code, false), Said::Refused(_)));
    }
    choose("de", true);
    assert!(works.with(look).contains(r#""tongue":"de""#));
    let mut again = Shop::new(ada(), Memory::new(1000));
    assert!(again.restore_bytes(&works.shop.to_bytes()));
    assert_eq!((again.tongue.as_str(), again.tongue_seen), ("de", true));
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
    // Older firmware takes back what newer has kept, with something in it that is new to it.
    let mut newer = w::State::decode_delimited(&before[..]).unwrap();
    newer.rolls.clear();
    let mut newer = newer.to_bytes();
    newer.extend([0xf8, 0x06, 1, 0xf2, 0x06, 3, b'n', b'e', b'w']);
    assert!((128..128 * 128).contains(&newer.len()));
    let mut kept = vec![newer.len() as u8 | 128, (newer.len() >> 7) as u8];
    kept.extend(newer);
    let older = again(&kept, Store::Memory(Memory::new(1000)));
    assert!(older.stations[0].spots[0].loaded.is_some());

    // Nonsense changes nothing, on the card neither.
    for cut in 0..before.len() {
        let mut broken = Shop::new(ada(), Store::Card(card.clone()));
        assert!(!broken.restore_bytes(&before[..cut]));
    }
    assert_eq!(card.ids().len(), 5);

    // Without the card, what is loaded is known, and the queue waits.
    let mut shop = again(&before, Store::Memory(Memory::new(9999)));
    assert!(shop.queue.packages.is_empty() && shop.queue.files.is_empty());
    assert_eq!(
        shop.stations[0].spots[0].loaded,
        works.shop.stations[0].spots[0].loaded
    );
    assert_eq!(shop.stations[0].work, Work::Unknown);
    let other = shop.begin_file("other.gcode", 3, None).unwrap();
    assert!(other > gone, "no number is used twice");
    shop.piece(other, 0, b"G28").unwrap();
    shop.end_file(other).unwrap();
    shop.add(package("Other", 1, vec![part("other", 1, &[other])]))
        .unwrap();
    shop.stations[0].spots[0].loaded = None;
    let without = shop.to_bytes();

    // With it again, all is as it was, but for what never was in the queue.
    let mut shop = again(&without, Store::Card(card.restart()));
    assert_eq!(shop.stations[0].spots[0].loaded, None);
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
        works.shop.stations[0].spots[0].loaded = Some(Material {
            kind: long.clone(),
            colour: long.clone(),
            finish: String::new(),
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

fn described(name: &str, slicing: &str, settings: &str) -> StationConfig {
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

    fn set_up(&mut self, i: Option<usize>, machine: StationConfig) -> Result<usize, NotSetUp> {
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
fn settings_go_by_the_hotend_that_is_there() {
    let mut works = bare(1, Store::Memory(Memory::new(1 << 20)));
    works.step();
    let usual = hs_cnc::setting(ENDER, "extruder", "sensor_type").unwrap();
    let both = format!("\n[hotends]\nusual: {usual}, 250\nhigh: PT1000, 415\n");
    let high = "[extruder]\nsensor_type: PT1000\nmax_temp: 415\n";
    let settings = format!("{ENDER}{both}{high}");
    let config = hs_cnc::Config::new(&settings);
    // The usual one's at 22 °C, as the other one's takes it.
    let says = |sensor: &str| {
        let text = settings.replace("sensor_type: PT1000", &format!("sensor_type: {sensor}"));
        hs_cnc::thermistor_of(&hs_cnc::Config::new(&text), "extruder").unwrap()
    };
    let odd = says("PT1000").read(says(usual).share_at(22.0));
    assert_eq!(hs_cnc::other_hotend(&config, odd), Some("usual"));
    // One that is not plugged in is none.
    assert_eq!(
        hs_cnc::other_hotend(&config, says("PT1000").read(1.0)),
        None
    );

    assert_eq!(works.set_up(None, described("Ada", "", &settings)), Ok(0));
    works.rigs[0].0.blocks[0].set(odd);
    let is = |w: &Works, key: &str| {
        let settings = &w.shop.stations[0].config.settings;
        hs_cnc::setting(settings, "extruder", key).map(String::from)
    };
    works.until(10, "it is found out", |w| {
        is(w, "sensor_type").as_deref() == Some(usual)
    });
    assert_eq!(is(&works, "max_temp").as_deref(), Some("250"));
    // It is ready then, and nobody has had to press anything.
    works.until(5, "it can be used", |w| {
        w.rigs[0].0.controller.status().state == State::Idle
    });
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
    let mut file = |only: &[usize]| {
        let id = works
            .shop
            .begin_file(
                "ring",
                text.len() as u32,
                Some(only.iter().map(|i| Which::here(*i)).collect()),
            )
            .unwrap();
        works.shop.piece(id, 0, text.as_bytes()).unwrap();
        works.shop.end_file(id).unwrap();
        id
    };
    let (first, last) = (file(&[0]), file(&[1, 2]));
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
            finish: String::new(),
        },
        Size {
            full: 335_000.0,
            weight: 2.98,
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
    assert_eq!(works.shop.code(4_006_381_333_931).unwrap().0.kind, "PETG");
    assert_eq!(works.shop.code(1), None);
    works.step();

    // With the first one gone, the others keep their numbers, so what is for them
    // stays theirs. What was only for the first is for nobody, and not for the next
    // machine either.
    works.until(20, "they rest", |w| {
        w.rigs.iter().all(|r| !r.0.controller.status().moving)
    });
    works
        .with(|shop, drives| shop.remove_machine(0, drives))
        .unwrap();
    let only: Vec<_> = works
        .shop
        .queue
        .files
        .iter()
        .map(|f| f.only.clone())
        .collect();
    let both = vec![Which::here(1), Which::here(2)];
    assert_eq!(only, [Some(vec![Which::here(0)]), Some(both)]);
    let settings = works.shop.stations[0].config.settings.clone();
    let read = StationConfig::read(
        "Di".into(),
        String::new(),
        String::new(),
        String::new(),
        (&*settings).into(),
    );
    let new = works.with(|shop, drives| shop.set_up_machine(None, read.unwrap(), drives));
    let new = new.unwrap();
    assert_eq!((new, works.shop.stations[new].no), (2, 3));
    let lone = works.shop.queue.packages.last().unwrap().parts[0].clone();
    assert_eq!(works.shop.best_fit(&lone), Fit::Never(Never::Sliced));

    // No more machines than the device can drive, whatever was kept.
    let mut small = Shop::new(Vec::new(), Store::Card(card));
    small.set_most_machines(1);
    assert!(small.restore_bytes(&kept));
    assert_eq!(small.stations.len(), 1);
}

/// Settings may be longer than a request.
#[test]
fn long_settings_come_in_pieces() {
    let mut works = bare(1, Store::Memory(Memory::new(1 << 20)));
    let mut say = |what: What| works.with(|shop, drives| ask(shop, drives, what));
    let half = ENDER.len() / 2;
    let piece = |settings: &str, before: usize| {
        What::SetUp(w::SetUp {
            settings: settings.into(),
            more: true,
            before: before as u32,
            ..w::SetUp::default()
        })
    };
    let last = |settings: &str, before: usize| {
        What::SetUp(w::SetUp {
            name: "Ada".into(),
            settings: settings.into(),
            before: before as u32,
            ..w::SetUp::default()
        })
    };
    let done = say(piece(&ENDER[..half], 0));
    // Something got lost: it begins again.
    assert_ne!(say(piece(&ENDER[half..], half + 1)), done);
    assert_eq!(say(piece(&ENDER[..9], 0)), done);
    assert_eq!(say(piece(&ENDER[9..half], 9)), done);
    assert_eq!(say(last(&ENDER[half..], half)), Said::Number(0));
    let settings = What::Settings(w::OfMachine { machine: 0 });
    assert_eq!(say(settings), Said::Text(ENDER.into()));
    // What came before is gone, and nobody can have more kept than there may be.
    assert!(!matches!(say(last(&ENDER[half..], half)), Said::Number(_)));
    let long = "#".repeat(60_000);
    assert_eq!(say(piece(&long, 0)), done);
    assert_ne!(say(piece(&long, 60_000)), done);
}

#[test]
fn setting_up_as_the_app_asks_for_it() {
    let mut works = bare(1, Store::Memory(Memory::new(1 << 20)));
    works.shop.set_most_kept(16_000);
    let set_up = |settings: &str| {
        What::SetUp(w::SetUp {
            machine: None,
            name: "Ada".into(),
            model: "Creality Ender-3".into(),
            cura: "creality_ender3".into(),
            slicing: "{}".into(),
            settings: settings.into(),
            ..w::SetUp::default()
        })
    };
    let mut say = |what: What| works.with(|shop, drives| ask(shop, drives, what));
    let wrong = say(set_up(
        &ENDER.replace("microsteps: 16\nrotation_distance: 8", ""),
    ));
    let missing = w::Wrong {
        section: "stepper_z".into(),
        key: "rotation_distance".into(),
        why: "missing".into(),
    };
    assert_eq!(wrong, Said::Wrong(missing));
    assert_eq!(say(set_up(ENDER)), Said::Number(0));
    assert_eq!(say(set_up(ENDER)), refused("one more"));
    let settings = What::Settings(w::OfMachine { machine: 0 });
    assert_eq!(say(settings), Said::Text(ENDER.into()));
    let all = works.with(look);
    for word in [
        "\"most\":1",
        "\"slicing\":\"{}\"",
        "\"own\":true",
        "\"pressed\":[0,0,0]",
    ] {
        assert!(all.contains(word), "{word} in {all}");
    }
    // Which way does it turn?
    let mut nudge = || {
        let nudge = Do::Nudge(w::OfMotor {
            motor: 2,
            by: 10.0,
            speed: 0.0,
        });
        works.with(|shop, drives| ask(shop, drives, command(0, nudge)))
    };
    assert_eq!(nudge(), DONE);
    assert_eq!(nudge(), refused("busy"));
    works.until(10, "it has moved", |w| {
        (w.rigs[0].0.motors.position()[2] - 10.0).abs() < 0.01
    });
}

#[test]
fn a_machine_has_its_macros() {
    let start = "\
[gcode_macro START]
variable_z: 0.2
gcode:
  {% set to = printer.save_variables.variables.nozzle|default(200) %}
  G28
  M83
  M109 S{to}
  G1 Z{z + params.LIFT|default(0)|float}
  SAVE_VARIABLE VARIABLE=nozzle VALUE={to + 1}
  {% if to > 201 %}
    { action_raise_error('that is <enough>') }
  {% endif %}
[save_variables]
";
    let mut works = bare(1, Store::Memory(Memory::new(1 << 20)));
    works.shop.set_most_kept(16_000);
    let set_up = |settings: &str, machine: Option<u32>| {
        What::SetUp(w::SetUp {
            machine,
            name: "Ada".into(),
            model: "Creality Ender-3".into(),
            cura: "creality_ender3".into(),
            slicing: "{}".into(),
            settings: settings.into(),
            ..w::SetUp::default()
        })
    };
    let mut say = |what: What| works.with(|shop, drives| ask(shop, drives, what));
    let whole = format!("{start}{ENDER}");
    let wrong = say(set_up(&whole.replace("{% endif %}", ""), None));
    assert_eq!(
        wrong,
        Said::Wrong(w::Wrong {
            section: "gcode_macro".into(),
            key: "[gcode_macro START]: line 9: there is no endif".into(),
            why: "macro".into(),
        })
    );
    assert_eq!(say(set_up(&whole, None)), Said::Number(0));
    let long = format!("{whole}#{}", "x".repeat(100_000));
    assert_ne!(say(set_up(&long, Some(0))), Said::Number(0));

    works.load(0, "PLA", "#ffffff");
    let head = "; filament_type = PLA\n; layer_height = 0.2\n; nozzle_diameter = 0.4\n";
    let job = format!("{head}START LIFT=0.1\nG1 X20 Y10 F9000\nG1 X60 E2 F3000\nG1 Z10\n");
    let id = works.file("one", &job);
    let parts = vec![part("one", 3, &[id])];
    works.shop.add(package("One", 1, parts)).unwrap();
    works.shop.clear(0, true);
    let ends = |works: &mut Works| {
        works.until(300, "it ends", |w| {
            matches!(w.shop.stations[0].work, Work::Done(..))
        });
        let Work::Done(_, ended) = works.shop.stations[0].work else {
            unreachable!()
        };
        ended
    };
    assert_eq!(ends(&mut works), Ended::Done);
    // What it has saved is there after a restart, and the next job goes by it.
    let kept = works.shop.to_bytes();
    let mut again = Shop::new(Vec::new(), works.shop_files());
    again.set_most_machines(1);
    assert!(again.restore_bytes(&kept));
    let saved = b"{'nozzle': 201}";
    let again = again.to_bytes();
    assert!(
        [kept, again]
            .iter()
            .all(|all| all.windows(saved.len()).any(|w| w == saved))
    );
    works.shop.clear(0, true);
    assert_eq!(ends(&mut works), Ended::Done);
    works.shop.clear(0, true);
    assert_eq!(ends(&mut works), Ended::Failed(Trouble::Macro, 4));
    let all = works.with(look);
    let said = "\"said\":\"START: line 9: that is \\u003cenough>\"";
    assert!(all.contains(said), "{all}");
}

#[test]
fn a_macro_asks_a_person_something() {
    let asks = "\
[gcode_macro ASKS]
gcode:
  RESPOND TYPE=command MSG=\"action:prompt_begin Is it <empty>?\"
  RESPOND TYPE=command MSG=\"action:prompt_text Look at it.\"
  RESPOND TYPE=command MSG=\"action:prompt_button Yes|ANSWERED|primary\"
  RESPOND TYPE=command MSG=\"action:prompt_show\"
[gcode_macro ANSWERED]
gcode:
  RESPOND TYPE=command MSG=\"action:prompt_end\"
[respond]
";
    let mut works = bare(1, Store::Memory(Memory::new(1 << 20)));
    let set_up = What::SetUp(w::SetUp {
        machine: None,
        name: "Ada".into(),
        model: "Creality Ender-3".into(),
        cura: "creality_ender3".into(),
        slicing: "{}".into(),
        settings: format!("{asks}{ENDER}"),
        ..w::SetUp::default()
    });
    let said = works.with(|shop, drives| ask(shop, drives, set_up));
    assert_eq!(said, Said::Number(0));
    let prompt = "\"prompt\":{\"title\":\"Is it \\u003cempty>?\",\"texts\":[\"Look at it.\"],\
        \"buttons\":[{\"label\":\"Yes\",\"does\":\"ANSWERED\",\"style\":\"primary\"}]}";
    assert!(!works.with(look).contains("\"prompt\""));
    for (line, is_there) in [("ASKS", true), ("ANSWERED", false)] {
        let what = Some(w::CommandWhat::Say(line.into()));
        let tell = What::Command(w::Command { machine: 0, what });
        let said = works.with(|shop, drives| ask(shop, drives, tell));
        assert!(!matches!(said, Said::Wrong(_)), "{said:?}");
        (0..500).for_each(|_| works.step());
        let all = works.with(look);
        assert_eq!(all.contains(prompt), is_there, "{all}");
    }
}

#[test]
fn what_is_out_of_the_nozzle_is_changed_cold() {
    let macros = "\
[gcode_macro EMPTY_NOZZLE]
gcode:
  {% if printer.home_secure.pulled|default(0) < 20 %}
  M109 S{params.S|default(printer.home_secure.hot)}
  M83
  G1 E-30 F2400
  FILAMENT_PULLED LENGTH=30
  M104 S0
  {% endif %}
[save_variables]
";
    let mut works = bare(1, Store::Memory(Memory::new(1 << 20)));
    let set_up = What::SetUp(w::SetUp {
        machine: None,
        name: "Ada".into(),
        model: "Creality Ender-3".into(),
        cura: "creality_ender3".into(),
        slicing: "{}".into(),
        settings: format!("{macros}{ENDER}"),
        ..w::SetUp::default()
    });
    assert_eq!(
        works.with(|shop, drives| ask(shop, drives, set_up)),
        Said::Number(0)
    );
    works.load(0, "PLA", "#ffffff");
    let head = "; filament_type = PLA\n; layer_height = 0.2\n; nozzle_diameter = 0.4\n";
    let job =
        format!("{head}G28\nM83\nM109 S205\nG1 X20 Y10 Z0.2 F9000\nG1 X60 E2 F3000\nM104 S0\n");
    let id = works.file("one", &job);
    works
        .shop
        .add(package("One", 1, vec![part("one", 1, &[id])]))
        .unwrap();
    works.shop.clear(0, true);
    works.until(300, "it is printed", |w| {
        matches!(w.shop.stations[0].work, Work::Done(..))
    });
    let back = |w: &Works| w.rigs[0].0.controller.status().pulled.by[0];
    assert_eq!(back(&works), 30.0);
    let kept = |w: &Works, what: &str| {
        let kept = w.shop.to_bytes();
        kept.windows(what.len()).any(|w| w == what.as_bytes())
    };
    (0..200).for_each(|_| works.step());
    assert!(kept(&works, "'filament_pulled': [30.0, "));

    // Nothing gets hot until the new one is there.
    works.shop.clear(0, true);
    works.rigs[0].0.blocks[0].set(25.0);
    let step = |w: &Works| w.shop.stations[0].guide.as_ref().map(|g| g.step);
    let petg = Material {
        kind: "PETG".into(),
        ..works.shop.stations[0].spots[0].loaded.clone().unwrap()
    };
    assert!(works.with(|shop, d| shop.change_material(0, Some(petg.clone()), d[0])));
    let before = works.rigs[0].0.position()[3];
    works.until(60, "the old is out", |w| step(w) == Some(Step::TakeAway));
    let out = works.rigs[0].0.position()[3] - before;
    println!("{out} mm at {} C", works.rigs[0].0.blocks[0].now);
    assert!(out < -20.0 && works.rigs[0].0.blocks[0].now < 40.0);
    assert!(works.with(|shop, d| shop.guide_done(0, d[0])));
    works.until(120, "hot enough for the new", |w| {
        step(w) == Some(Step::PushIn)
    });
    assert!(works.with(|shop, d| shop.guide_done(0, d[0])));
    works.until(120, "it comes out", |w| step(w) == Some(Step::Look));
    assert_eq!(back(&works), 0.0);
    assert!(works.with(|shop, d| shop.guide_done(0, d[0])));
    works.until(120, "it is back from the nozzle", |w| back(w) == 30.0);
}

/// `ENDER`'s hot end on a machine that moves in another way.
fn moved_by(steppers: &str) -> String {
    let rest = ENDER.find("[extruder]").unwrap();
    let rest = ENDER[rest..].replace("kinematics", "#");
    format!("{rest}\n{steppers}")
}

#[test]
fn a_round_bed_has_no_corners() {
    let delta = moved_by(
        "[printer]\nkinematics: delta\nmax_velocity: 300\nmax_accel: 3000\ndelta_radius: 100\n\
         print_radius: 90\n[stepper_a]\nmicrosteps: 16\nrotation_distance: 32\nhoming_speed: 60\n\
         position_endstop: 250\narm_length: 215\n[stepper_b]\nmicrosteps: 16\n\
         rotation_distance: 32\n[stepper_c]\nmicrosteps: 16\nrotation_distance: 32\n",
    );
    let mut works = bare(2, Store::Memory(Memory::new(1 << 20)));
    assert_eq!(works.set_up(None, described("Dee", "", &delta)), Ok(0));
    let shape = works.shop.stations[0].config.can.shape;
    assert_eq!(shape, Shape::Round(90.0));
    works.load(0, "PLA", "#ffffff");
    works.shop.clear(0, true);
    // 80 mm each way is on a square of 180 mm, but 113 mm from the middle.
    let wide = works.file("wide.gcode", &gcode("PLA", 0.2, 80));
    let small = works.file("small.gcode", &gcode("PLA", 0.2, 50));
    let add = |works: &mut Works, name, file| {
        let one = package(name, 1, vec![part(name, 1, &[file])]);
        works.shop.add(one).unwrap()
    };
    add(&mut works, "wide", wide);
    let id = add(&mut works, "small", small);
    works.until(
        100,
        "the small one is done",
        |w| matches!(w.shop.stations[0].work, Work::Done(job, Ended::Done) if job.package == id),
    );
    let all = works.with(look);
    assert!(all.contains("\"round\":90,"), "{all}");
    // One with corners takes the other.
    works.set_up(None, described("Ada", "", ENDER)).unwrap();
    works.load(1, "PLA", "#ffffff");
    works.shop.clear(1, true);
    works.until(100, "Ada makes it", |w| {
        matches!(w.shop.stations[1].work, Work::Done(_, Ended::Done))
    });
}

fn belt() -> String {
    moved_by(
        "[printer]\nkinematics: corexy\nmax_velocity: 200\nmax_accel: 1500\n[stepper_x]\n\
         microsteps: 16\nrotation_distance: 40\nposition_endstop: 0\nposition_max: 220\n\
         homing_speed: 50\n[stepper_y]\nmicrosteps: 16\nrotation_distance: 40\n\
         position_endstop: 0\nposition_max: 240\nhoming_speed: 50\n[stepper_z]\nmicrosteps: 16\n\
         rotation_distance: 8\nposition_endstop: 0\nposition_max: 20000000\n[home_secure]\nbelt_clear: 250\n",
    )
}

#[test]
fn a_person_can_start_every_print() {
    let mut works = bare(1, Store::Memory(Memory::new(1 << 20)));
    works.set_up(None, described("Bea", "", &belt())).unwrap();
    let id = red(&mut works, Some(END + 1.0));
    assert!(works.shop.is_loaded(0, 0, Some(id)));
    let on = |works: &mut Works, what: On| works.with(|shop, d| ask(shop, d, filament(0, what)));
    assert_eq!(on(&mut works, On::ByHand(true)), DONE);
    assert_eq!(
        on(&mut works, On::Go),
        refused("not now"),
        "there is nothing yet"
    );
    works.shop.clear(0, true);
    let file = works.file(
        "ring.gcode",
        &gcode("PLA", 0.2, 40).replace("G28", "G28 X Y"),
    );
    works
        .shop
        .add(package("Rings", 3, vec![part("ring", 1, &[file])]))
        .unwrap();
    works.step();
    // First it asks for enough filament, as somebody is there.
    assert!(works.shop.stations[0].wants.is_some());
    works.shop.set_left(id, Some(50_000.0));
    works.step();
    assert!(works.shop.stations[0].wants.is_none() && works.shop.stations[0].next.is_some());
    let wait = |works: &mut Works| {
        for _ in 0..5000 {
            works.step();
        }
    };
    wait(&mut works);
    assert_eq!(works.shop.stations[0].work, Work::Clear);
    assert_eq!(on(&mut works, On::Go), DONE);
    works.until(200, "the first is made", |w| {
        matches!(w.shop.stations[0].work, Work::Done(_, Ended::Done))
    });
    // It stays on the belt until somebody has seen it, and the next is theirs to start.
    let along = works.rigs[0].0.position()[2];
    wait(&mut works);
    assert!(matches!(works.shop.stations[0].work, Work::Done(..)));
    assert!((works.rigs[0].0.position()[2] - along).abs() < 0.01);
    let good = What::Clear(w::Clear {
        machine: 0,
        good: true,
    });
    assert_eq!(works.with(|shop, d| ask(shop, d, good)), DONE);
    works.until(60, "it has gone off", |w| w.shop.stations[0].next.is_some());
    assert!(works.rigs[0].0.position()[2] > along + 249.0);
    wait(&mut works);
    assert_eq!(works.shop.stations[0].work, Work::Clear);

    // That is kept. By itself it does the rest, with what little there is on the roll.
    works.shop.set_left(id, Some(END + 1.0));
    let kept = works.shop.to_bytes();
    let mut again = bare(1, Store::Memory(Memory::new(1 << 20)));
    assert!(again.shop.restore_bytes(&kept) && again.shop.stations[0].by_hand);
    assert_eq!(on(&mut works, On::ByHand(false)), DONE);
    works.until(600, "the roll is empty", |w| {
        w.rigs[0].status().state == State::Waiting(Reason::Low)
    });
    assert!(works.with(|shop, d| shop.carry_on(0, d[0])));
    works.until(600, "all are made", |w| {
        w.shop.queue.packages.iter().all(|p| p.parts[0].made == 3)
    });
}

#[test]
fn a_belt_clears_itself() {
    let mut works = bare(1, Store::Memory(Memory::new(1 << 20)));
    works.set_up(None, described("Bea", "", &belt())).unwrap();
    works.load(0, "PLA", "#ffffff");
    works.shop.clear(0, true);
    let file = works.file(
        "ring.gcode",
        &gcode("PLA", 0.2, 40).replace("G28", "G28 X Y"),
    );
    let id = works
        .shop
        .add(package("Rings", 3, vec![part("ring", 1, &[file])]))
        .unwrap();
    // Nobody comes by.
    works.until(600, "all three are made", |w| {
        w.shop
            .queue
            .packages
            .iter()
            .all(|p| p.id != id || p.parts[0].made == 3)
    });
    works.until(60, "the belt is clear", |w| {
        w.shop.stations[0].work == Work::Clear && !w.rigs[0].0.controller.status().moving
    });
    // Each went to 10 mm, and 250 further.
    let along = works.rigs[0].0.position()[2];
    assert!((along - 5.0 - 780.0).abs() < 0.5, "{along}");

    // What was cancelled a person has to look at; then the belt takes it away.
    let file = works.file(
        "ring.gcode",
        &gcode("PLA", 0.2, 40).replace("G28", "G28 X Y"),
    );
    let ring = package("Ring", 1, vec![part("ring", 1, &[file])]);
    works.shop.add(ring).unwrap();
    works.until(100, "it starts", |w| {
        w.rigs[0].0.position()[2] > along + 0.1
    });
    works.rigs[0].command(Command::Cancel).unwrap();
    works.until(60, "it is cancelled", |w| {
        matches!(w.shop.stations[0].work, Work::Done(_, Ended::Cancelled))
    });
    let before = works.rigs[0].0.position()[2];
    let bad = What::Clear(w::Clear {
        machine: 0,
        good: false,
    });
    assert_eq!(works.with(|shop, drives| ask(shop, drives, bad)), DONE);
    works.until(60, "it moves on", |w| {
        !w.rigs[0].0.controller.status().moving && w.rigs[0].0.position()[2] > before + 249.0
    });
}

#[test]
fn a_laser_waits_for_somebody_who_stays_with_it() {
    let mut works = Works::new(vec![mill(), laser()]);
    let sign = |s: u32| {
        format!(
            "; LightBurn 1.7.03\nG21 G90\nM4\nG0 X10 Y10\nG1 X90 S{s} F6000\nG1 Y60\nG1 X10\n\
             G1 Y10\nG1 S0\nM5\nG0 X0 Y0\nM2\n"
        )
    };
    let good = works.file("sign", &sign(800));
    // Written for one whose full power is another number.
    let strong = works.file("strong", &sign(20_000));
    let pocket = works.file("pocket", "M3 S9000\nG0 Z5\nG1 X9 Z-3 F300\nM5\n");
    for (name, file) in [("strong", strong), ("sign", good), ("pocket", pocket)] {
        let part = part(name, 1, &[file]);
        works.shop.add(package(name, 1, vec![part])).unwrap();
    }
    let why = |works: &Works, k: usize| works.shop.best_fit(&works.shop.queue.packages[k].parts[0]);
    assert_eq!(why(&works, 0), Fit::Never(Never::Spindle));
    works.shop.clear(0, true);
    works.shop.clear(1, true);
    works.step();
    let made = |works: &mut Works, i: usize| match works.shop.stations[i].work {
        Work::SetUp(job) => works.shop.queue.part(&job).unwrap().name.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        [made(&mut works, 0), made(&mut works, 1)],
        ["pocket", "sign"]
    );

    let start = |works: &mut Works| works.with(|shop, drives| shop.set_up(1, drives[1]));
    let frame = |works: &mut Works| works.with(|shop, drives| shop.frame(1, drives[1]));
    assert_eq!(start(&mut works), Err(Refusal::NotHomed));
    let ask = |works: &mut Works, command| works.with(|_, drives| drives[1].command(command));
    ask(&mut works, Command::Home([true; 3])).unwrap();
    let rests = |w: &Works| w.rigs[1].status().state == State::Idle && !w.rigs[1].status().moving;
    works.until(60, "it is home", |w| {
        rests(w) && w.rigs[1].status().homed == [true; 3]
    });
    // Too far to the right for it.
    ask(&mut works, Command::Jog([330.0, 40.0, 0.0], 100.0)).unwrap();
    works.until(30, "it is there", rests);
    ask(&mut works, Command::Zero([true, true, false])).unwrap();
    assert_eq!(frame(&mut works), Err(Refusal::OutOfBounds));
    assert_eq!(start(&mut works), Err(Refusal::OutOfBounds));
    ask(&mut works, Command::Jog([-300.0, 0.0, 0.0], 100.0)).unwrap();
    works.until(30, "it is back", rests);
    ask(&mut works, Command::Zero([true, true, false])).unwrap();
    frame(&mut works).unwrap();
    works.until(30, "it has been round", rests);
    works.rigs[1].0.open = true;
    works.step();
    assert_eq!(start(&mut works), Err(Refusal::Open));
    assert!(matches!(works.shop.stations[1].work, Work::SetUp(_)));
    works.rigs[1].0.open = false;
    works.step();
    start(&mut works).unwrap();
    works.until(60, "it is cut", |w| {
        matches!(w.shop.stations[1].work, Work::Done(_, Ended::Done))
    });
    // The next one waits for somebody again.
    works.shop.clear(1, false);
    for _ in 0..300 {
        works.step();
    }
    assert!(matches!(works.shop.stations[1].work, Work::SetUp(_)));
}

#[test]
fn a_needle_waits_for_boards_and_tapes() {
    let mut works = Works::new(vec![printer("Ada", 250.0, 100), mill(), needle()]);
    works.load(0, "PLA", "#ffffff");
    let job = |x: u32| {
        format!(
            "; for a needle\n; tool 1 = 1 × 10k\nG21\nG90\nM82\nG92 E0\nG1 Z20 F6000\nG1 X{x} Y10 F6000\n\
             G1 Z2 F900\nG4 P100\nG1 Z20\nG1 X50 Y40 E90 F6000\nG1 Z3 F900\nG1 Z20\nM2\n"
        )
    };
    let far = works.file("far", &job(290));
    works
        .shop
        .add(package("far", 1, vec![part("far", 1, &[far])]))
        .unwrap();
    (0..3).for_each(|i| assert!(works.shop.clear(i, true)));
    for _ in 0..200 {
        works.step();
    }
    // Neither the printer nor the mill has anything to do with it.
    assert!(matches!(works.shop.stations[0].work, Work::Clear));
    assert!(matches!(works.shop.stations[1].work, Work::Clear));
    assert!(matches!(works.shop.stations[2].work, Work::SetUp(_)));
    let start = |works: &mut Works| works.with(|shop, drives| shop.set_up(2, drives[2]));
    let ask = |works: &mut Works, command| works.with(|_, drives| drives[2].command(command));
    let rests = |w: &Works| w.rigs[2].status().state == State::Idle && !w.rigs[2].status().moving;
    assert_eq!(start(&mut works), Err(Refusal::NotHomed));
    ask(&mut works, Command::Home([true; 3])).unwrap();
    works.until(60, "it is home", |w| {
        rests(w) && w.rigs[2].status().homed == [true; 3]
    });
    // With the zero here it would run out of room on the way to a tape.
    ask(&mut works, Command::Jog([20.0, 20.0, 0.0], 60.0)).unwrap();
    works.until(30, "it is there", rests);
    ask(&mut works, Command::Jog([0.0, 0.0, -50.0], 20.0)).unwrap();
    works.until(30, "it is down", rests);
    ask(&mut works, Command::Zero([true; 3])).unwrap();
    assert_eq!(start(&mut works), Err(Refusal::OutOfBounds));
    ask(&mut works, Command::Jog([-15.0, 0.0, 0.0], 60.0)).unwrap();
    works.until(30, "it is back", rests);
    ask(&mut works, Command::Zero([true; 3])).unwrap();
    start(&mut works).unwrap();
    works.until(90, "it is done", |w| {
        matches!(w.shop.stations[2].work, Work::Done(_, Ended::Done))
    });
    assert!((works.rigs[2].0.position()[3] - 90.0).abs() < 0.2);
}

#[test]
fn one_machine_prints_and_cuts() {
    let mut works = Works::new(vec![mixed(), mill()]);
    works.load(0, "PLA", "#ffffff");
    let plate = works.file("plate", &gcode("PLA", 0.2, 50));
    let sign = "G21 G90\nM4\nG0 X10 Y10\nG1 X40 S800 F6000\nG1 Y40\nM5\nM2\n";
    let sign = works.file("sign", sign);
    let pocket = works.file("pocket", "M3 S9000\nG0 Z5\nG1 X9 Z-3 F300\nM5\n");
    for (name, file) in [("plate", plate), ("sign", sign), ("pocket", pocket)] {
        let part = part(name, 1, &[file]);
        works.shop.add(package(name, 1, vec![part])).unwrap();
    }
    for i in 0..3 {
        let part = &works.shop.queue.packages[i].parts[0];
        assert_eq!(works.shop.best_fit(part), Fit::Ready, "{i}");
    }
    works.shop.clear(0, true);
    // A print begins by itself, whatever else the machine can do.
    works.until(600, "it is printed", |w| {
        matches!(w.shop.stations[0].work, Work::Done(_, Ended::Done))
    });
    assert_eq!(works.rigs[0].status().tool, Kind::Printer);

    works.shop.clear(0, true);
    works.until(10, "it waits for somebody", |w| {
        matches!(w.shop.stations[0].work, Work::SetUp(_))
    });
    let status = works.rigs[0].status();
    // On the same places of the bed as the print.
    assert_eq!((status.tool, status.zero), (Kind::Laser, [-32.0, 8.0, 0.0]));
    // Somebody warms the print head up all the same. Then it is set up for the laser again.
    works
        .with(|_, drives| drives[0].command(Command::Heat(NOZZLE, 210.0)))
        .unwrap();
    assert_eq!(works.rigs[0].status().tool, Kind::Printer);
    let start = |works: &mut Works| works.with(|shop, drives| shop.set_up(0, drives[0]));
    // From there the head would have to go further to the left than it can.
    assert_eq!(start(&mut works), Err(Refusal::OutOfBounds));
    assert_eq!(works.rigs[0].status().tool, Kind::Laser);
    works.with(|_, drives| {
        drives[0]
            .command(Command::Jog([60.0, 60.0, 0.0], 100.0))
            .unwrap();
    });
    let rests = |w: &Works| !w.rigs[0].status().moving;
    works.step();
    works.until(30, "it is there", rests);
    works
        .with(|_, drives| drives[0].command(Command::Zero([true, true, false])))
        .unwrap();
    start(&mut works).unwrap();
    works.until(900, "it is cut", |w| {
        matches!(w.shop.stations[0].work, Work::Done(_, Ended::Done))
    });
    assert_eq!(works.rigs[0].0.let_out, 0);
}

#[test]
fn a_printer_that_was_not_pushed_to_its_corner_waits_for_that() {
    let mut works = Works::new(vec![by_hand()]);
    works.load(0, "PLA", "#ffffff");
    let plate = works.file("plate", &gcode("PLA", 0.2, 50));
    let plate = part("plate", 2, &[plate]);
    works.shop.add(package("plate", 1, vec![plate])).unwrap();
    works.shop.clear(0, true);
    for _ in 0..300 {
        works.step();
    }
    // It says what it would make, and does not begin.
    let station = &works.shop.stations[0];
    assert!(station.next.is_some() && station.work == Work::Clear);
    assert!(works.rigs[0].status().lost);
    assert!(works.rigs[0].0.push([0.0, 0.0, 30.0]));
    let here = works.with(|_, drives| drives[0].command(Command::Here));
    assert_eq!(here, Ok(()));
    let printed = |w: &Works| matches!(w.shop.stations[0].work, Work::Done(_, Ended::Done));
    works.until(600, "it prints by itself", printed);
    // And the next one too: it still knows where it is.
    works.shop.clear(0, true);
    works.until(600, "so does the next", printed);
}

/// Nothing is loaded into a machine without a print head, and it makes what needs none.
#[test]
fn a_machine_without_a_print_head_only_moves() {
    const STILL: &str = "[printer]\nkinematics: none\nmax_velocity: 300\nmax_accel: 3000\n[manual_stepper arm]\nstep_pin: gpio7\ndir_pin: gpio8\nrotation_distance: 40\nmicrosteps: 16\nvelocity: 7\naccel: 500\n";
    let mut works = bare(1, Store::Memory(Memory::new(1 << 20)));
    works.step();
    let read = |settings: &str| {
        let none = String::new;
        StationConfig::read("Arm".into(), none(), none(), none(), settings.into()).unwrap()
    };
    works.set_up(None, read(STILL)).unwrap();
    let config = &works.shop.stations[0].config;
    assert!(!config.can.has_head());
    assert_eq!(config.moves, "none");
    works.shop.clear(0, true);
    // No filament, and no head to put it in.
    assert!(!works.with(|shop, drives| shop.change_roll(0, 0, None, drives[0])));
    let ring = works.file("ring.gcode", &gcode("PLA", 0.2, 40));
    let ring = package("Ring", 1, vec![part("ring", 1, &[ring])]);
    let ring = works.shop.add(ring).unwrap();
    let part_of = |works: &Works| works.shop.queue.packages[0].parts[0].clone();
    assert_eq!(
        works.shop.best_fit(&part_of(&works)),
        Fit::Never(Never::Nozzle)
    );
    works.shop.remove(ring);
    let moves = "G28\nG1 X20 Y20 Z10 F6000\nMANUAL_STEPPER STEPPER=arm MOVE=5\nG4 P500\n";
    let moves = works.file("moves.gcode", moves);
    let moves = package("Moves", 1, vec![part("moves", 1, &[moves])]);
    works.shop.add(moves).unwrap();
    assert_eq!(works.shop.best_fit(&part_of(&works)), Fit::Ready);
    works.until(100, "it starts", |w| {
        matches!(w.shop.stations[0].work, Work::Making(_))
    });
    works.until(100, "it is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(..))
    });
}
