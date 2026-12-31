// SPDX-License-Identifier: AGPL-3.0-or-later

//! Phase stepping on the board of one of Prusa's: its motors of X and Y go by currents that `src/stm32/phase_exec.c` of hyiger's
//! coreone-indx-klipper works out, which is what runs here as well, unchanged. With any other board there is nothing to see here.

use hs_boards::Wiring;
use hs_cnc::{BoardFault, Boards, Command, Ended, Fault, State, Told, Trouble};
use motion_sim::board::{Sim, built};
use motion_sim::machine::Machine;
use motion_sim::rings::Rings;

const ONE: &str = include_str!("../../printers/prusa/coreone.cfg");
const INDX: &str = include_str!("../../printers/prusa/coreonel-indx.cfg");
const MORE: [&str; 2] = [
    include_str!("../../printers/prusa/gcode.cfg"),
    include_str!("../../printers/prusa/service.cfg"),
];

/// One that has homed, with phase stepping or not.
fn printer(text: &str, uses: bool) -> Option<Machine> {
    let path = built()?;
    if !path.join("klipper-serial/src/stm32/phase_exec.c").exists() {
        return None;
    }
    let (before, rest) = text.split_once("[bed_mesh]").expect("it has one");
    let (_, after) = rest.split_once("\n[").expect("and more");
    let text = format!("{before}[{after}\n{}\n{}", MORE[0], MORE[1]);
    let text = match uses {
        true => text.replace(
            "[phase_stepping]\nenabled: False",
            "[phase_stepping]\nenabled: True",
        ),
        false => text,
    };
    let mut out = None;
    let (settings, wiring) = Wiring::read(&text, &mut out).expect("the settings make sense");
    let mut boards = Sim::new(&path, settings, wiring, 0);
    if text.contains("[indx_head]") {
        boards.per_gram = 78.125;
    }
    let mut machine = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
    machine.stiff = 3000.0;
    machine.set_macros(&text).expect("the macros make sense");
    let ready = |machine: &Machine| machine.controller.status().boards == Boards::Ready;
    assert!(
        machine.until(20, ready),
        "{:?}",
        machine.controller.status()
    );
    Some(machine)
}

fn types(m: &mut Machine, line: &str, seconds: u32) -> Told {
    assert!(m.macros.tell(line));
    m.controller.command(Command::Errand).expect("it is free");
    m.step();
    let is_over = |m: &Machine| m.controller.status().state == State::Idle && !m.macros.wants();
    assert!(
        m.until(seconds, is_over),
        "{line}: {:?}",
        m.controller.status()
    );
    m.controller.status().told
}

const JOB: &str = "G28\nG90\nG1 X60 Y60 Z5 F9000\nG1 X180 Y60 F18000\nG1 X180 Y160\nG1 X60 Y160 F6000\nG1 X60 Y60\n\
    G2 X60 Y60 I30 J30 F12000\nG1 X61.3 Y60.7 F300\nG1 X120 Y110 F18000\nG4 P500\nG1 X121 F600\nG4 P100\n";

/// Goes through a job, and says where the head was each millisecond from when it had homed.
fn path(m: &mut Machine, job: &str) -> (Vec<[f64; 4]>, u32) {
    m.start(job);
    let (mut path, mut on) = (Vec::new(), 0);
    let mut homed = false;
    while m.controller.status().job {
        m.step();
        homed |= m.controller.status().homed == [true; 3]
            && m.controller.status().state == State::Running;
        if homed {
            path.push(m.position());
        }
        on += u32::from(m.motors.round.iter().all(Option::is_some));
        assert!(m.ms < 400_000, "{:?}", m.controller.status());
    }
    let status = m.controller.status();
    assert_eq!(status.ended, Some(Ended::Done), "{:?} {:?}", status, m.said);
    m.run(300);
    path.push(m.position());
    (path, on)
}

