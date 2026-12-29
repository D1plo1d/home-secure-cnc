// SPDX-License-Identifier: AGPL-3.0-or-later

//! Several print heads, two carriages on one axis, and motors that a line says where to go.

use hs_cnc::{Block, Command, Ended, Feeds, Reason, Refusal, Settings, State, Trouble};
use motion_sim::machine::Machine;

const ALL: Command = Command::Home([true; 3]);

const COMMON: &str = "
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
max_temp: 260
pressure_advance: 0.03
[home_secure]
filament_path: 0
";

const SECOND: &str = "
[extruder1]
step_pin: gpio55
dir_pin: !gpio56
rotation_distance: 7.7
microsteps: 16
nozzle_diameter: 0.6
heater_pin: gpio57
sensor_pin: gpio54
sensor_type: EPCOS 100K B57560G104F
control: pid
pid_kp: 21.5
pid_ki: 1.06
pid_kd: 109
max_temp: 280
";

const CARRIAGE: &str = "
[dual_carriage]
axis: x
step_pin: gpio1
dir_pin: gpio49
endstop_pin: ^gpio7
rotation_distance: 40
microsteps: 16
position_min: 10
position_max: 340
position_endstop: 340
homing_speed: 60
safe_distance: 40
";

fn machine(text: &str) -> Machine {
    let settings = Settings::read(text).unwrap_or_else(|why| panic!("{why:?}"));
    let mut m = Machine::new(settings.profile, [40.0, 60.0, 20.0]);
    m.second = 250.0;
    // The second nozzle is like the first.
    m.blocks[2] = Block::new(5.0, 0.012);
    m
}

fn homed(text: &str) -> Machine {
    let mut m = machine(text);
    m.controller.command(ALL).unwrap();
    assert!(m.finish(300), "{:?}", m.controller.status());
    m
}

fn does(m: &mut Machine, job: &str) -> Option<Ended> {
    m.start(job);
    m.finish(3000);
    assert_eq!(m.motors.bad_pulses, 0);
    m.controller.status().ended
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 0.02, "{a} and {b}");
}

#[test]
fn each_head_pushes_its_own_filament() {
    let mut m = homed(&format!("{COMMON}{SECOND}"));
    let job = "M104 S200\nM104 T1 S240\nM109 S200\nM109 T1 S240\nG1 X50 Y50 Z0.3 F6000\nM83\n\
        G1 X60 E1.5 F1200\nACTIVATE_EXTRUDER EXTRUDER=extruder1\nG1 X70 E2 F1200\nT0\nG1 X80 E0.5\nT1\nM82\nG1 X90 E3\nG1 X95 E3.5\n";
    let ended = does(&mut m, job);
    assert_eq!(ended, Some(Ended::Done));
    close(m.motors.height(3), 2.0);
    close(m.motors.height(4), 5.5);
    close(m.position()[0], 95.0);
    // What a job has changed was for that job.
    let ended = does(&mut m, "M109 S200\nM83\nG1 X10 E1 F1200\n");
    assert_eq!(ended, Some(Ended::Done), "{:?}", m.controller.status());
    close(m.motors.height(3), 3.0);
    close(m.motors.height(4), 5.5);
}

#[test]
fn a_cold_one_pushes_nothing() {
    let mut m = homed(&format!("{COMMON}{SECOND}"));
    let ended = does(&mut m, "M109 S200\nM83\nT1\nG1 X10 E1 F1200\n");
    assert_eq!(ended, Some(Ended::Failed(Trouble::Cold, 4)));
    let ended = does(&mut m, "T2\n");
    assert!(matches!(ended, Some(Ended::Failed(Trouble::CannotDo, _))));
    let ended = does(&mut m, "M104 T1 S290\n");
    assert!(
        matches!(ended, Some(Ended::Failed(Trouble::TooHot, _))),
        "{ended:?}"
    );
}

