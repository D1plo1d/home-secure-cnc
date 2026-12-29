// SPDX-License-Identifier: AGPL-3.0-or-later

//! Several filaments: in one print, and in one printer.

mod works;

use hs_cnc::{Ended, Reason, State};
use hs_shop::{
    Can, Fit, Material, Needs, Never, NewRoll, On, Ons, RollId, Scanner, StationConfig, Step,
    Strand, Which, Wish, Work, fit,
};
use works::{Works, package, part, printer};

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
    assert_eq!((needs.changes, needs.version), (3, 4));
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
    assert_eq!(fits(&[red.clone(), holder], &wish), never);
    // One place: only if somebody is there for it.
    assert_eq!(fits(&[red.clone()], &wish), never);
    let by_hand = Wish {
        by_hand: true,
        ..Wish::default()
    };
    assert_eq!(fits(&[red.clone()], &by_hand), Fit::Ready);
    assert_eq!(fits(&[blue.clone()], &by_hand), lacks(RED));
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

const HEADS: &str = "
[printer]
kinematics: cartesian
max_velocity: 300
max_accel: 3000
max_z_velocity: 15
max_z_accel: 350
[stepper_x]
rotation_distance: 40
microsteps: 16
endstop_pin: ^PA0
position_endstop: 0
position_max: 300
homing_speed: 50
[stepper_y]
rotation_distance: 40
microsteps: 16
position_endstop: 0
position_max: 300
homing_speed: 50
[stepper_z]
rotation_distance: 8
microsteps: 16
position_endstop: 0
position_max: 250
homing_speed: 10
[extruder]
rotation_distance: 23.0
microsteps: 16
nozzle_diameter: 0.4
sensor_type: EPCOS 100K B57560G104F
control: pid
pid_kp: 21.5
pid_ki: 1.06
pid_kd: 109
max_temp: 280
[home_secure]
filament_path: 40
[extruder1]
step_pin: gpio55
dir_pin: !gpio56
rotation_distance: 23.0
microsteps: 16
nozzle_diameter: 0.4
heater_pin: gpio57
sensor_pin: gpio54
sensor_type: EPCOS 100K B57560G104F
control: pid
pid_kp: 21.5
pid_ki: 1.06
pid_kd: 109
max_temp: 280
";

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
    for (spot, colour, id) in [(0, RED, red), (1, BLUE, blue)] {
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
    // The file's number 1 is in the first.
    let (one, two) = (pushed(&works, 3) - one, pushed(&works, 4) - two);
    assert!(
        (one - 6.0).abs() < 0.1 && (two - 2.0).abs() < 0.1,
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
fn what_a_changer_has_is_only_said() {
    let one = HEADS.split("[extruder1]").next().unwrap();
    let macros = "[gcode_macro T0]\ngcode:\n  G4 P1\n[gcode_macro T1]\ngcode:\n  G4 P1\n[gcode_macro T2]\ngcode:\n  G4 P1\n";
    let config = config(&format!("{one}{macros}"));
    assert!(!config.heads);
    let names: Vec<_> = config.places.iter().map(|place| &place.name[..]).collect();
    assert_eq!(names, ["Slot 1", "Slot 2", "Slot 3"]);
}