/// How far each place of one way is from the next one of the other, at most.
fn apart(path: &[[f64; 4]], other: &[[f64; 4]]) -> f64 {
    let far = |a: &[f64; 4], b: &[f64; 4]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let mut from = 0;
    let mut most = 0.0_f64;
    for at in path {
        // They go the same way, one a little later than the other.
        let near = other[from..].iter().take(2000).enumerate();
        let (next, off) = near
            .map(|(i, it)| (i, far(at, it)))
            .fold((0, f64::MAX), |best, one| match one.1 < best.1 {
                true => one,
                false => best,
            });
        from += next;
        most = most.max(off);
    }
    most
}

#[test]
fn it_goes_the_same_way_by_currents() {
    let Some(mut plain) = printer(ONE, false) else {
        return;
    };
    let (steps, none) = path(&mut plain, JOB);
    assert_eq!(none, 0, "it is off if nobody says otherwise");
    let mut m = printer(ONE, true).unwrap();
    let (currents, on) = path(&mut m, JOB);
    println!(
        "{} ms by steps, {} ms of {} by currents",
        steps.len(),
        on,
        currents.len()
    );
    assert!(on > 5000, "{on}");
    let (last, should) = (currents.last().unwrap(), steps.last().unwrap());
    println!("ends {last:?}, and {should:?} by steps");
    for i in 0..3 {
        assert!((last[i] - should[i]).abs() < 0.006, "{last:?} {should:?}");
    }
    // Homing is to a step only.
    let off = apart(&currents, &steps);
    assert!(off < 0.3, "{off}");
    // And it goes by steps again, with nothing lost.
    assert_eq!(m.motors.round, [None; 2]);
    let second = "G28\nG90\nG1 X121 Y110 Z5 F9000\n";
    let [last, should] = [&mut m, &mut plain].map(|m| *path(m, second).0.last().unwrap());
    assert!((last[0] - should[0]).abs() < 0.006 && (last[1] - should[1]).abs() < 0.006);
}

#[test]
fn it_is_off_where_something_is_felt_or_changed() {
    let Some(mut m) = printer(ONE, true) else {
        return;
    };
    let job = "G28\nG90\nG1 X60 Y60 Z5 F9000\nG1 X100\nSET_TMC_CURRENT STEPPER=stepper_x CURRENT=0.4\nG1 X60\n\
        CRASH_DETECTION RECOVER=0\nG1 X100\nCRASH_DETECTION RECOVER=1\nG1 X60\nG28 X Y\nG1 X100 Y80 F9000\nPHASE_STEPPING ENABLE=0\nG1 X60\n\
        PHASE_STEPPING ENABLE=1\nG1 X100 Y60\n";
    let mut plain = printer(ONE, false).unwrap();
    let should = *path(&mut plain, job).0.last().unwrap();
    m.start(job);
    let (mut turns, mut on, mut last) = (0, 0, false);
    while m.controller.status().job {
        m.step();
        let is = m.motors.round.iter().all(Option::is_some);
        turns += u32::from(is && !last);
        on += u32::from(is);
        last = is;
        assert!(m.ms < 400_000, "{:?} {:?}", m.controller.status(), m.said);
    }
    let status = m.controller.status();
    assert_eq!(status.ended, Some(Ended::Done), "{status:?} {:?}", m.said);
    m.run(400);
    println!("it began {turns} times, and was on for {on} ms");
    assert_eq!(turns, 5);
    let at = m.position();
    println!("{at:?} {should:?}");
    assert!((at[0] - should[0]).abs() < 0.006 && (at[1] - should[1]).abs() < 0.006);
}

