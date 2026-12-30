// SPDX-License-Identifier: AGPL-3.0-or-later

//! Several filaments: in one print, and in one printer.

mod works;

use hs_cnc::{Command, Ended, Reason, State};
use hs_shop::{
    Can, Fit, Material, Needs, Never, NewRoll, On, Ons, RollId, Scanner, StationConfig, Step,
    Store, Strand, Which, Wish, Work, fit,
};
use motion_sim::machine::{HEADS, Machine, printer_profile};
use works::{Card, Works, package, part, printer};

fn of(kind: &str, colour: &str) -> Material {
    Material {
        kind: kind.into(),
        colour: colour.into(),
        finish: String::new(),
    }
}

const RED: &str = "#ff0000";
const BLUE: &str = "#0000ff";
const WHITE: &str = "#ffffff";

/// A print in two colours: number 1 of the list first, then number 0, and again.
fn two_colours(first: &str, second: &str) -> String {
    format!(
        "; filament_type = PLA;PLA;PETG\n; filament_colour = {second};{first};#00ff00\n; layer_height = 0.2\n\
         G28\nM83\nM104 T0 S200\nM109 T1 S200\nM109 T0 S200\nG1 Z0.2 F600\nG1 X10 Y10 F9000\n\
         T1\nG1 X60 E3 F3000\nT0\nG1 Y60 E1\nT1\nG1 X10 E3\nT0\nG1 Y10 E1\nG1 Z10\n\
         ; filament used [mm] = 2.0, 6.0, 0\n"
    )
}

fn scan(text: &str) -> Needs {
    let mut scanner = Scanner::new();
    scanner.feed(text.as_bytes());
    scanner.finish()
}

#[test]
fn a_file_says_what_it_prints_with() {
    let needs = scan(&two_colours(RED, BLUE));
    let strand = |no, colour, length| Strand {
        no,
        material: of("PLA", colour),
        length,
    };
    assert_eq!(needs.filaments, [strand(1, RED, 6.0), strand(0, BLUE, 2.0)]);
    assert_eq!((needs.changes, needs.version), (3, 5));
    assert_eq!(needs.material, of("PLA", RED));
    // One that only comes up, and one that a line is wiped with before anybody says which.
    let needs = scan(
        "; filament_type = PLA;PETG;ABS\nM83\nG1 X10 E1 F1200\nT2\nT1\nG1 X20 E1\nG1 X30 E1\n",
    );
    let used: Vec<_> = needs.filaments.iter().map(|s| s.no).collect();
    assert_eq!(used, [2, 1]);
    let needs = scan("; filament_type = PLA;PETG\nM83\nT0\nT1\nG1 X20 E1 F1200\nG1 X30 E1\n");
    assert_eq!((needs.filaments.len(), needs.version), (1, 0));
    assert_eq!(needs.material.kind, "PETG");
    assert!(scan("M83\nG1 X20 E1 F1200\n").filaments.is_empty());
}

fn on<'a>(all: &'a [(Option<Material>, Option<f32>, bool)]) -> Ons<'a> {
    let one = |(loaded, left, alone): &'a (Option<Material>, Option<f32>, bool)| On {
        loaded: loaded.as_ref(),
        left: *left,
        alone: *alone,
        at: None,
    };
    Ons {
        first: one(&all[0]),
        more: all[1..].iter().map(one).collect(),
    }
}

