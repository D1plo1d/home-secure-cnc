// SPDX-License-Identifier: AGPL-3.0-or-later

//! A bed that is not flat, measured at many places or few, and what is kept of it.

use hs_cnc::{Command, Ended, Settings, State, Told, Trouble};
use hs_macro::edited;
use motion_sim::machine::Machine;

const PLAIN: &str = include_str!("../../../crates/hs-cnc/tests/ender3-v2.cfg");

fn text(mesh: &str) -> String {
    let text = PLAIN.replace("endstop_pin: ^PA7", "endstop_pin: probe:z_virtual_endstop");
    let text = text.replace(
        "position_endstop: 0.0\nposition_max: 250",
        "position_max: 250",
    );
    format!(
        "{text}\n[probe]\npin: ^gpio8\nz_offset: 0.5\nspeed: 5\nlift_speed: 20\n[safe_z_home]\n\
         home_xy_position: 115, 115\nz_hop: 5\n[bed_mesh]\nspeed: 150\nhorizontal_move_z: 3\nmesh_min: 10, 15\n\
         mesh_max: 220, 215\n{mesh}\n[gcode_macro SAY]\ngcode:\n  {{% set m = printer.bed_mesh %}}\n  \
         RESPOND MSG=\"{{m.profile_name}} {{m.mesh_min}} {{m.probed_matrix|length}} {{m.mesh_matrix|length}} \
         {{m.profiles.keys()|list}}\"\n"
    )
}

fn machine(text: &str, bed: fn(f64, f64) -> f64) -> Machine {
    let settings = Settings::read(text).unwrap_or_else(|why| panic!("{why:?}"));
    let mut machine = Machine::new(settings.profile, [100.0, 100.0, 20.0]);
    machine.set_macros(text).unwrap();
    machine.bed = bed;
    machine
}

fn runs(m: &mut Machine, job: &str) -> Option<Ended> {
    m.start(job);
    assert!(m.finish(3000), "{:?}", m.controller.status());
    m.controller.status().ended
}

fn said(m: &Machine) -> String {
    m.macros.says().lines.back().cloned().unwrap_or_default()
}

/// By how much the nozzle is higher over the bed than it is said to be, at a few places.
fn off(m: &mut Machine, z: f64) -> Vec<f64> {
    let places = [
        [20.0, 25.0],
        [100.0, 60.0],
        [115.0, 115.0],
        [181.0, 140.0],
        [208.0, 205.0],
    ];
    let there = places.map(|[x, y]| {
        assert_eq!(
            runs(m, &format!("G90\nG1 X{x} Y{y} Z{z} F9000\n")),
            Some(Ended::Done)
        );
        let at = m.position();
        at[2] - z - (m.bed)(at[0], at[1])
    });
    there.into()
}

fn waves(x: f64, y: f64) -> f64 {
    0.12 * (x / 30.0).sin() + 0.1 * (y / 45.0).cos()
}

fn leans(x: f64, y: f64) -> f64 {
    0.001 * (x - 115.0) - 0.0015 * (y - 115.0)
}

#[test]
fn many_places_say_more() {
    let most = |mesh: &str| {
        let mut m = machine(&text(mesh), waves);
        let began = m.ms;
        assert_eq!(runs(&mut m, "G28\nBED_MESH_CALIBRATE\n"), Some(Ended::Done));
        let off = off(&mut m, 0.3);
        // Zero is where it homed.
        println!("{mesh}: {off:?}, {} s", (m.ms - began) / 1000);
        off.iter().fold(0.0_f64, |most, off| most.max(off.abs()))
    };
    assert!(most("probe_count: 3, 3") > 0.05);
    assert!(
        most("probe_count: 20, 18\nalgorithm: bicubic\nzero_reference_position: 115, 115") < 0.012
    );
}