#[test]
fn it_stops_if_a_driver_has_lost_count() {
    let Some(mut m) = printer(ONE, true) else {
        return;
    };
    m.start("G28\nG90\nG1 X60 Y60 Z5 F9000\nG1 X100 F600\nG1 X60 F600\n");
    let on = |m: &Machine| m.motors.round.iter().all(Option::is_some);
    assert!(m.until(200, on), "{:?}", m.controller.status());
    m.run(500);
    // The wire comes off.
    m.boards.as_mut().unwrap().powered = false;
    let stopped = |m: &Machine| matches!(m.controller.status().state, State::Stopped(_));
    assert!(m.until(60, stopped), "{:?}", m.controller.status());
    let state = m.controller.status().state;
    assert!(
        matches!(state, State::Stopped(Fault::Board(0, BoardFault::Driver))),
        "{state:?}"
    );
}

#[test]
fn it_finds_out_how_uneven_its_motors_are() {
    // The accelerometer in the head of an INDX goes to 2 g only, and says how it is half as often.
    for (text, share) in [(ONE, 1.0), (INDX, 0.5)] {
        let Some(mut m) = printer(text, false) else {
            return;
        };
        let mut rings = Rings::new([190.0, 190.0]);
        if share < 1.0 {
            rings.samples_a_second = 1604.0;
        }
        m.rings = Some(rings);
        let of = |two, from, four, other| {
            [
                [0.0; 2],
                [share * two, from],
                [0.0; 2],
                [share * four, other],
            ]
        };
        m.motors.uneven = [
            [of(9.0, 300.0, 3.0, 700.0), of(6.0, 900.0, 3.0, 150.0)],
            [of(5.0, 100.0, 0.0, 0.0), of(8.0, 500.0, 0.0, 0.0)],
        ];
        let from = m.ms;
        // As somebody is led through it on the printer's own screen.
        types(&mut m, "TUNE_MOTORS", 10);
        assert!(
            m.macros
                .says()
                .asks
                .as_ref()
                .unwrap()
                .title
                .contains("is off")
        );
        types(&mut m, "_MOTORS_MEASURE", 1200);
        let told = m.controller.status().told;
        let said: Vec<_> = m
            .macros
            .says()
            .lines
            .iter()
            .rev()
            .take(4)
            .cloned()
            .collect();
        println!(
            "after {} s: {told:?} {said:?} {:?}",
            (m.ms - from) / 1000,
            m.said
        );
        let Told::Evens(1, evens, left) = told else {
            panic!("{told:?} {:?}", m.said);
        };
        assert!(left.iter().all(|left| *left < 0.8), "{left:?}");
        assert!(
            (f64::from(evens[0][1][0]) - 5.0 * share).abs() <= 1.0
                && (f64::from(evens[1][1][0]) - 8.0 * share).abs() <= 1.0,
            "{evens:?}"
        );
        assert_eq!(m.motors.round, [None; 2]);
        types(&mut m, "_MOTORS_KEEP", 20);
        let found = m.macros.take_findings(&[]).expect("something was found");
        println!("{found:?}");
        let text = hs_macro::edited(text, &found);
        assert!(
            text.contains("\nenabled: False"),
            "finding out does not switch it on"
        );
        let mut out = None;
        let settings = Wiring::read(&text, &mut out)
            .expect("it still makes sense")
            .0;
        let phase = settings.profile.more.phase.unwrap();
        assert_eq!(
            (phase.enabled, phase.evens[1][0][1][0]),
            (false, evens[0][1][0])
        );
    }
}

#[test]
fn it_takes_an_accelerometer_to_find_that_out() {
    let (before, rest) = ONE.split_once("[lis3dh]").unwrap();
    let rest = rest.split_once("[resonance_tester]").unwrap().1;
    let after = rest.split_once("\n[").unwrap().1;
    let Some(mut m) = printer(&format!("{before}[{after}"), false) else {
        return;
    };
    types(&mut m, "G28", 200);
    let told = types(&mut m, "PHASE_STEPPING_CALIBRATE AXIS=X", 20);
    assert_eq!(told, Told::Failed(Trouble::CannotDo), "{:?}", m.said);
}