#[test]
fn each_filament_has_a_place_or_is_asked_for() {
    let can: Can = printer("Ada", 250.0, 100).can;
    let needs = scan(&two_colours(RED, BLUE));
    let wish = Wish::default();
    let fits = |all: &[(Option<Material>, Option<f32>, bool)], wish: &Wish| {
        fit(&needs, wish, Which::here(0), &can, &on(all), false)
    };
    let red = (Some(of("PLA", RED)), None, false);
    let blue = (Some(of("PLA", BLUE)), None, false);
    let white = (Some(of("PLA", WHITE)), None, false);
    let empty = (None, None, false);
    assert_eq!(fits(&[blue.clone(), red.clone()], &wish), Fit::Ready);
    // The slicer's red is hardly ever that of the roll.
    let dark = (Some(of("PLA", "#e01818")), None, false);
    assert_eq!(fits(&[blue.clone(), dark], &wish), Fit::Ready);
    let lacks = |material: &str| Fit::Load(of("PLA", material));
    assert_eq!(fits(&[white.clone(), red.clone()], &wish), lacks(BLUE));
    assert_eq!(fits(&[empty.clone(), empty.clone()], &wish), lacks(RED));
    let few = (Some(of("PLA", BLUE)), Some(3001.0), false);
    assert_eq!(fits(&[few, red.clone()], &wish), lacks(BLUE));
    let enough = (Some(of("PLA", BLUE)), Some(3003.0), false);
    assert_eq!(fits(&[enough, red.clone()], &wish), Fit::Ready);
    // What does not go together with the others.
    let holder = (Some(of("PLA", BLUE)), None, true);
    assert_eq!(
        fits(&[red.clone(), empty, holder.clone()], &wish),
        lacks(BLUE)
    );
    let never = Fit::Never(Never::Filaments);
    assert_eq!(fits(&[red.clone(), holder.clone()], &wish), never);
    // One place: only if somebody is there for it.
    assert_eq!(fits(std::slice::from_ref(&red), &wish), never);
    let by_hand = Wish {
        by_hand: true,
        ..Wish::default()
    };
    assert_eq!(fits(std::slice::from_ref(&red), &by_hand), Fit::Ready);
    assert_eq!(fits(std::slice::from_ref(&blue), &by_hand), lacks(RED));
    let empty = (None, None, false);
    for all in [
        &[red.clone(), holder.clone()][..],
        &[red.clone(), empty.clone(), holder.clone()],
    ] {
        assert_eq!(fits(all, &by_hand), Fit::Ready);
    }
    // Rather loaded where nobody has to change it, as long as there is such a place.
    let other = (Some(of("PLA", WHITE)), None, true);
    assert_eq!(fits(&[red.clone(), other.clone()], &by_hand), lacks(BLUE));
    assert_eq!(fits(&[red.clone(), empty, other], &by_hand), lacks(BLUE));
    // In other colours than the slicer's.
    let other = Wish {
        each: vec![of("", ""), of("PLA", WHITE)],
        ..Wish::default()
    };
    assert_eq!(fits(&[red, white], &other), Fit::Ready);
}

#[test]
fn two_of_the_same_share_a_roll_if_they_have_to() {
    let can = printer("Ada", 250.0, 100).can;
    let needs = scan(&two_colours(RED, RED));
    let wish = Wish::default();
    let red = |left| (Some(of("PLA", RED)), left, false);
    let fits = |all: &[_]| fit(&needs, &wish, Which::here(0), &can, &on(all), false);
    assert_eq!(fits(&[red(None)]), Fit::Ready);
    assert_eq!(fits(&[red(Some(3010.0))]), Fit::Ready);
    assert_eq!(fits(&[red(Some(3007.0))]), Fit::Load(of("PLA", RED)));
}

fn config(settings: &str) -> StationConfig {
    let name = |text: &str| String::from(text);
    StationConfig::read(name("Ida"), name(""), name(""), name(""), settings.into()).unwrap()
}

fn with_heads() -> Works {
    let mut works = Works::new(vec![printer("Ida", 250.0, 100)]);
    works.shop.stations[0] = hs_shop_station(config(HEADS));
    works.step();
    works.rigs[0].0.blocks[2] = hs_cnc::Block::new(5.0, 0.012);
    works.rigs[0].0.fed = true;
    works
}

fn hs_shop_station(config: StationConfig) -> hs_shop::Station {
    hs_shop::Shop::new(vec![config], hs_shop::Memory::new(0))
        .stations
        .remove(0)
}

fn roll(works: &mut Works, colour: &str) -> RollId {
    let new = NewRoll {
        left: Some(100_000.0),
        ..NewRoll::default()
    };
    works.shop.add_roll(of("PLA", colour), new)
}

fn step_of(works: &Works) -> Option<Step> {
    works.shop.stations[0].guide.as_ref().map(|g| g.step)
}

/// Does what the guide asks for, until it is over.
fn follow(works: &mut Works) {
    while let Some(step) = step_of(works) {
        works.until(200, &format!("{:?}", works.shop.stations[0].guide), |w| {
            w.shop.stations[0].guide.as_ref().is_none_or(|g| g.waits())
        });
        if step_of(works).is_some() {
            assert!(works.with(|shop, d| shop.guide_done(0, d[0])), "{step:?}");
        }
        works.step();
    }
}