#[test]
fn another_motor_helps_to_push() {
    let helps = "[extruder_stepper belt]\nextruder: extruder\nstep_pin: gpio7\ndir_pin: gpio8\nrotation_distance: 23.0\nmicrosteps: 16\n";
    let mut m = homed(&format!("{COMMON}{SECOND}{helps}"));
    let job = "M109 S200\nM83\nG1 X60 E1.5 F1200\nSYNC_EXTRUDER_MOTION EXTRUDER=belt MOTION_QUEUE=\nG1 X70 E2\n\
        SYNC_EXTRUDER_MOTION EXTRUDER=belt MOTION_QUEUE=extruder\nG1 X80 E1\n";
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    close(m.motors.height(3), 4.5);
    close(m.motors.height(5), 2.5);
    // The same pulses do not do for motors with other gears.
    let ended = does(
        &mut m,
        "SYNC_EXTRUDER_MOTION EXTRUDER=extruder1 MOTION_QUEUE=extruder\n",
    );
    assert!(matches!(ended, Some(Ended::Failed(Trouble::CannotDo, _))));
    let job = "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=belt DISTANCE=-23\nM109 S200\nM83\nG1 X60 E1 F1200\n";
    let before = [3, 5].map(|motor| m.motors.height(motor));
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    close(m.motors.height(3) - before[0], 1.0);
    close(m.motors.height(5) - before[1], -1.0);
}

#[test]
fn two_carriages_go_by_themselves_and_together() {
    let mut m = homed(&format!("{COMMON}{CARRIAGE}"));
    let of = |m: &Machine| (m.position()[0], m.second + m.motors.height(4));
    // Each backs off from its own end.
    let (first, second) = of(&m);
    close(first, 5.0);
    close(second, 335.0);
    let job = "G1 X100 F6000\nSET_DUAL_CARRIAGE CARRIAGE=1\nG1 X250\nSET_DUAL_CARRIAGE CARRIAGE=0\nG1 X120\n";
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    let (first, second) = of(&m);
    close(first, 120.0);
    close(second, 250.0);
    // They keep their distance: nothing is laid down, so it stops there.
    does(&mut m, "G1 X240 F6000\n");
    close(of(&m).0, 210.0);
    let job = "G1 X50 F6000\nSET_DUAL_CARRIAGE CARRIAGE=1\nG1 X200\nSET_DUAL_CARRIAGE CARRIAGE=0\nSET_DUAL_CARRIAGE CARRIAGE=1 MODE=COPY\nG1 X80\n";
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    let (first, second) = of(&m);
    close(first, 80.0);
    close(second, 230.0);
    let job = "SAVE_DUAL_CARRIAGE_STATE NAME=a\nSET_DUAL_CARRIAGE CARRIAGE=1 MODE=MIRROR\nG1 X100 F6000\n\
        RESTORE_DUAL_CARRIAGE_STATE NAME=a\n";
    assert_eq!(
        does(
            &mut m,
            "SET_DUAL_CARRIAGE CARRIAGE=1 MODE=MIRROR\nG1 X100 F6000\n"
        ),
        Some(Ended::Done)
    );
    let (first, second) = of(&m);
    close(first, 100.0);
    close(second, 210.0);
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    let (first, second) = of(&m);
    close(first, 100.0);
    close(second, 210.0);
    // As close as they may get.
    does(
        &mut m,
        "SET_DUAL_CARRIAGE CARRIAGE=1 MODE=MIRROR\nG1 X200 F6000\n",
    );
    let (first, second) = of(&m);
    close(second - first, 40.0);
}