#[test]
fn magnets_are_left_out() {
    // It cannot be felt there: the probe says that it is much higher.
    fn magnet(x: f64, y: f64) -> f64 {
        let is_there = (100.0..130.0).contains(&x) && (145.0..185.0).contains(&y);
        leans(x, y) + if is_there { 1.0 } else { 0.0 }
    }
    let mesh = "probe_count: 5, 5\nfaulty_region_1_min: 98, 187\nfaulty_region_1_max: 132, 143";
    let mut m = machine(&text(mesh), magnet);
    assert_eq!(runs(&mut m, "G28\nBED_MESH_CALIBRATE\n"), Some(Ended::Done));
    m.bed = leans;
    let off = off(&mut m, 0.3);
    assert!(off.iter().all(|off| off.abs() < 0.012), "{off:?}");
    let [low, high] = m.controller.status().bed.unwrap();
    assert!(high - low < 0.6, "{low} {high}");
}

#[test]
fn further_up_it_is_as_high_as_on_average() {
    let hill = |_: f64, _: f64| 0.2;
    let mesh = "probe_count: 4, 4\nfade_start: 1\nfade_end: 6\nzero_reference_position: 115, 115";
    let mut m = machine(&text(mesh), leans);
    assert_eq!(runs(&mut m, "G28\nBED_MESH_CALIBRATE\n"), Some(Ended::Done));
    let near = off(&mut m, 0.5);
    assert!(near.iter().all(|off| off.abs() < 0.012), "{near:?}");
    // Half of it is left, and then nothing.
    for (z, share) in [(3.5, 0.5), (6.0, 1.0), (40.0, 1.0)] {
        let far = off(&mut m, z);
        let is = far[0] / -leans(20.0, 25.0);
        assert!((is - share).abs() < 0.08, "{z}: {far:?}");
    }
    // Where it is higher all over it stays so.
    m.bed = hill;
    let mesh = "probe_count: 4, 4\nfade_start: 1\nfade_end: 6";
    let mut m = machine(&text(mesh), leans);
    assert_eq!(runs(&mut m, "G28\nBED_MESH_CALIBRATE\n"), Some(Ended::Done));
    // It is too uneven for that.
    let mesh = "probe_count: 4, 4\nfade_start: 1\nfade_end: 1.2";
    let mut m = machine(&text(mesh), leans);
    let ended = runs(&mut m, "G28\nBED_MESH_CALIBRATE\n");
    assert_eq!(ended, Some(Ended::Failed(Trouble::Fades, 2)));
    assert_eq!(m.controller.status().state, State::Idle);
}