#[test]
fn a_palette_is_told_what_there_is_and_the_print_waits_for_it() {
    let mut works = Works::new(vec![printer("Ida", 250.0, 100)]);
    let one = HEADS.split("[extruder1]").next().unwrap();
    let config = config(&format!("{one}\n[palette2]\nserial: usb\n"));
    works.shop.stations[0] = hs_shop_station(config);
    works.shop.stations[0].by_hand = true;
    works.load(0, "PLA", RED);
    works.step();
    let text = "O21 D0014\nO22 D1a2b\nO1 Dflag D00c8\nG28\nM83\nM109 S200\nG1 X10 Y10 F9000\nG1 X60 E3 F3000\n\
                O31 D3f800000\nG1 Y60 E3\nO9\nG1 Z10 F600\n";
    let file = works.file("a flag.mcf.gcode", text);
    let parts = vec![part("a flag.mcf", 1, &[file])];
    works.shop.add(package("Flag", 1, parts)).unwrap();
    works.shop.clear(0, true);

    // It says that it is there as often as it is asked.
    let tends = |works: &mut Works, until: &str| {
        let mut told = String::new();
        for _ in 0..60_000 {
            works.step();
            let wire = &mut works.rigs[0].2;
            let new = core::mem::take(&mut wire.1);
            if new.contains("O99") {
                wire.0.extend(b"O99\n");
            }
            told += &new;
            if told.contains(until) {
                return told;
            }
        }
        panic!("never told {until}: {told}");
    };
    let connects = works.with(|shop, d| shop.tell(0, "PALETTE_CONNECT", d[0]));
    assert_eq!(connects, Ok(()));
    tends(&mut works, "O50");
    works.rigs[0].2.0.extend(b"O50\n");
    let told = tends(&mut works, "O52");
    assert!(told.contains("O51 Da_flag.mcf.gcode\n"), "{told}");
    let is_making = |w: &Works| matches!(w.shop.stations[0].work, Work::Making(_));
    assert!(!is_making(&works));

    // Somebody chooses it there.
    works.rigs[0].2.0.extend(b"O53 D1 D0\n");
    tends(&mut works, "O1 Dflag D00c8\n");
    let state = |w: &Works| w.rigs[0].0.controller.status().state;
    assert!(is_making(&works));
    // It waits for the first filament to be there.
    for _ in 0..500 {
        works.step();
    }
    assert!(
        matches!(state(&works), State::Waiting(_)),
        "{:?}",
        state(&works)
    );
    works.rigs[0].2.0.extend(b"O20 D0\nO97 U25 D0 D1\nO40\n");
    let told = tends(&mut works, "O31\n");
    assert!(told.contains("O21 D0014\n"), "{told}");
    tends(&mut works, "O9\n");
    works.until(300, "it is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(_, Ended::Done))
    });
}

fn left(works: &Works, id: RollId) -> f32 {
    works.shop.roll(id).unwrap().left.unwrap()
}