#[test]
fn a_motor_goes_where_a_line_says() {
    let manual = "[manual_stepper picker]\nstep_pin: gpio7\ndir_pin: gpio8\nendstop_pin: ^gpio9\nrotation_distance: 8\nmicrosteps: 16\nvelocity: 20\naccel: 100\nposition_max: 60\n[force_move]\nenable_force_move: True\n";
    let mut m = homed(&format!("{COMMON}{manual}"));
    let job = "M109 S200\nM83\nG1 X60 E1.5 F1200\nMANUAL_STEPPER STEPPER=picker SET_POSITION=5 MOVE=25 SPEED=10\nG1 X70 E1\nMANUAL_STEPPER STEPPER=picker MOVE=15\n";
    let before = m.controller.status().used;
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    close(m.motors.height(4), 10.0);
    close(m.motors.height(3), 2.5);
    assert!(f64::from(m.controller.status().used - before).abs() < 3.0);
    m.ends_of = |at| at >= 21.0;
    let job =
        "MANUAL_STEPPER STEPPER=picker SET_POSITION=0 MOVE=50 SPEED=15 STOP_ON_ENDSTOP=home\n";
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    assert!(
        (21.0..23.0).contains(&m.motors.height(4)),
        "{}",
        m.motors.height(4)
    );
    m.ends_of = |_| false;
    let ended = does(&mut m, &job.replace("50", "12"));
    assert!(
        matches!(ended, Some(Ended::Failed(Trouble::NoTouch, _))),
        "{ended:?}"
    );
    let ended = does(&mut m, "MANUAL_STEPPER STEPPER=picker MOVE=61\n");
    assert!(
        matches!(ended, Some(Ended::Failed(Trouble::OutOfBounds, _))),
        "{ended:?}"
    );
}

/// One that nobody waits for goes while the head does, and the job is over once it is there.
#[test]
fn a_motor_goes_while_the_head_does() {
    let manual = "[manual_stepper picker]\nstep_pin: gpio7\ndir_pin: gpio8\nendstop_pin: ^gpio9\nrotation_distance: 8\nmicrosteps: 16\nvelocity: 20\naccel: 100\nposition_max: 60\n[force_move]\nenable_force_move: True\n";
    let text = format!("{COMMON}{manual}");
    let takes = |job: &str| {
        let mut m = homed(&text);
        let before = m.ms;
        assert_eq!(does(&mut m, job), Some(Ended::Done), "{job}");
        (f64::from(m.ms - before) / 1000.0, m)
    };
    // 4 s of the head, and 2.7 s of the motor: 50 mm at 20 mm/s, and as long as it takes to get
    // that fast.
    let moves = "G1 X50 F3000\nPICK\nG1 X150 F1500\n";
    let pick = |more: &str| {
        let line = format!("MANUAL_STEPPER STEPPER=picker MOVE=50{more}");
        moves.replace("PICK", &line)
    };
    let (after, m) = takes(&pick(""));
    close(m.motors.height(4), 50.0);
    let (beside, m) = takes(&pick(" SYNC=0"));
    close(m.motors.height(4), 50.0);
    close(m.position()[0], 150.0);
    assert!((2.6..2.9).contains(&(after - beside)), "{after} {beside}");
    // The job is not over before it is there, even if the head has long been.
    let (only, m) = takes("G1 X50 F3000\nMANUAL_STEPPER STEPPER=picker MOVE=50 SYNC=0\n");
    close(m.motors.height(4), 50.0);
    assert!(only > 2.7, "{only}");
    // Two after one another wait for one another, whoever else goes on.
    let two = "MANUAL_STEPPER STEPPER=picker MOVE=50 SYNC=0\nG1 X60\nMANUAL_STEPPER STEPPER=picker MOVE=10 SYNC=0\nG1 X70\nMANUAL_STEPPER STEPPER=picker SYNC=1\nFORCE_MOVE STEPPER=\"manual_stepper picker\" DISTANCE=3 VELOCITY=5\n";
    let (_, m) = takes(two);
    close(m.motors.height(4), 13.0);
    // Everybody takes it to be where it was before that.
    let mut m = m;
    does(&mut m, "MANUAL_STEPPER STEPPER=picker MOVE=0\n");
    close(m.motors.height(4), 3.0);

    // A stop is one for all of them.
    let mut m = homed(&text);
    m.start("MANUAL_STEPPER STEPPER=picker MOVE=50 SYNC=0\nG1 X150 F1500\n");
    m.run(1500);
    m.controller.command(Command::Stop).unwrap();
    m.run(100);
    let at = m.motors.height(4);
    m.run(1000);
    assert_eq!(m.motors.height(4), at);
}