#[test]
fn beds_have_names() {
    let first = text("probe_count: 5, 4");
    let mut m = machine(&first, leans);
    let is_right = |m: &mut Machine| {
        let off = off(m, 0.3);
        off.iter().all(|off| off.abs() < 0.015)
    };
    let calls = |m: &mut Machine, lines: &str| runs(m, lines) == Some(Ended::Done);
    assert!(calls(&mut m, "G28\nBED_MESH_CALIBRATE PROFILE=cold\nSAY\n"));
    assert_eq!(said(&m), "cold (10.0, 15.0) 4 10 ['cold']");
    assert!(is_right(&mut m));
    m.bed = waves;
    assert!(calls(
        &mut m,
        "G28\nBED_MESH_CALIBRATE PROFILE=hot PROBE_COUNT=9,9 ALGORITHM=bicubic\nSAY\n"
    ));
    assert_eq!(said(&m), "hot (10.0, 15.0) 9 25 ['cold', 'hot']");
    m.bed = leans;
    assert!(!is_right(&mut m));
    assert!(calls(&mut m, "G28\nBED_MESH_PROFILE LOAD=cold\nSAY\n"));
    assert_eq!(said(&m), "cold (10.0, 15.0) 4 10 ['cold', 'hot']");
    assert!(is_right(&mut m));
    // Another name for the same, and then it is gone.
    assert!(calls(
        &mut m,
        "BED_MESH_PROFILE SAVE=old\nBED_MESH_CLEAR\nSAY\n"
    ));
    assert_eq!(said(&m), "(0.0, 0.0) 1 1 ['cold', 'hot', 'old']");
    let ended = runs(&mut m, "BED_MESH_PROFILE LOAD=nobodys\n");
    assert_eq!(ended, Some(Ended::Failed(Trouble::Macro, 1)));
    assert!(calls(&mut m, "BED_MESH_PROFILE REMOVE=cold\nSAVE_CONFIG\n"));
    let found = m.macros.take_findings(&[]).unwrap();
    let kept = edited(&first, &found);
    assert!(
        kept.contains("[bed_mesh old]\nversion: 1\npoints: \n  0.0"),
        "{kept}"
    );
    assert!(!kept.contains("cold") && kept.contains("algo: bicubic"));

    // It is known the next day.
    let mut m = machine(&kept, leans);
    assert!(calls(
        &mut m,
        "G28\nBED_MESH_PROFILE LOAD=old\nSAY\nBED_MESH_MAP\n"
    ));
    let says = &m.macros.says().lines;
    assert_eq!(says[says.len() - 2], "old (10.0, 15.0) 4 10 ['hot', 'old']");
    let map = said(&m);
    assert!(
        map.starts_with("mesh_map_output {\"mesh_min\": [10, 15], \"mesh_max\": [220, 214.98]"),
        "{map}"
    );
    assert!(is_right(&mut m));
    assert!(calls(&mut m, "BED_MESH_OUTPUT\n"));
    assert!(said(&m).starts_with("Mesh X,Y: 13,10\nSearch Height: 3\nMesh Offsets: X=0.0000"));
    assert!(calls(&mut m, "BED_MESH_OUTPUT PGP=1\n"));
    assert!(said(&m).contains("\n  4   | (220.0, 15.0)   | (220.0, 15.0)\n  5   | (220.0, 81.7)"));
    // And one that is not wanted any more goes from the settings.
    assert!(calls(&mut m, "BED_MESH_PROFILE REMOVE=old\nSAVE_CONFIG\n"));
    let found = m.macros.take_findings(&[]).unwrap();
    let kept = edited(&kept, &found);
    assert!(
        !kept.contains("[bed_mesh old]") && kept.contains("[bed_mesh hot]"),
        "{kept}"
    );
}

#[test]
fn a_round_bed_and_a_part_of_one() {
    let round = text("").replace(
        "mesh_min: 10, 15\nmesh_max: 220, 215\n",
        "mesh_radius: 90\nmesh_origin: 115, 115\n",
    );
    let mut m = machine(&round, leans);
    assert_eq!(
        runs(&mut m, "G28\nBED_MESH_CALIBRATE\nSAY\n"),
        Some(Ended::Done)
    );
    assert_eq!(said(&m), "default (25.0, 25.0) 5 13 ['default']");
    let mut m = machine(&text("probe_count: 6, 6\n[exclude_object]"), leans);
    let job = "EXCLUDE_OBJECT_DEFINE NAME=a POLYGON=[[90,90],[130,90],[130,140],[90,140]]\nG28\n\
               BED_MESH_CALIBRATE ADAPTIVE=1\nSAY\n";
    assert_eq!(runs(&mut m, job), Some(Ended::Done));
    let said = said(&m);
    assert!(
        said.starts_with("adaptive-") && said.ends_with(" 3 7 []"),
        "{said}"
    );
}

#[test]
fn somebody_measures_it_by_hand() {
    let mut m = machine(&text("probe_count: 3, 3"), leans);
    m.controller.command(Command::Home([true; 3])).unwrap();
    assert!(m.until(100, |m| m.controller.status().state == State::Idle));
    assert!(m.errand("BED_MESH_CALIBRATE METHOD=manual PROFILE=mine"));
    for _ in 0..9 {
        // A sheet of paper is not there.
        let at = m.position();
        let to = (m.bed)(at[0], at[1]) - at[2];
        assert!(
            m.errand(&format!("TESTZ Z={to:.4}\nACCEPT")),
            "{}",
            said(&m)
        );
    }
    assert!(m.errand("SAY"));
    assert_eq!(said(&m), "mine (10.0, 15.0) 3 7 ['mine']");
    assert!(!matches!(m.controller.status().told, Told::Failed(_)));
}