#[test]
fn a_printer_with_two_heads_prints_in_two_colours() {
    let mut works = with_heads();
    let names: Vec<_> = works.shop.stations[0]
        .spots
        .iter()
        .map(|s| &s.name[..])
        .collect();
    assert_eq!(names, ["Head 1", "Head 2"]);
    let file = works.file("flag", &two_colours(RED, BLUE));
    works
        .shop
        .add(package("Flag", 1, vec![part("flag", 1, &[file])]))
        .unwrap();
    works.shop.clear(0, true);
    works.step();
    // One after the other.
    let (red, blue) = (roll(&mut works, RED), roll(&mut works, BLUE));
    // Each where the slicer has it, by its number.
    for (spot, colour, id) in [(1, RED, red), (0, BLUE, blue)] {
        let want = works.shop.stations[0].wants.clone().unwrap();
        assert_eq!((want.spot, &want.material.colour[..]), (spot, colour));
        assert!(works.with(|shop, d| shop.change_roll(0, spot.into(), Some(id), d[0])));
        assert_eq!(works.rigs[0].0.controller.status().feed, spot);
        follow(&mut works);
        assert_eq!(
            works.shop.stations[0].spots[usize::from(spot)].roll,
            Some(id)
        );
        works.step();
    }
    // Each came out of its own head, and off its own roll.
    let pushed = |works: &Works, motor| works.rigs[0].0.motors.height(motor) as f32;
    let (one, two) = (pushed(&works, 3), pushed(&works, 4));
    assert!(
        (one - 100.0).abs() < 0.5 && (two - 100.0).abs() < 0.5,
        "{one} {two}"
    );
    works.until(300, "it is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(_, Ended::Done))
    });
    // The file's number 1 is in the second.
    let (one, two) = (pushed(&works, 3) - one, pushed(&works, 4) - two);
    assert!(
        (one - 2.0).abs() < 0.1 && (two - 6.0).abs() < 0.1,
        "{one} {two}"
    );
    assert!((left(&works, red) - (100_000.0 - 106.0)).abs() < 1.0);
    assert!((left(&works, blue) - (100_000.0 - 102.0)).abs() < 1.0);

    // It is all there after the power was off.
    let kept = works.shop.to_bytes();
    let mut again = with_heads();
    assert!(again.shop.restore_bytes(&kept));
    let of = |works: &Works| {
        let spots = works.shop.stations[0].spots.iter();
        spots
            .map(|s| (s.name.clone(), s.loaded.clone(), s.roll))
            .collect::<Vec<_>>()
    };
    assert_eq!(of(&again), of(&works));
}

#[test]
fn a_person_changes_it_where_there_is_one_place() {
    let mut works = Works::new(vec![printer("Ada", 250.0, 100)]);
    let red = roll(&mut works, RED);
    assert!(works.shop.is_loaded(0, 0, Some(red)));
    let file = works.file("flag", &two_colours(RED, BLUE));
    let mut flag = part("flag", 1, &[file]);
    works
        .shop
        .add(package("Flag", 1, vec![flag.clone()]))
        .unwrap();
    works.shop.clear(0, true);
    works.step();
    let first = &works.shop.queue.packages[0];
    assert_eq!(
        works.shop.best_fit(&first.parts[0]),
        Fit::Never(Never::Filaments)
    );
    let id = first.id;
    assert!(works.shop.remove(id));
    flag.wish.by_hand = true;
    works.shop.add(package("Flag", 1, vec![flag])).unwrap();
    let mut rolls = vec![Some(red)];
    for colour in [BLUE, RED, BLUE] {
        works.until(300, "it waits for the next", |w| {
            matches!(
                w.rigs[0].0.controller.status().state,
                State::Waiting(Reason::Feed(_))
            )
        });
        works.step();
        assert!(works.with(|shop, d| shop.change_to_next(0, d[0])));
        follow(&mut works);
        let on = works.shop.stations[0].spots[0].clone();
        assert_eq!(on.loaded.unwrap().colour, colour);
        rolls.push(on.roll);
    }
    // The same two rolls all the time.
    assert_eq!((rolls[0], rolls[1]), (rolls[2], rolls[3]));
    works.until(300, "it is done", |w| {
        matches!(w.shop.stations[0].work, Work::Done(_, Ended::Done))
    });
}