/// `GCODE_AXIS`: one is an axis of the moves.
#[test]
fn a_motor_is_an_axis_of_the_moves() {
    let manual = "[manual_stepper turner]\nstep_pin: gpio7\ndir_pin: gpio8\nrotation_distance: 40\nmicrosteps: 16\nposition_min: -20\nposition_max: 60\n[gcode_macro SAY]\ngcode:\n RESPOND MSG=\"{printer.gcode_move.position[4]} {printer.gcode_move.axis_map.A} {printer.toolhead.extra_axes['manual_stepper turner']}\"\n";
    let text = format!("{COMMON}{manual}");
    let mut m = homed(&text);
    m.set_macros(&text).unwrap();
    let on = "MANUAL_STEPPER STEPPER=turner GCODE_AXIS=a\n";
    let job = format!(
        "{on}G90\nG1 X100 A10 F3000\nG1 A-5\nSAY\nG91\nG1 X5 A7\nG90\nG1 X110\nSAY\nMANUAL_STEPPER STEPPER=turner GCODE_AXIS=\nG1 X100 A50\n"
    );
    assert_eq!(does(&mut m, &job), Some(Ended::Done));
    close(m.motors.height(4), 2.0);
    let said: Vec<&str> = m.macros.says().lines.iter().map(|s| &**s).collect();
    assert_eq!(said, ["-5.0 4 4", "2.0 4 4"]);
    // It was one for that job alone, and goes by lines of its own again, from where it is.
    assert_eq!(
        does(&mut m, "G1 X50 A40\nMANUAL_STEPPER STEPPER=turner MOVE=4\n"),
        Some(Ended::Done)
    );
    close(m.motors.height(4), 4.0);
    // It is held to what it can do, and to where it may go.
    let begin = m.ms;
    let slow = format!("{on}G1 X51 A24\n").replace("=a\n", "=A LIMIT_VELOCITY=10\n");
    assert_eq!(does(&mut m, &slow), Some(Ended::Done));
    assert!(m.ms - begin > 2000, "{}", m.ms - begin);
    for (line, why) in [
        ("G1 A61", Trouble::OutOfBounds),
        ("MANUAL_STEPPER STEPPER=turner MOVE=1", Trouble::CannotDo),
        (
            "MANUAL_STEPPER STEPPER=turner GCODE_AXIS=B",
            Trouble::CannotDo,
        ),
    ] {
        let ended = does(&mut m, &format!("{on}{line}\n"));
        assert!(
            matches!(ended, Some(Ended::Failed(is, _)) if is == why),
            "{line}: {ended:?}"
        );
    }
    let ended = does(&mut m, &on.replace("=a", "=X"));
    assert!(
        matches!(ended, Some(Ended::Failed(Trouble::CannotDo, _))),
        "{ended:?}"
    );

    // A pause leaves it where it is, and it goes on from there.
    let mut m = homed(&text);
    m.start(&format!("{on}G1 X50 F3000\nG1 X150 A50 F1500\n"));
    m.run(3500);
    m.controller.command(Command::Pause).unwrap();
    m.run(4000);
    let at = m.motors.height(4);
    assert!((5.0..45.0).contains(&at), "{at}");
    m.run(1000);
    assert_eq!(m.motors.height(4), at);
    m.controller.command(Command::Resume).unwrap();
    assert!(m.finish(60));
    close(m.motors.height(4), 50.0);
    close(m.position()[0], 150.0);
}