#[test]
fn a_changer_is_told_which_of_its_places_it_is() {
    let one = HEADS.split("[extruder1]").next().unwrap();
    // Each goes to a place of its own, by which it is known that it was called.
    let macros: String = (0..3)
        .map(|i| {
            format!(
                "[gcode_macro T{i}]\ngcode:\n  G90\n  G1 X{} F9000\n",
                200 + 20 * i
            )
        })
        .collect();
    let config = config(&format!("{one}{macros}"));
    assert!(!config.heads);
    let names: Vec<_> = config.places.iter().map(|place| &place.name[..]).collect();
    assert_eq!(names, ["Slot 1", "Slot 2", "Slot 3"]);
    let mut works = Works::new(vec![printer("Ida", 250.0, 100)]);
    works.shop.stations[0] = hs_shop_station(config);
    works.step();
    works.rigs[0].0.fed = true;
    for (spot, colour) in [WHITE, BLUE, RED].into_iter().enumerate() {
        let id = roll(&mut works, colour);
        // It is only put in: nothing gets hot or moves.
        assert!(works.with(|shop, d| shop.change_roll(0, spot, Some(id), d[0])));
        assert!(works.shop.stations[0].guide.is_none());
    }
    works.shop.clear(0, true);
    let went = |works: &mut Works, name: &str, text: &str| {
        let file = works.file(name, text);
        let parts = vec![part(name, 1, &[file])];
        works.shop.add(package(name, 1, parts)).unwrap();
        let mut feeds = Vec::new();
        let mut far = 0.0f64;
        for _ in 0..60_000 {
            works.step();
            let status = works.rigs[0].0.controller.status();
            if status.job && feeds.last() != Some(&status.feed) {
                feeds.push(status.feed);
            }
            far = far.max(works.rigs[0].0.position()[0]);
            if let Work::Done(_, ended) = works.shop.stations[0].work {
                assert_eq!(ended, Ended::Done);
                break;
            }
        }
        assert!(works.shop.clear(0, true));
        (feeds, far.round())
    };
    // The red is number 1 of the file, and in the third slot.
    let (feeds, far) = went(&mut works, "flag", &two_colours(RED, BLUE));
    assert_eq!(feeds[feeds.len() - 4..], [2, 1, 2, 1]);
    assert_eq!(far, 240.0);
    // A file that says nothing of it begins with what it is to be printed with.
    let blue = "; filament_type = PLA\n; filament_colour = #0000ff\nG28\nM83\nM109 S200\nG1 X10 Y10 Z0.2 F6000\nG1 X60 E3 F3000\n";
    let (feeds, _) = went(&mut works, "blue", blue);
    assert_eq!(feeds, [1]);
}

/// Places by which number the machine calls them.
fn numbered<'a>(all: &'a [(Option<Material>, u8)]) -> Ons<'a> {
    let one = |(loaded, at): &'a (Option<Material>, u8)| On {
        loaded: loaded.as_ref(),
        at: Some(*at),
        ..On::default()
    };
    Ons {
        first: one(&all[0]),
        more: all[1..].iter().map(one).collect(),
    }
}

#[test]
fn a_file_that_tells_a_macro_its_number_is_not_sent_elsewhere() {
    let own: Can = printer("Ada", 250.0, 100).can;
    let settings =
        "[relay]\nspeaks: moonraker\nway: cable\nsize: 250, 250, 250\nnozzle_diameter: 0.4\n";
    let other: Can = config(settings).can;
    let wish = Wish::default();
    let (red, blue) = (Some(of("PLA", RED)), Some(of("PLA", BLUE)));
    let fits = |text: &str, can: &Can, all: &[(Option<Material>, u8)]| {
        let needs = scan(text);
        fit(&needs, &wish, Which::here(0), can, &numbered(all), false)
    };
    let free = two_colours(RED, BLUE);
    let tied = format!("START_PRINT BED=60 TOOL=1\n{free}");
    // Number 0 is blue, and number 1 red.
    let (straight, crossed) = (
        [(blue.clone(), 0), (red.clone(), 1)],
        [(red.clone(), 0), (blue.clone(), 1)],
    );
    for can in [&own, &other] {
        assert_eq!(fits(&free, can, &straight), Fit::Ready);
        assert_eq!(fits(&free, can, &crossed), Fit::Ready);
        assert_eq!(fits(&tied, can, &straight), Fit::Ready);
        assert_eq!(fits(&tied, can, &crossed), Fit::Load(of("PLA", RED)));
        // There is no number 1.
        let without = [(blue.clone(), 0), (red.clone(), 2)];
        assert_eq!(fits(&tied, can, &without), Fit::Never(Never::Filaments));
    }
    // One that says nothing begins with the first, unless the machine can be told otherwise.
    let silent = "; filament_type = PLA\n; filament_colour = #0000ff\nM83\nG1 X20 E1 F1200\n";
    let blue_wish = Wish {
        colour: BLUE.into(),
        ..Wish::default()
    };
    let fits = |can: &Can| {
        let needs = scan(silent);
        fit(
            &needs,
            &blue_wish,
            Which::here(0),
            can,
            &numbered(&crossed),
            false,
        )
    };
    assert_eq!(fits(&own), Fit::Ready);
    assert_eq!(fits(&other), Fit::Load(of("PLA", BLUE)));
}