/// Filament that is said to go the other way is pushed the other way, with one head too.
#[test]
fn a_job_turns_the_only_one_round() {
    let mut m = homed(COMMON);
    let job = "M109 S200\nM83\nG1 E2 F300\n\
        SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder DISTANCE=-46\nG1 E2\n";
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    // Twice as far in a turn: half of the steps, and back.
    close(m.motors.height(3), 1.0);
}

/// What Klipper has of heads and carriages for a macro to go by.
#[test]
fn macros_know_which_head_is_in_use() {
    let macros = "[gcode_macro SAY]\ngcode:
  {% set head = printer[printer.toolhead.extruder] %}
  RESPOND MSG=\"{printer.toolhead.extruder} {head.target} {head.can_extrude} {head.pressure_advance}\"
  RESPOND MSG=\"{printer.extruder.target} {printer.extruder1.target} {printer.heaters.available_heaters}\"
[gcode_macro CARRIAGES]\ngcode:
  RESPOND MSG=\"{printer.dual_carriage.carriage_1} {printer.dual_carriage.carriages.stepper_x}\"
";
    let text = format!("{COMMON}{SECOND}{macros}");
    let mut m = homed(&text);
    m.set_macros(&text).unwrap();
    let job = "M104 S180\nSAY\nM109 T1 S200\nT1\nSET_PRESSURE_ADVANCE ADVANCE=0.07\nSAY\n";
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    let said: Vec<&str> = m.macros.says().lines.iter().map(|s| &**s).collect();
    let heaters = "['extruder', 'extruder1']";
    let [first, all, second, both] = said[..] else {
        panic!("{said:?}")
    };
    assert!(first.starts_with("extruder 180.0 False "), "{first}");
    assert_eq!(all, format!("180.0 0.0 {heaters}"));
    assert_eq!(second, "extruder1 200.0 True 0.07");
    assert_eq!(both, format!("180.0 200.0 {heaters}"));

    let text = format!("{COMMON}{CARRIAGE}{macros}");
    let mut m = homed(&text);
    m.set_macros(&text).unwrap();
    let job = "CARRIAGES\nSET_DUAL_CARRIAGE CARRIAGE=1 MODE=COPY\nCARRIAGES\n\
        SET_DUAL_CARRIAGE CARRIAGE=1\nCARRIAGES\n";
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    let said = &m.macros.says().lines;
    let wanted = ["INACTIVE PRIMARY", "COPY PRIMARY", "PRIMARY INACTIVE"];
    assert!(said.iter().eq(wanted), "{said:?}");
}

/// Where the filaments of a file come from: all others from the first.
fn feeds(from: &[(usize, u8)]) -> Feeds {
    let mut feeds = Feeds {
        from: [0; hs_cnc::FEEDS],
        ..Feeds::default()
    };
    from.iter().for_each(|(file, at)| feeds.from[*file] = *at);
    feeds
}

#[test]
fn filaments_come_from_where_they_are() {
    let mut m = homed(&format!("{COMMON}{SECOND}"));
    // The file has them the other way round, and one of them far down its list.
    let map = feeds(&[(0, 1), (5, 0)]);
    let job = "M104 T0 S240\nM104 T5 S200\nM109 T0 S240\nM109 T5 S200\nG1 X50 Y50 Z0.3 F6000\nM83\n\
        T0\nG1 X60 E1.5 F1200\nT5\nG1 X70 E2\nACTIVATE_EXTRUDER EXTRUDER=extruder\nG1 X80 E1\n";
    m.controller.command(Command::Feeds(map)).unwrap();
    assert_eq!(does(&mut m, job), Some(Ended::Done));
    close(m.motors.height(3), 2.0);
    close(m.motors.height(4), 2.5);
    assert_eq!(m.controller.status().feed, 1);
    // That was for one job, and a file that says nothing begins with what it is told.
    let map = Feeds {
        opens: true,
        ..feeds(&[(0, 1)])
    };
    m.controller.command(Command::Feeds(map)).unwrap();
    let ended = does(&mut m, "M109 S240\nM83\nG1 X10 E1 F1200\n");
    assert_eq!(ended, Some(Ended::Done));
    close(m.motors.height(4), 3.5);
    assert_eq!(
        does(&mut m, "M109 S200\nM83\nG1 X20 E1 F1200\n"),
        Some(Ended::Done)
    );
    close(m.motors.height(3), 3.0);
    let none = feeds(&[(3, 2)]);
    let refused = m.controller.command(Command::Feeds(none));
    assert_eq!(refused, Err(Refusal::CannotDo));
}