/// Four layers, each in both colours.
fn tall() -> String {
    let mut job = two_colours(RED, BLUE);
    for layer in 2..=5 {
        let up = 0.2 * f64::from(layer);
        let lines = format!(
            ";LAYER_CHANGE\nG1 Z{up:.1} F600\nT1\nG1 X60 E3 F1500\nG1 Y60 E3\nG1 X10 E3\nG1 Y10 E3\n\
             T0\nG1 X60 E3\nG1 Y60 E3\nG1 X10 E3\nG1 Y10 E3\nG1 Z10\n"
        );
        job = job.replace("G1 Z10\n", &lines);
    }
    job.replace("mm] = 2.0, 6.0, 0", "mm] = 50.0, 54.0, 0")
}

#[test]
fn after_a_power_cut_it_says_which_one_has_to_be_in() {
    let card = Card::new(1 << 24);
    let ada = || vec![printer("Ada", 250.0, 100)];
    let mut works = Works::with_files(ada(), Store::Card(card.clone()));
    let red = roll(&mut works, RED);
    assert!(works.shop.is_loaded(0, 0, Some(red)));
    let file = works.file("flag", &tall());
    let mut flag = part("flag", 1, &[file]);
    flag.wish.by_hand = true;
    works.shop.add(package("Flag", 1, vec![flag])).unwrap();
    works.shop.clear(0, true);
    let waits = |w: &Works| {
        let status = w.rigs[0].0.controller.status();
        matches!(status.state, State::Waiting(Reason::Feed(_))) && !status.moving
    };
    let change = |works: &mut Works| {
        works.step();
        assert!(works.with(|shop, d| shop.change_to_next(0, d[0])));
        follow(works);
    };
    // Those of the first layer, and into the third.
    while works.rigs[0].0.controller.status().laying < 3 {
        works.until(300, "it waits, or is there", |w| {
            waits(w) || w.rigs[0].0.controller.status().laying == 3
        });
        if waits(&works) {
            change(&mut works);
        }
    }
    works.until(300, "it waits again", waits);
    change(&mut works);
    for _ in 0..200 {
        works.step();
    }
    let in_it = works.shop.stations[0].spots[0].loaded.clone().unwrap();

    // The power goes.
    let kept = works.shop.to_bytes();
    let [x, y, z, _] = works.rigs[0].0.position();
    let mut works = Works::with_files(ada(), Store::Card(card.restart()));
    works.rigs[0].0 = Machine::new(printer_profile(), [x, y, z]);
    works.rigs[0].0.fed = true;
    assert!(works.shop.restore_bytes(&kept));
    assert!(works.shop.can_go_on(0));
    works.with(|shop, d| shop.take_up(0, d[0])).unwrap();
    works.until(600, "it is over the print", |w| {
        let status = w.rigs[0].0.controller.status();
        status.state == State::Waiting(Reason::Height) && !status.moving
    });
    while works.rigs[0].0.position()[2] > z + 0.13 {
        let trim = Command::Trim(-0.05);
        works.rigs[0].0.controller.command(trim).unwrap();
        for _ in 0..20 {
            works.step();
        }
    }
    let touches = Command::Touches(0.1);
    works.rigs[0].0.controller.command(touches).unwrap();
    works.until(600, "it is ready", |w| {
        w.rigs[0].0.controller.status().state == State::Waiting(Reason::Returned)
    });
    let status = works.rigs[0].0.controller.status();
    let station = &works.shop.stations[0];
    assert_eq!(works.shop.has_in(station, &status), Some(&in_it));
    let resume = Command::Resume;
    works.rigs[0].0.controller.command(resume).unwrap();
    assert!(
        works
            .shop
            .has_in(station_of(&works), &works.rigs[0].0.controller.status())
            .is_none()
    );
    // And from there on it asks for each as before.
    let mut changes = 0;
    let done = |w: &Works| matches!(w.shop.stations[0].work, Work::Done(_, Ended::Done));
    while !done(&works) {
        works.until(300, "it waits, or is done", |w| waits(w) || done(w));
        if waits(&works) {
            change(&mut works);
            changes += 1;
        }
    }
    assert!((4..=5).contains(&changes), "{changes}");
}

fn station_of(works: &Works) -> &hs_shop::Station {
    &works.shop.stations[0]
}