#[test]
fn a_person_fills_either_head() {
    let mut m = homed(&format!("{COMMON}{SECOND}"));
    m.controller.command(Command::Head(1)).unwrap();
    let (heater, _) = m.controller.status().nozzle;
    m.controller
        .command(Command::Heat(heater.into(), 230.0))
        .unwrap();
    assert!(m.controller.command(Command::Extrude(10.0, 5.0)).is_err());
    m.run(120_000);
    assert!(m.controller.status().nozzle.1[0] > 225.0);
    m.controller.command(Command::Extrude(10.0, 5.0)).unwrap();
    m.run(5_000);
    close(m.motors.height(4), 10.0);
    close(m.motors.height(3), 0.0);
    assert_eq!(
        m.controller.command(Command::Head(2)),
        Err(Refusal::CannotDo)
    );
}

#[test]
fn with_one_head_a_person_changes_the_filament() {
    let mut m = homed(COMMON);
    let map = Feeds {
        first: 1,
        by_hand: true,
        // Number 2 is the same as number 0.
        ..feeds(&[(1, 1), (0, 5), (2, 5)])
    };
    m.controller.command(Command::Feeds(map)).unwrap();
    // Two print heads in the file, which warms the next one up before it is due.
    m.start(
        "M104 T1 S200\nM109 T1 S200\nT1\nG1 X50 Y50 Z0.3 F6000\nM83\nG1 X60 E1.5 F1200\n\
        M104 T0 S230\nG1 X70 E1.5\nT0\nM109 T0 S230\nM104 T1 S0\nG1 X80 E1\nT2\nG1 X90 E1\nT1\nG1 X95 E1\n",
    );
    assert!(!m.finish(600));
    let status = m.controller.status();
    assert_eq!(status.state, State::Waiting(Reason::Feed(0)));
    assert_eq!(status.heat_target[0], 230.0);
    m.controller.command(Command::Resume).unwrap();
    assert!(!m.finish(600));
    let status = m.controller.status();
    assert_eq!(status.state, State::Waiting(Reason::Feed(1)));
    m.controller.command(Command::Resume).unwrap();
    assert!(m.finish(600));
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    close(m.motors.height(3), 6.0);
    close(m.position()[0], 95.0);
}

#[test]
fn two_filaments_from_one_head_keep_it_hot() {
    // As Cura has it: the one that is not in use waits at 100 °C.
    let job = "T0\nM104 S200\nM104 T1 S100\nM109 S200\nM109 T1 S100\nM83\nG1 X60 Y50 Z0.3 E1.5 F1200\n\
        M104 T1 S190\nT1\nM109 S190\nM104 T0 S100\nG1 X70 E2 F1200\nT0\nM109 S190\nG1 X80 E1\n";
    for (place, pushed) in [(0, [4.5, 0.0]), (1, [0.0, 4.5])] {
        let mut m = homed(&format!("{COMMON}{SECOND}"));
        let feeds = Feeds {
            from: [place; hs_cnc::FEEDS],
            ..Feeds::default()
        };
        m.controller.command(Command::Feeds(feeds)).unwrap();
        let ended = does(&mut m, job);
        assert_eq!(ended, Some(Ended::Done), "head {place}");
        close(m.motors.height(3), pushed[0]);
        close(m.motors.height(4), pushed[1]);
    }
}
