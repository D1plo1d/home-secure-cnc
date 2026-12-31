// SPDX-License-Identifier: AGPL-3.0-or-later

//! Printers with boards of their own, which have Klipper on them: its own code for boards, run by
//! `tools/own-board`. Without that having been built (`tools/own-board/build.sh`) these pass over
//! everything; CI sets `OWN_BOARD`, and then they do not.

use hs_boards::Wiring;
use hs_cnc::{
    BoardFault, Boards, Command, Does, Ended, Fault, HeatFault, Settings, State, Status, Taped,
};
use motion_sim::board::{Sim, UUID, built};
use motion_sim::machine::Machine;

/// A printer with a board such as BTT's EBB36 on its head: its motor, heater, sensor, fans, X's
/// switch and the probe.
fn settings(uuid: &str) -> (Settings, Wiring) {
    let text = format!(
        "\
[mcu]
serial: /dev/serial0
[mcu EBB]
canbus_uuid: {uuid}
[printer]
kinematics: corexy
max_velocity: 300
max_accel: 5000
max_z_velocity: 15
max_z_accel: 300
[stepper_x]
rotation_distance: 40
microsteps: 16
endstop_pin: ^EBB:PB6
position_endstop: 0
position_max: 250
homing_speed: 50
[stepper_y]
rotation_distance: 40
microsteps: 16
endstop_pin: ^!PA1
position_endstop: 0
position_max: 250
homing_speed: 50
[stepper_z]
rotation_distance: 8
microsteps: 16
endstop_pin: probe:z_virtual_endstop
position_min: -2
position_max: 200
homing_speed: 8
[probe]
pin: ^!EBB:PB8
z_offset: 1.5
x_offset: 0
y_offset: 20
speed: 5
[extruder]
step_pin: EBB:PD0
dir_pin: !EBB:PD1
enable_pin: !EBB:PD2
microsteps: 16
gear_ratio: 50:10
rotation_distance: 22.6789511
nozzle_diameter: 0.4
heater_pin: EBB:PB13
sensor_type: ATC Semitec 104GT-2
sensor_pin: EBB:PA3
pullup_resistor: 2200
control: pid
pid_kp: 21.5
pid_ki: 1.06
pid_kd: 109
min_temp: 0
max_temp: 290
pressure_advance: 0.04
[tmc2209 extruder]
uart_pin: EBB:PB9
run_current: 0.65
sense_resistor: 0.110
stealthchop_threshold: 0
[heater_bed]
sensor_type: EPCOS 100K B57560G104F
control: pid
pid_kp: 54
pid_ki: 0.77
pid_kd: 948
min_temp: 0
max_temp: 110
[fan]
pin: EBB:PA0
[heater_fan own]
pin: EBB:PA1
[input_shaper]
shaper_freq_x: 45
shaper_freq_y: 38
[home_secure]
filament_path: 60
"
    );
    read(&text)
}

fn read(text: &str) -> (Settings, Wiring) {
    let mut out = None;
    let (settings, wiring) = Wiring::read(text, &mut out).expect("the settings make sense");
    (*settings, wiring)
}

/// The machine, unless the board was not built.
fn machine() -> Option<Machine> {
    let Some(path) = built() else {
        assert!(std::env::var("OWN_BOARD").is_err(), "no board there");
        return None;
    };
    let (settings, wiring) = settings(UUID);
    let boards = Sim::new(&path, &settings, wiring, 0);
    Some(Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards))
}

fn status(machine: &Machine) -> Status {
    machine.controller.status()
}

fn board(machine: &mut Machine) -> &mut Sim {
    machine.boards.as_mut().expect("it has one")
}

fn is_ready(machine: &Machine) -> bool {
    status(machine).boards == Boards::Ready
}

fn stopped(machine: &Machine) -> Option<BoardFault> {
    match status(machine).state {
        State::Stopped(Fault::Board(_, fault)) => Some(fault),
        _ => None,
    }
}

#[test]
fn another_board_says_who_it_is() {
    let Some(path) = built() else { return };
    let (settings, wiring) = settings("0123456789ab");
    let boards = Sim::new(&path, &settings, wiring, 0);
    let mut machine = Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards);
    machine.run(500);
    println!("{:02x?}", status(&machine).boards);
    assert!(matches!(
        status(&machine).boards,
        Boards::Missing(0, Some(_))
    ));
    assert!(
        machine
            .controller
            .command(Command::Home([true; 3]))
            .is_err()
    );
}

/// So many layers of a square with walls, some retractions, and a circle in many pieces; and how
/// much filament that takes.
fn job(layers: u8) -> (String, f64) {
    let mut job = String::from("G28\nM104 S210\nM109 S210\nM106 S128\nM83\nG92 E0\n");
    for layer in 1..=layers {
        let z = 0.2 * f32::from(layer);
        job += &format!("G0 X60 Y60 Z{z} F9000\nG1 E1.2 F2100\n");
        for (x, y) in [(120, 60), (120, 120), (60, 120), (60, 60)] {
            job += &format!("G1 X{x} Y{y} E2.0 F6000\n");
        }
        for i in 0..60u8 {
            let (s, c) = (f32::from(i) * 0.105).sin_cos();
            let (x, y) = (90.0 + 20.0 * c, 90.0 + 20.0 * s);
            let e = if i == 0 { 0.0 } else { 0.069 };
            job += &format!("G1 X{x:.3} Y{y:.3} E{e} F4800\n");
        }
        job += "G1 E-1.2 F2100\n";
    }
    (job, f64::from(layers) * (4.0 * 2.0 + 59.0 * 0.069))
}

/// A machine whose head has answered, and whose nozzle is nearly hot.
fn ready(rate: u32, loses: Option<u32>) -> Option<Machine> {
    let mut machine = machine()?;
    board(&mut machine).rate = rate;
    board(&mut machine).loses = loses;
    assert!(machine.until(20, is_ready), "{:?}", status(&machine));
    machine.blocks[0].set(200.0);
    machine.run(700);
    Some(machine)
}

/// Runs the job, and says how much filament went in.
fn print(machine: &mut Machine, job: &str) -> f64 {
    machine.start(job);
    let over = machine.until(200, |machine| {
        let status = status(machine);
        !status.job && status.state != State::Homing
    });
    let status = status(machine);
    assert!(over && status.ended == Some(Ended::Done), "{status:?}");
    machine.run(150);
    machine.position()[3]
}

#[test]
fn prints_with_everything_on_the_head() {
    let Some(mut machine) = ready(1_000_000, None) else {
        return;
    };
    let ms = machine.ms;
    // Most of that is the list of all that its Klipper can do.
    assert!(ms < 1100, "it took {ms} ms");
    let (job, wanted) = job(6);
    machine.watch();
    let fed = print(&mut machine, &job);
    assert!((fed - wanted).abs() < 0.005, "{fed} mm of {wanted}");
    assert_eq!(machine.motors.bad_pulses, 0);
    let waited = board(&mut machine).waited;
    assert!(waited < 16, "{waited} frames at once");

    // The same with everything wired to this chip. The filament goes in at the same time.
    let (settings, _) = settings(UUID);
    let mut wired = Machine::new(settings.profile, [80.0, 60.0, 20.0]);
    wired.blocks[0].set(200.0);
    wired.run(ms);
    wired.watch();
    print(&mut wired, &job);
    let paths = [&machine, &wired].map(|machine| machine.path.clone().unwrap());
    // From where the first filament goes in. How hot each was differs a little, and so when.
    let starts = [0, 1].map(|i| paths[i].iter().position(|at| at[3] > 0.05).unwrap());
    let (mut off, mut across) = (0.0f64, 0.0f64);
    for (a, b) in paths[0][starts[0]..].iter().zip(&paths[1][starts[1]..]) {
        off = off.max((a[3] - b[3]).abs());
        across = across.max((a[0] - b[0]).hypot(a[1] - b[1]).max((a[2] - b[2]).abs()));
    }
    println!("filament {off:.4} mm off, the head {across:.4} mm");
    // At 35 mm/s it goes 0.035 mm in a millisecond, by which the two may start apart.
    assert!(off < 0.04, "{off} mm of filament");
    // 0.15 mm in a millisecond at the most, and what two switches differ by.
    assert!(across < 0.2, "{across} mm");
}

#[test]
fn prints_on_a_slow_bus() {
    let (job, wanted) = job(2);
    for rate in [500_000, 250_000] {
        let Some(mut machine) = ready(rate, None) else {
            return;
        };
        let fed = print(&mut machine, &job);
        assert!((fed - wanted).abs() < 0.005, "{rate}: {fed} mm");
    }
}

/// On a real bus what is not heard is said again at once, by the chips themselves. Should
/// something get lost all the same, it is all there or the machine stops.
#[test]
fn nothing_is_lost_in_silence() {
    let (job, wanted) = job(1);
    let mut whole = 0;
    for loses in [41, 97, 211, 503, 1009, 2003, 4001, 8009, 16_001, 32_003] {
        let Some(mut machine) = machine() else { return };
        board(&mut machine).loses = Some(loses);
        assert!(
            machine.until(60, is_ready),
            "{loses}: {:?}",
            status(&machine)
        );
        machine.blocks[0].set(200.0);
        machine.run(700);
        if is_ready(&machine) && machine.controller.command(Command::Heat(0, 205.0)).is_ok() {
            machine.start(&job);
        }
        machine.until(200, |machine| !status(machine).job);
        machine.run(150);
        let fed = machine.position()[3];
        match status(&machine).ended {
            Some(Ended::Done) => {
                whole += 1;
                assert!((fed - wanted).abs() < 0.005, "{loses}: {fed} mm");
            }
            _ => assert!(
                matches!(status(&machine).state, State::Stopped(_)),
                "{loses}: {:?}",
                status(&machine)
            ),
        }
        println!("1 in {loses}: {:?}, {fed:.3} mm", status(&machine).state);
    }
    assert!(whole > 3, "{whole} of 10");
}

#[test]
fn finds_its_place_as_well_as_with_wires() {
    for (rate, start) in [
        (1_000_000, [80.0, 60.0, 20.0]),
        (1_000_000, [33.3, 10.0, 7.7]),
        (250_000, [12.9, 90.0, 11.1]),
    ] {
        let Some(path) = built() else { return };
        let (settings, wiring) = settings(UUID);
        let mut boards = Sim::new(&path, &settings, wiring, 0);
        boards.rate = rate;
        let mut machine = Machine::new(settings.profile, start).with_boards(boards);
        assert!(machine.until(20, is_ready));
        machine.run(400);
        machine
            .controller
            .command(Command::Home([true; 3]))
            .unwrap();
        assert!(machine.finish(60), "{:?}", status(&machine));
        let (at, known) = (machine.position(), status(&machine).position);
        for i in 0..3 {
            let off = at[i] - f64::from(known[i]);
            println!("{rate} {i}: {off:.4} mm off");
            // Looked at once in a millisecond here, at 25 mm/s for X and Y, and 5 for Z.
            let most = if i == 2 { 0.008 } else { 0.03 };
            assert!(off.abs() < most, "axis {i} is {off} mm off");
        }
    }
}

/// Everything is off, on the machine and on its head.
fn is_off(machine: &mut Machine) {
    assert_eq!(status(machine).heat_target, [0.0; 2]);
    let board = board(machine);
    let heater = board.is_on(|does| *does == Does::Heats(0));
    assert_eq!(heater, Some(false), "the heater is on");
    assert_eq!(board.holds(3), Some(false), "the motor holds");
}

#[test]
fn a_cable_that_comes_off_stops_it() {
    let Some(mut machine) = ready(1_000_000, None) else {
        return;
    };
    let (job, _) = job(20);
    machine.start(&job);
    assert!(machine.until(200, |machine| status(machine).used > 20.0));
    board(&mut machine).plugged = false;
    let ms = machine.ms;
    assert!(machine.until(5, |machine| stopped(machine).is_some()));
    assert_eq!(stopped(&machine), Some(BoardFault::Lost));
    assert!(machine.ms - ms < 700, "after {} ms", machine.ms - ms);
    // Nobody can tell the head to stop heating. Three seconds after it was told last it does
    // that by itself, and its own fan goes on.
    machine.run(3500);
    is_off(&mut machine);
    let fan = board(&mut machine).is_on(|does| *does == Does::NozzleFan);
    assert_eq!(fan, Some(true), "the nozzle's fan is off");
    // It says why until somebody has looked, and does nothing without its head.
    machine.controller.command(Command::Clear).unwrap();
    machine.run(3000);
    assert!(matches!(status(&machine).boards, Boards::Missing(0, None)));
    assert!(machine.controller.command(Command::Heat(0, 100.0)).is_err());
    assert_eq!(status(&machine).state, State::Idle);
    // It is back as soon as it is plugged in.
    board(&mut machine).plugged = true;
    assert!(machine.until(5, is_ready), "{:?}", status(&machine));
    let (job, _) = self::job(1);
    print(&mut machine, &job);
}

#[test]
fn a_cable_that_comes_off_on_the_way_to_a_switch_stops_it_at_once() {
    let Some(mut machine) = ready(1_000_000, None) else {
        return;
    };
    machine
        .controller
        .command(Command::Home([true; 3]))
        .unwrap();
    assert!(machine.until(5, |machine| machine.position()[0] < 60.0));
    board(&mut machine).plugged = false;
    let (ms, at) = (machine.ms, machine.position()[0]);
    assert!(machine.until(5, |machine| stopped(machine).is_some()));
    machine.run(20);
    let went = at - machine.position()[0];
    assert!(machine.ms - ms < 90 && went < 4.0, "{went} mm");
}

#[test]
fn a_sensor_that_comes_off_stops_it() {
    let Some(mut machine) = ready(1_000_000, None) else {
        return;
    };
    machine.controller.command(Command::Heat(0, 215.0)).unwrap();
    machine.run(2000);
    board(&mut machine).sensor_in = false;
    let ms = machine.ms;
    assert!(machine.until(5, |machine| {
        matches!(status(machine).state, State::Stopped(_))
    }));
    assert!(machine.ms - ms < 2000);
    machine.run(200);
    is_off(&mut machine);
    println!("{:?} after {} ms", status(&machine).state, machine.ms - ms);
}

#[test]
fn a_driver_that_loses_its_power_stops_it() {
    // At different moments, as what is on its way to the board just then is not the same.
    for later in 0..12 {
        let Some(mut machine) = ready(1_000_000, None) else {
            return;
        };
        let (job, _) = job(20);
        machine.start(&job);
        assert!(
            machine.until(200, |machine| status(machine).used > 10.0),
            "{:?}",
            status(&machine)
        );
        machine.run(37 * later);
        // It forgets what it was told, and would make other steps of the same pulses.
        board(&mut machine).powered = false;
        machine.run(3);
        board(&mut machine).powered = true;
        assert!(machine.until(3, |machine| stopped(machine).is_some()));
        assert_eq!(stopped(&machine), Some(BoardFault::Driver));
        machine.run(100);
        is_off(&mut machine);
    }
}

#[test]
fn it_does_not_matter_what_the_board_was_told_before() {
    let Some(mut machine) = ready(1_000_000, None) else {
        return;
    };
    let ms = machine.ms;
    board(&mut machine).forget(ms);
    machine.run(20);
    assert!(!is_ready(&machine));
    assert!(machine.until(3, is_ready), "{:?}", status(&machine));
    machine.run(400);
    let (job, wanted) = job(1);
    let fed = print(&mut machine, &job);
    assert!((fed - wanted).abs() < 0.005, "{fed} mm");
}

#[test]
fn stop_is_at_once() {
    let Some(mut machine) = ready(1_000_000, None) else {
        return;
    };
    let (job, _) = job(20);
    machine.start(&job);
    assert!(
        machine.until(200, |machine| status(machine).used > 10.0),
        "{:?}",
        status(&machine)
    );
    machine.controller.command(Command::Stop).unwrap();
    // What the pins still have, a tenth of a second for the heater, and the way there.
    machine.run(250);
    is_off(&mut machine);
    let steps = board(&mut machine).steps[3];
    machine.run(500);
    assert_eq!(board(&mut machine).steps[3], steps);
    // And on it goes.
    machine.controller.command(Command::Clear).unwrap();
    let (job, _) = self::job(1);
    machine.start(&job);
    assert!(machine.finish(200), "{:?}", status(&machine));
    assert_eq!(status(&machine).ended, Some(Ended::Done));
}

/// A printer that is wired as IdeaFormer's IR3 V2 is, but with a bed: a board for the frame and
/// one for the head on one bus, or, with other `ways`, each on a wire of its own. X and Y have
/// one driver each on one wire, and Z's is told by four.
fn all_on_boards(ways: [&str; 2]) -> String {
    let [main, head] = ways;
    format!(
        "\
[mcu]
{main}
[mcu IR3]
{head}
[printer]
kinematics: corexy
max_velocity: 400
max_accel: 10000
max_z_velocity: 20
max_z_accel: 300
[stepper_x]
step_pin: PA15
dir_pin: PA14
enable_pin: !PB5
rotation_distance: 40
microsteps: 32
endstop_pin: IR3:PA8
position_endstop: 0
position_max: 250
homing_speed: 50
[tmc2209 stepper_x]
uart_pin: PC11
run_current: 1.0
stealthchop_threshold: 0
[stepper_y]
step_pin: PA8
dir_pin: PC9
enable_pin: !PB6
rotation_distance: 40
microsteps: 32
endstop_pin: !PB9
position_endstop: 0
position_max: 250
homing_speed: 50
[tmc2209 stepper_y]
uart_pin: PA10
run_current: 1.0
[stepper_z]
step_pin: PC8
dir_pin: !PC6
enable_pin: !PC7
rotation_distance: 8
microsteps: 16
endstop_pin: probe:z_virtual_endstop
position_min: -2
position_max: 200
homing_speed: 8
[tmc2240 stepper_z]
cs_pin: PB12
spi_software_sclk_pin: PB13
spi_software_mosi_pin: PB15
spi_software_miso_pin: PB14
run_current: 0.6
[probe]
pin: ^!IR3:PB12
z_offset: 0.5
speed: 5
[extruder]
step_pin: IR3:PC15
dir_pin: IR3:PC14
enable_pin: !IR3:PA1
microsteps: 16
gear_ratio: 50:10
rotation_distance: 22.6789511
nozzle_diameter: 0.4
heater_pin: IR3:PB10
sensor_type: ATC Semitec 104GT-2
sensor_pin: IR3:PA3
control: pid
pid_kp: 21.5
pid_ki: 1.06
pid_kd: 109
min_temp: -200
max_temp: 290
pressure_advance: 0.04
[tmc2209 extruder]
uart_pin: IR3:PA0
run_current: 0.65
[heater_bed]
heater_pin: PB3
sensor_pin: PC5
sensor_type: ATC Semitec 104GT-2
control: pid
pid_kp: 54
pid_ki: 0.77
pid_kd: 948
min_temp: -200
max_temp: 110
[multi_pin my_fan]
pins: IR3:PB4, IR3:PB5
[fan]
pin: multi_pin:my_fan
[heater_fan own]
pin: IR3:PB6
[temperature_sensor board]
sensor_type: temperature_mcu
sensor_mcu: IR3
[temperature_sensor frame]
sensor_type: temperature_mcu
max_temp: 90
[filament_switch_sensor runout]
switch_pin: !PA1
[output_pin beeper]
pin: PC4
pwm: True
cycle_time: 0.001
[neopixel lights]
pin: PB8
chain_count: 12
[input_shaper]
shaper_freq_x: 45
shaper_freq_y: 38
[home_secure]
filament_path: 60
"
    )
}

/// The same machine with everything wired to this chip.
fn wired(text: &str) -> Machine {
    let (settings, _) = read(text);
    Machine::new(settings.profile, [80.0, 60.0, 20.0])
}

fn with_boards(text: &str) -> Option<Machine> {
    let path = built()?;
    let (settings, wiring) = read(text);
    assert_eq!(wiring.takes().motors[..4], [true; 4]);
    let boards = Sim::new(&path, &settings, wiring, 0);
    Some(Machine::new(settings.profile, [80.0, 60.0, 20.0]).with_boards(boards))
}

/// A bus and wires that the boards may be on, and how fast.
const WAYS: [([&str; 2], u32); 4] = [
    (
        ["canbus_uuid: d13b37b7eca8", "canbus_uuid: ef8cf24c2b30"],
        1_000_000,
    ),
    (["serial: uart1", "serial: uart2"], 1_000_000),
    (
        ["serial: uart1\nbaud: 1000000", "serial: usb:30FF"],
        1_000_000,
    ),
    (["serial: uart1", "canbus_uuid: ef8cf24c2b30"], 500_000),
];

#[test]
fn prints_with_everything_on_boards() {
    if built().is_none() {
        return;
    }
    let (job, wanted) = job(3);
    for (ways, rate) in WAYS {
        let text = all_on_boards(ways);
        let Some(mut machine) = with_boards(&text) else {
            return;
        };
        board(&mut machine).rate = rate;
        assert!(machine.until(20, is_ready), "{:?}", status(&machine));
        let ms = machine.ms;
        println!("{ways:?}: ready after {ms} ms");
        machine.blocks[0].set(200.0);
        machine.run(700);
        machine.watch();
        (board(&mut machine).busiest, board(&mut machine).busy) = (0.0, (0.0, 0.0));
        let fed = print(&mut machine, &job);
        assert!((fed - wanted).abs() < 0.005, "{fed} mm of {wanted}");
        assert_eq!(machine.motors.bad_pulses, 0);
        let (at, known) = (machine.position(), status(&machine).position);
        for i in 0..3 {
            let off = at[i] - f64::from(known[i]);
            // A switch is looked at once in a while: how late that is depends on when.
            assert!(off.abs() < 0.04, "axis {i} is {off} mm off");
        }
        let mut wired = wired(&text);
        wired.blocks[0].set(200.0);
        wired.run(ms + 700);
        wired.watch();
        print(&mut wired, &job);
        let paths = [&machine, &wired].map(|machine| machine.path.clone().unwrap());
        let starts = [0, 1].map(|i| paths[i].iter().position(|at| at[3] > 0.05).unwrap());
        let (mut off, mut across) = (0.0f64, 0.0f64);
        for (a, b) in paths[0][starts[0]..].iter().zip(&paths[1][starts[1]..]) {
            off = off.max((a[3] - b[3]).abs());
            across = across.max((a[0] - b[0]).hypot(a[1] - b[1]).max((a[2] - b[2]).abs()));
        }
        let boards = board(&mut machine);
        println!(
            "filament {off:.4} mm off, the head {across:.4} mm; the bus is busy {:.0}% of the time, \
             {:.0}% at most, {} frames at once",
            100.0 * boards.busy.0 / boards.busy.1,
            100.0 * boards.busiest,
            boards.waited
        );
        assert!(off < 0.04, "{off} mm of filament");
        assert!(across < 0.2, "{across} mm");
    }
}

/// X and Y have no switch: their motors feel that they are at their end, and stop by themselves.
#[test]
fn finds_its_end_without_switches() {
    if built().is_none() {
        return;
    }
    let swap = |text: String, from: &str, to: &str| {
        assert!(text.contains(from), "{from}");
        text.replace(from, to)
    };
    for (ways, rate) in [WAYS[0], WAYS[3]] {
        let text = all_on_boards(ways);
        let text = swap(
            text,
            "endstop_pin: IR3:PA8\nposition_endstop: 0",
            "endstop_pin: tmc2209_stepper_x:virtual_endstop\nposition_endstop: 250\n\
             homing_retract_dist: 0",
        );
        let text = swap(
            text,
            "endstop_pin: !PB9\nposition_endstop: 0",
            "endstop_pin: tmc2209_stepper_y: virtual_endstop\nposition_endstop: 250\n\
             homing_retract_dist: 0",
        );
        let text = swap(text, "homing_speed: 50", "homing_speed: 30");
        let text = swap(
            text,
            "uart_pin: PC11\n",
            "uart_pin: PC11\ndiag_pin: ^PE15\ndriver_SGTHRS: 65\n",
        );
        let text = swap(
            text,
            "uart_pin: PA10\n",
            "uart_pin: PA10\ndiag_pin: ^PE13\ndriver_SGTHRS: 65\n",
        );
        let Some(mut machine) = with_boards(&text) else {
            return;
        };
        board(&mut machine).rate = rate;
        assert!(machine.until(20, is_ready), "{:?}", status(&machine));
        for _ in 0..2 {
            machine
                .controller
                .command(Command::Home([true; 3]))
                .unwrap();
            assert!(machine.finish(90), "{:?}", status(&machine));
            let (at, known) = (machine.position(), status(&machine).position);
            for i in 0..3 {
                let off = at[i] - f64::from(known[i]);
                println!("{ways:?} {i}: at {:.3}, {off:.4} mm off", at[i]);
                assert!(off.abs() < 0.04, "axis {i} is {off} mm off");
            }
        }
        // An axis that was not looked for to the end does not count for the next, and what the
        // board says of the last time not for this one.
        let there = |machine: &Machine, axes: &[usize]| {
            let (at, known) = (machine.position(), status(machine).position);
            for i in axes {
                let off = at[*i] - f64::from(known[*i]);
                // Where it stopped is reckoned from when: two milliseconds at 50 mm/s.
                assert!(off.abs() < 0.1, "axis {i} is {off} mm off");
            }
        };
        machine.start("G90\nG1 X100 Y100 Z20 F9000\n");
        assert!(machine.finish(60));
        let home = |machine: &mut Machine, axes| {
            let command = Command::Home(axes);
            machine.controller.command(command).unwrap();
        };
        machine.start("G28 Y\n");
        machine.run(700);
        machine.controller.command(Command::Cancel).unwrap();
        machine.run(1500);
        assert_eq!(status(&machine).state, State::Idle);
        home(&mut machine, [true, false, false]);
        assert!(machine.finish(60), "{:?}", status(&machine));
        there(&machine, &[0]);
        for later in 0..30 {
            machine.run(3 * later);
            home(&mut machine, [false, true, false]);
            assert!(machine.finish(60), "{:?}", status(&machine));
            there(&machine, &[0, 1]);
            machine.start("G90\nG1 Y240 F9000\n");
            assert!(machine.finish(60), "{:?}", status(&machine));
            assert_eq!(status(&machine).ended, Some(Ended::Done));
        }
        // And it goes where it is told after that, and prints. No frame lets it stand where it is
        // now, a little beyond its end.
        machine.start("G90\nG1 X240 Y240 F9000\n");
        assert!(machine.finish(60), "{:?}", status(&machine));
        machine.blocks[0].set(200.0);
        machine.run(400);
        let (job, wanted) = job(1);
        let fed = print(&mut machine, &job);
        machine.run(100);
        assert!((fed - wanted).abs() < 0.005, "{fed} mm of {wanted}");
        let (at, known) = (machine.position(), status(&machine).position);
        for i in 0..3 {
            assert!(
                (at[i] - f64::from(known[i])).abs() < 0.05,
                "{at:?} {known:?}"
            );
        }
    }
}

/// Three motors for Z, each with a driver of its own on the board, that put a bed straight; the
/// filament of two print heads, of which one is told to go with the other; and a motor with a
/// switch that nothing else has to do with.
#[test]
fn has_more_motors_on_boards() {
    let more = "
[stepper_z1]
step_pin: PD4
dir_pin: !PD5
enable_pin: !PD6
rotation_distance: 8
microsteps: 16
[stepper_z2]
step_pin: PD7
dir_pin: PD8
enable_pin: !PD6
rotation_distance: 8
microsteps: 16
[z_tilt]
z_positions: -10, 150
  260, 20
  260, 280
points: 30, 100
  220, 20
  220, 200
speed: 200
horizontal_move_z: 10
retries: 4
retry_tolerance: 0.02
[extruder1]
step_pin: PD9
dir_pin: PD10
enable_pin: !PD6
microsteps: 16
rotation_distance: 5
nozzle_diameter: 0.4
heater_pin: PD12
sensor_type: ATC Semitec 104GT-2
sensor_pin: PC3
control: pid
pid_kp: 21.5
pid_ki: 1.06
pid_kd: 109
min_temp: 0
max_temp: 290
min_extrude_temp: 0
[manual_stepper gate]
step_pin: PD13
dir_pin: PD14
microsteps: 16
rotation_distance: 10
velocity: 20
endstop_pin: ^!PD15
";
    let text = all_on_boards(WAYS[0].0) + more;
    let Some(mut machine) = with_boards(&text) else {
        return;
    };
    machine.lifts = vec![
        ([-10.0, 150.0], 0.0),
        ([260.0, 20.0], 1.1),
        ([260.0, 280.0], -0.7),
    ];
    machine.ends_of = |at| at > 12.0;
    // Behind two boards whose own warmth is measured.
    machine.blocks[6] = machine.blocks[0];
    machine.blocks[6].set(190.0);
    assert!(machine.until(30, is_ready), "{:?}", status(&machine));
    machine.run(400);
    let run = |machine: &mut Machine, job: &str| {
        machine.start(job);
        assert!(machine.finish(600), "{:?}", status(machine));
        machine.run(150);
        assert_eq!(status(machine).ended, Some(Ended::Done), "{job}");
    };
    run(
        &mut machine,
        "G28\nZ_TILT_ADJUST\nG28 Z\nG1 X150 Y150 Z0.2 F6000\n",
    );
    let middle = machine.askew([125.0, 125.0]);
    for at in [[20.0, 20.0], [230.0, 20.0], [20.0, 230.0]] {
        let off = (machine.askew(at) - middle).abs();
        assert!(off < 0.01, "{off} mm");
    }
    assert!((machine.position()[2] - 0.2).abs() < 0.012);

    // Which motor is which: the first four, those of Z, the second head's, and the gate's.
    let steps = |machine: &mut Machine| board(machine).steps.map(|(steps, _)| steps);
    let before = steps(&mut machine);
    run(
        &mut machine,
        "M302\nT1\nM109 T1 S200\nM83\nG1 E4 F120\nT0\nMANUAL_STEPPER STEPPER=gate ENABLE=1 SET_POSITION=0 MOVE=30 STOP_ON_ENDSTOP=1\n",
    );
    let after = steps(&mut machine);
    let went = [3, 6, 7].map(|motor| after[motor] - before[motor]);
    // The first head's stands still, and the gate's goes until its switch is pressed.
    assert_eq!(went[0], 0);
    assert!((went[1] - 4 * 640).abs() <= 1, "{went:?}");
    let gate = went[2] as f64 / 320.0;
    assert!((12.0..13.0).contains(&gate), "{gate} mm");
}

/// Two carriages on the belts of a hybrid: the second one's motor goes by a line of its own.
#[test]
fn a_motor_with_a_line_of_its_own_is_on_a_board() {
    let second = "
[dual_carriage]
axis: x
step_pin: PD9
dir_pin: !PD10
enable_pin: !PD6
endstop_pin: ^!PD15
rotation_distance: 40
microsteps: 32
position_min: 10
position_max: 290
position_endstop: 290
homing_speed: 60
safe_distance: 40
";
    let text = all_on_boards(WAYS[0].0).replace("corexy", "hybrid_corexy") + second;
    let Some(mut machine) = with_boards(&text) else {
        return;
    };
    machine.others[0] = 200.0;
    assert!(machine.until(30, is_ready), "{:?}", status(&machine));
    let mut does = |job: &str, first: f64, second: f64, y: f64| {
        machine.start(job);
        assert!(machine.finish(600), "{:?}", status(&machine));
        machine.run(150);
        assert_eq!(status(&machine).ended, Some(Ended::Done), "{job}");
        let at = machine.position();
        let other = machine.others[0] + machine.motors.gone()[3];
        let right = [(at[0], first), (other, second), (at[1], y)];
        assert!(
            right.iter().all(|(is, should)| (is - should).abs() < 0.05),
            "{right:?}"
        );
    };
    does("G28 X Y\n", 0.0, 290.0, 0.0);
    does(
        "G28 Z\nG1 X100 Y50 F6000\nSET_DUAL_CARRIAGE CARRIAGE=1\nG1 X200 Y80\n",
        100.0,
        200.0,
        80.0,
    );
    does(
        "SET_DUAL_CARRIAGE CARRIAGE=0\nSET_DUAL_CARRIAGE CARRIAGE=1 MODE=MIRROR\nG1 X60 Y30\n",
        60.0,
        240.0,
        30.0,
    );
}

/// Sovol's way to find out how high the nozzle is over its probe: it presses on a pad beside the
/// bed, and the board stops it.
#[test]
fn a_nozzle_finds_out_how_high_it_is() {
    if built().is_none() {
        return;
    }
    let text = all_on_boards(WAYS[0].0)
        + "[probe_pressure]\npin: ^!PE12\nspeed: 1.0\n[z_offset_calibration]\n\
           center_xy_position: 125, 125\nendstop_xy_position: 230, 240\nz_hop: 10\n\
           z_hop_speed: 15\n[save_variables]\nfilename: x\n[gcode_macro KEEP]\ngcode:\n \
           SAVE_VARIABLE VARIABLE=offsetadjust VALUE=\"'0.05'\"\n";
    let text = text.replace(
        "z_offset: 0.5",
        "z_offset: 0.5\ny_offset: 10\nx_offset: -17",
    );
    let Some(mut machine) = with_boards(&text) else {
        return;
    };
    machine.set_macros(&text).unwrap();
    // The probe feels metal, and that is a little below the pad's top.
    machine.bed = |x, y| {
        let near = (x - 230.0).abs() < 8.0 && (y - 240.0).abs() < 8.0;
        if near { 1.2 - 0.75 } else { 0.0 }
    };
    machine.pad = Some(([230.0, 240.0], 1.2));
    assert!(machine.until(20, is_ready), "{:?}", status(&machine));
    for (off, adjust) in [(0.13, 0.0), (-0.21, 0.05)] {
        machine.probe_off = off;
        let keep = if adjust > 0.0 { "KEEP\n" } else { "" };
        machine.start(&format!(
            "G28\n{keep}Z_OFFSET_CALIBRATION\nG1 X100 Y100 Z5 F6000\n"
        ));
        let mut deepest = f64::INFINITY;
        while machine.controller.status().job {
            machine.step();
            let at = machine.position();
            if (at[0] - 230.0).abs() < 1.0 && (at[1] - 240.0).abs() < 1.0 {
                deepest = deepest.min(at[2]);
            }
            assert!(machine.ms < 300_000, "{:?}", status(&machine));
        }
        assert_eq!(
            status(&machine).ended,
            Some(Ended::Done),
            "{:?}",
            machine.said
        );
        machine.run(50);
        // The nozzle really is as high as the job said, and by as much higher as somebody wants.
        let up = machine.position()[2];
        println!(
            "the nozzle is at {up:.4} for 5, and pressed {:.4} deep",
            1.2 - deepest
        );
        assert!((up - 5.0 - adjust).abs() < 0.01, "{up}");
        assert!(deepest > 1.2 - 0.02, "it pressed {} deep", 1.2 - deepest);
    }
}

/// Four motors lift the gantry, each at a corner that hangs a little higher or lower.
#[test]
fn a_gantry_gets_level() {
    if built().is_none() {
        return;
    }
    let mut text = all_on_boards(WAYS[0].0);
    for (i, [step, dir, enable, uart]) in [
        ["PD3", "PD0", "PD5", "PD2"],
        ["PE7", "!PD6", "PD7", "PE8"],
        ["PD11", "PD12", "PD13", "PD10"],
    ]
    .iter()
    .enumerate()
    {
        let i = i + 1;
        text += &format!(
            "[stepper_z{i}]\nstep_pin: {step}\ndir_pin: {dir}\nenable_pin: !{enable}\n\
             microsteps: 16\nrotation_distance: 8\n[tmc2209 stepper_z{i}]\nuart_pin: {uart}\n\
             run_current: 0.6\n"
        );
    }
    text += "[quad_gantry_level]\ngantry_corners:\n  -60, -10\n  310, 320\npoints:\n  30, 30\n  \
             30, 220\n  220, 220\n  220, 30\nspeed: 200\nhorizontal_move_z: 10\n\
             retry_tolerance: 0.02\nretries: 5\nmax_adjust: 30\n";
    let Some(mut machine) = with_boards(&text) else {
        return;
    };
    machine.lifts = vec![
        ([-60.0, -10.0], 0.0),
        ([-60.0, 320.0], 2.1),
        ([310.0, 320.0], -1.4),
        ([310.0, -10.0], 0.9),
    ];
    assert!(machine.until(20, is_ready), "{:?}", status(&machine));
    let apart = |machine: &Machine| {
        let places = [[30.0, 30.0], [30.0, 220.0], [220.0, 220.0], [220.0, 30.0]];
        let heights = places.map(|at| machine.askew(at));
        let [least, most] = [f64::min, f64::max].map(|f| heights.into_iter().reduce(f).unwrap());
        most - least
    };
    let before = apart(&machine);
    machine.start("G28\nQUAD_GANTRY_LEVEL\nG28 Z\nG1 X125 Y125 Z10 F6000\n");
    assert!(machine.finish(200), "{:?}", status(&machine));
    assert_eq!(status(&machine).ended, Some(Ended::Done));
    let after = apart(&machine);
    println!("{before:.3} mm apart before, {after:.4} mm after");
    assert!(before > 1.0 && after < 0.02, "{after} mm apart");
    // The motors are where the controller believes them to be, over the middle.
    let up = machine.position()[2];
    assert!((up - 10.0).abs() < 0.02, "{up}");
}

/// One motor is switched off by itself, and holds again as soon as it has to move.
#[test]
fn one_motor_is_let_go_of() {
    let Some(mut machine) = with_boards(&all_on_boards(WAYS[0].0)) else {
        return;
    };
    assert!(machine.until(20, is_ready), "{:?}", status(&machine));
    machine.start("G28\nG1 X50 Y50 Z10 F6000\nSET_STEPPER_ENABLE STEPPER=stepper_x ENABLE=0\nG1 Y60\nG4 P1000\nG1 X60\nG4 P1000\n");
    let mut seen = Vec::new();
    while machine.controller.status().job {
        machine.step();
        let boards = board(&mut machine);
        let holds = [0, 1].map(|axis| boards.holds(axis) == Some(true));
        if seen.last() != Some(&holds) {
            seen.push(holds);
        }
        assert!(machine.ms < 200_000);
    }
    let [.., before, limp, after] = seen[..] else {
        panic!("{seen:?}");
    };
    assert_eq!([before, limp, after], [[true; 2], [false, true], [true; 2]]);
    assert_eq!(status(&machine).ended, Some(Ended::Done));
    assert!((machine.position()[0] - 60.0).abs() < 0.05);
}

/// Z's driver is one that is told twenty bits at a time, and a job has them give more and less.
#[test]
fn drivers_are_told_what_a_job_says() {
    if built().is_none() {
        return;
    }
    let text = all_on_boards(WAYS[0].0);
    let short = "[tmc2660 stepper_z]\nsense_resistor: 0.051\ncs_pin: PB12\nspi_software";
    let text = text.replace("[tmc2240 stepper_z]\ncs_pin: PB12\nspi_software", short);
    assert!(text.contains(short));
    let text = text.replacen("run_current: 0.6\n", "run_current: 1.1\n", 1);
    let Some(mut machine) = with_boards(&text) else {
        return;
    };
    assert!(machine.until(20, is_ready), "{:?}", status(&machine));
    machine.run(100);
    // As Klipper works them out.
    let gives = |machine: &mut Machine| {
        let boards = board(machine);
        let [x, y, z, ..] = boards.gives(0);
        ([x, y, z], boards.gives(1)[0])
    };
    let usual = ([31, 31, 14], 20);
    assert_eq!(gives(&mut machine), usual);
    let (job, _) = job(1);
    machine.blocks[0].set(200.0);
    machine.run(400);
    let less = "SET_TMC_CURRENT STEPPER=stepper_x CURRENT=0.5\n\
                SET_TMC_CURRENT STEPPER=stepper_z CURRENT=0.7\n\
                SET_TMC_FIELD STEPPER=extruder FIELD=irun VALUE=9\nG28\nG90\nG1 X20 F6000\nG4 P400\n";
    machine.start(&format!("{less}M400\nG4 P20000\n"));
    assert!(
        machine.until(60, |m| (status(m).position[0] - 20.0).abs() < 0.01),
        "{:?}",
        status(&machine)
    );
    machine.run(500);
    assert_eq!(
        gives(&mut machine),
        ([15, 31, 9], 9),
        "{:?}",
        status(&machine)
    );
    assert!(machine.finish(60), "{:?}", status(&machine));
    // What a job has said counts for that one.
    print(&mut machine, &job);
    assert_eq!(gives(&mut machine), usual);
    // One that has forgotten everything stops it.
    board(&mut machine).powered = false;
    machine.run(3);
    board(&mut machine).powered = true;
    assert!(machine.until(3, |machine| stopped(machine).is_some()));
    assert_eq!(stopped(&machine), Some(BoardFault::Driver));
}

/// One whose clock has to be made to run first.
#[test]
fn a_clock_begins_before_anything_moves() {
    if built().is_none() {
        return;
    }
    let text = all_on_boards(WAYS[0].0);
    let whole = text.replace("[tmc2240 stepper_z]", "[tmc5262 stepper_z]");
    assert_ne!(whole, text);
    let Some(mut machine) = with_boards(&whole) else {
        return;
    };
    assert!(machine.until(20, is_ready), "{:?}", status(&machine));
    machine.run(100);
    // As Klipper works it out: the least range that is enough, and of 250.
    let gives = |machine: &mut Machine| board(machine).gives(0)[2];
    let usual = gives(&mut machine);
    let amperes = f64::from(usual) / 250.0 * 18.0 / 48.0 * 3.0 / 2f64.sqrt();
    assert!(
        (amperes - 0.6).abs() < 0.002 || (amperes - 0.8).abs() < 0.002,
        "{usual} is {amperes}"
    );
    machine.start("SET_TMC_CURRENT STEPPER=stepper_z CURRENT=0.4\nG28\nG1 Z5 F600\nINIT_TMC STEPPER=stepper_z\nG4 P500\n");
    assert!(machine.finish(60), "{:?}", status(&machine));
    machine.run(100);
    assert!(gives(&mut machine) < usual);
    // What a job has said counts for that one.
    machine.start("G28\nG1 Z5 F600\n");
    assert!(machine.finish(60), "{:?}", status(&machine));
    assert_eq!(gives(&mut machine), usual);
    // One that has forgotten everything stops it.
    board(&mut machine).powered = false;
    machine.run(3);
    board(&mut machine).powered = true;
    assert!(machine.until(3, |machine| stopped(machine).is_some()));
    assert_eq!(stopped(&machine), Some(BoardFault::Driver));
}

/// Thermocouples and platinum that chips read on the board, which say it in numbers.
#[test]
fn chips_read_what_is_hot() {
    if built().is_none() {
        return;
    }
    for (kind, more) in [
        ("MAX31855", ""),
        ("MAX31856", "tc_type: J\ntc_averaging_count: 4\n"),
        ("MAX31865", "rtd_num_of_wires: 3\n"),
        ("MAX6675", ""),
    ] {
        let text = all_on_boards(WAYS[0].0);
        let was = "sensor_type: ATC Semitec 104GT-2\nsensor_pin: IR3:PA3\n";
        assert!(text.contains(was));
        let now = format!("sensor_type: {kind}\nsensor_pin: IR3:PA4\nspi_bus: spi1\n{more}");
        let text = text
            .replace(was, &now)
            .replace("min_temp: -200", "min_temp: 0");
        let Some(mut machine) = with_boards(&text) else {
            return;
        };
        assert!(
            machine.until(20, is_ready),
            "{kind}: {:?}",
            status(&machine)
        );
        machine.run(1000);
        let heat = status(&machine).heat[0];
        assert!((heat - machine.blocks[0].now).abs() < 0.3, "{kind}: {heat}");
        machine.controller.command(Command::Heat(0, 210.0)).unwrap();
        assert!(machine.until(200, |m| (status(m).heat[0] - 210.0).abs() < 0.5));
        let is = machine.blocks[0].now;
        assert!((is - 210.0).abs() < 2.0, "{kind}: {is}");
        // It comes off, or its chip does.
        board(&mut machine).sensor_in = false;
        assert!(machine.until(5, |m| matches!(status(m).state, State::Stopped(_))));
        machine.run(200);
        is_off(&mut machine);
    }
}

/// Chips that say by two wires how warm it is, of which one is not there for a while.
#[test]
fn chips_say_how_warm_the_air_is() {
    if built().is_none() {
        return;
    }
    let air = "[temperature_sensor air]\nsensor_type: LM75\ni2c_bus: i2c1\ni2c_address: 73\n\
               [temperature_sensor cabinet]\nsensor_type: HTU21D\ni2c_mcu: IR3\nmax_temp: 60\n\
               [heater_bed]";
    let text = all_on_boards(WAYS[0].0).replace("[heater_bed]", air)
        + "[gcode_macro AIR]\ngcode:\n {% set it = printer['htu21d cabinet'] %}\n \
           RESPOND MSG=\"{it.temperature} {it.humidity} {printer['lm75 air']}\"\n";
    let Some(mut machine) = with_boards(&text) else {
        return;
    };
    machine.set_macros(&text).unwrap();
    assert!(machine.until(20, is_ready), "{:?}", status(&machine));
    // These two come first.
    let is = |machine: &Machine, wanted: f32| {
        let mut all = status(machine).extras.into_iter();
        all.any(|[reads, ..]| (reads - wanted).abs() < 0.01)
    };
    machine.blocks[4].set(31.5);
    machine.blocks[5].set(45.2);
    machine.run(2500);
    assert!(is(&machine, (machine.blocks[4].now * 2.0).round() / 2.0));
    let reads = |machine: &Machine| {
        let mut all = status(machine).extras.into_iter();
        all.any(|[reads, ..]| (reads - machine.blocks[5].now).abs() < 0.3 && reads > 26.0)
    };
    assert!(reads(&machine), "{:?}", status(&machine).extras);
    // A macro is told the same, and how damp it is: these say the same bits for both.
    machine.start("AIR\n");
    machine.run(500);
    let said = machine
        .macros
        .says()
        .lines
        .back()
        .cloned()
        .unwrap_or_default();
    let mut parts = said
        .split(' ')
        .skip_while(|part| part.parse::<f32>().is_err());
    let mut part = || parts.next().and_then(|n| n.parse::<f32>().ok());
    let (temp, damp) = (part().expect(&said), part().expect(&said));
    let raw = (temp + 46.85) / 175.72;
    assert!((damp - (raw * 125.0 - 6.0)).abs() < 0.1, "{said}");
    assert!(said.contains("{'temperature': 31"), "{said}");
    // It is warmer than it may be.
    machine.blocks[5].set(80.0);
    let hot = State::Stopped(Fault::Heat(5, HeatFault::TooHot));
    assert!(machine.until(15, |machine| status(machine).state == hot));

    // Or nobody answers any more.
    let mut machine = with_boards(&text).unwrap();
    assert!(machine.until(20, is_ready), "{:?}", status(&machine));
    board(&mut machine).paired_in = false;
    let gone = |i| State::Stopped(Fault::Heat(i, HeatFault::Sensor));
    let is_gone = |machine: &Machine| {
        // A board with a Klipper of 2024 stops by itself then.
        let states = [
            gone(4),
            gone(5),
            State::Stopped(Fault::Board(0, BoardFault::Stopped)),
        ];
        let twice = State::Stopped(Fault::Board(1, BoardFault::Stopped));
        states.contains(&status(machine).state) || status(machine).state == twice
    };
    assert!(machine.until(20, is_gone), "{:?}", status(&machine));
}

/// Lights that chips on two wires see to, one with more pins, one that measures voltages, and buttons
/// that share a wire.
#[test]
fn chips_have_lights_pins_and_sensors() {
    if built().is_none() {
        return;
    }
    let more = "[pca9533 bar]\ni2c_bus: i2c1\ninitial_red: 1\n\
        [pca9632 logo]\ni2c_mcu: IR3\ni2c_address: 99\ncolor_order: BGRW\n\
        [dotstar dots]\ndata_pin: PE1\nclock_pin: PE2\nchain_count: 7\n\
        [sx1509 more]\ni2c_address: 62\n\
        [output_pin lamp]\npin: sx1509_more:PIN_3\n\
        [output_pin dim]\npin: !sx1509_more:PIN_9\npwm: True\nhardware_pwm: True\nvalue: 0.2\n\
        [ads1x1x volts]\nchip: ADS1115\npga: 6.144V\naddress_pin: SDA\n\
        [temperature_sensor inlet]\nsensor_type: ATC Semitec 104GT-2\nsensor_pin: volts:AIN0\n\
        [temperature_sensor outlet]\nsensor_type: Generic 3950\nsensor_pin: volts:AIN2\n\
        [static_pwm_clock beat]\npin: PE5\nfrequency: 1000\n\
        [gcode_button up]\npin: PA5\nanalog_range: 900, 1100\npress_gcode:\n  M117 a\n\
        [gcode_button down]\npin: PA5\nanalog_range: 2100, 2300\nanalog_pullup_resistor: 4700\npress_gcode:\n  M117 b\n\
        [heater_bed]";
    let text = all_on_boards(WAYS[0].0).replace("[heater_bed]", more);
    let Some(mut machine) = with_boards(&text) else {
        return;
    };
    assert!(
        machine.until(20, is_ready),
        "{:?} {:?}",
        status(&machine),
        board(&mut machine).lacks
    );
    machine.run(3000);
    let told = |machine: &mut Machine, which: usize, address: u8| {
        let all = board(machine).told(which);
        let head = format!("{address}: ");
        let all = all.lines().filter_map(|line| line.strip_prefix(&*head));
        all.map(String::from).collect::<Vec<_>>()
    };
    assert_eq!(told(&mut machine, 0, 98), ["2 85", "4 170", "5 1"]);
    let logo = ["0 0", "1 21", "2 0", "3 0", "4 0", "5 0", "8 0"];
    assert_eq!(told(&mut machine, 1, 99), logo);
    let all = told(&mut machine, 0, 62);
    assert_eq!(all[..4], ["125 18", "125 52", "30 64", "31 16"]);
    let is = |all: &[String], number: &str| {
        let mut all = all
            .iter()
            .rev()
            .filter_map(|line| line.strip_prefix(number));
        all.next().unwrap().to_string()
    };
    // The one that is the other way round is on for four fifths then.
    assert_eq!(
        (is(&all, "16 "), is(&all, "77 ")),
        ("0 0".into(), "51".into())
    );
    assert_eq!(is(&all, "14 "), "253 247");
    // The two sensors have their turns.
    let warm = |machine: &Machine| {
        let all = status(machine).extras.map(|[reads, ..]| reads);
        [4, 5].map(|block| {
            let is = machine.blocks[block].now;
            all.iter().any(|reads| (reads - is).abs() < 0.3)
        })
    };
    machine.blocks[4].set(41.0);
    machine.blocks[5].set(63.0);
    machine.run(2500);
    assert_eq!(warm(&machine), [true; 2], "{:?}", status(&machine).extras);

    machine.start(
        "SET_LED LED=logo RED=1 BLUE=0.5\nSET_LED LED=bar RED=0 GREEN=0.5\nSET_LED LED=dots INDEX=2 RED=1\n\
         SET_PIN PIN=lamp VALUE=1\nSET_PIN PIN=dim VALUE=1\nG4 P500\n",
    );
    assert!(machine.finish(20));
    machine.run(500);
    assert_eq!(told(&mut machine, 0, 98).last().unwrap(), "5 12");
    let logo = told(&mut machine, 1, 99);
    assert_eq!(logo[7..], ["2 128", "4 255", "8 34"]);
    let all = told(&mut machine, 0, 62);
    assert_eq!(
        (is(&all, "16 "), is(&all, "77 ")),
        ("0 8".into(), "255".into())
    );

    // The last two are none: a door, and the power.
    let pressed = |machine: &Machine| status(machine).buttons & 0x3f;
    assert_eq!(pressed(&machine), 0);
    for (which, is) in [(0, 1), (1, 2)] {
        machine.buttons[which] = true;
        machine.run(150);
        assert_eq!(pressed(&machine), is);
        machine.buttons[which] = false;
        machine.run(150);
        assert_eq!(pressed(&machine), 0);
    }

    for (wrong, right) in [
        ("sx1509_more:PIN_3", "sx1509_more:PIN_16"),
        ("volts:AIN0", "volts:AIN7"),
        ("hardware_pwm: True\n", ""),
        ("chip: ADS1115", "chip: ADS1220"),
        ("enable_pin: !PB5", "enable_pin: sx1509_more:PIN_1"),
    ] {
        assert!(text.contains(wrong), "{wrong}");
        let text = text.replacen(wrong, right, 1);
        let refused = Wiring::read(&text, &mut None).is_err();
        // Which pins a chip has the board finds out.
        assert!(refused || right.ends_with("16"), "{right}");
    }
}

/// What says how far a motor has turned is asked at each step of it, there and back.
#[test]
fn a_magnet_says_how_far_a_motor_has_turned() {
    for kind in hs_cnc::ANGLES {
        let more = format!(
            "[angle one]\nsensor_type: {kind}\ncs_pin: PB12\nspi_bus: spi2\nstepper: stepper_x\n[heater_bed]"
        );
        let text = all_on_boards(WAYS[0].0).replace("[heater_bed]", &more);
        let Some(mut machine) = with_boards(&text) else {
            return;
        };
        machine.set_macros(&text).unwrap();
        assert!(machine.until(20, is_ready), "{:?}", status(&machine));
        machine.run(1000);
        let mut says = |line: &str| {
            let before = machine.macros.says().count;
            machine.start(&format!("{line} CHIP=one\n"));
            assert!(machine.finish(400), "{line}");
            let says = machine.macros.says();
            let new = (says.count - before) as usize;
            let from = says.lines.len() - new;
            let ended = machine.controller.status().ended;
            let lines: Vec<String> = says.lines.iter().skip(from).cloned().collect();
            (lines.join("\n"), ended == Some(Ended::Done))
        };
        let (said, is_done) = says("ANGLE_CALIBRATE");
        assert!(is_done, "{said}");
        assert!(said.starts_with("angle: stddev=0.000 "), "{said}");

        // Those that have registers which anybody asks for.
        let registers = match kind {
            "tle5012b" => "ANGLE REG[0x08] = 0x0001",
            "mt6816" => "ANGLE REG[0x83] = ",
            "mt6826s" => "REG[0x0008] = 0x00",
            _ => "",
        };
        let (said, is_done) = says("ANGLE_DEBUG_READ REG=0x08");
        assert!(
            said.starts_with(registers) && is_done != registers.is_empty(),
            "{said}"
        );
        let (_, is_done) = says("ANGLE_DEBUG_WRITE REG=0x08 VAL=0x801");
        assert_eq!(is_done, kind == "tle5012b");
        if is_done {
            let (said, _) = says("ANGLE_DEBUG_READ REG=8");
            assert_eq!(said, "ANGLE REG[0x08] = 0x0801");
        }
        let (said, is_done) = says("ANGLE_CHIP_CALIBRATE");
        assert_eq!(is_done, kind == "mt6826s");
        assert_eq!(
            is_done,
            said.contains("Status: Calibration Successful"),
            "{said}"
        );

        says("SAVE_CONFIG");
        let found = machine.macros.take_findings(&[None; 0]).unwrap();
        let (section, key, angles) = &found[0];
        assert_eq!((&**section, &**key), ("angle one", "calibrate"));
        let angles: Vec<f64> = angles.split(',').map(|is| is.parse().unwrap()).collect();
        assert_eq!(angles.len(), 200);
        // Each of them at a whole step, by what `board.c` makes of that.
        let there = |step: u32| {
            let part = f64::from(step) / 200.0;
            (part + 0.3 + 0.04 * part * (1.0 - part)) * 65536.0 % 65535.0
        };
        for is in angles {
            let near = (0..200).map(|step| (there(step) - is).abs());
            let near = near.reduce(f64::min).unwrap();
            assert!(near < 6.0, "{kind}: {is} is {near} from the nearest");
        }
    }
}

/// What is in drivers, on wires with buttons, and what else can be asked or told only once.
#[test]
fn boards_say_what_is_in_them() {
    let more = "[gcode_button up]\npin: PA5\nanalog_range: 900, 1100\npress_gcode:\n  M117 a\n\
        [mcp4018 pot]\ni2c_bus: i2c1\nscale: 2\nwiper: 1\n[heater_bed]";
    let text = all_on_boards(WAYS[0].0).replace("[heater_bed]", more);
    let Some(mut machine) = with_boards(&text) else {
        return;
    };
    machine.set_macros(&text).unwrap();
    assert!(machine.until(20, is_ready), "{:?}", status(&machine));
    machine.run(1000);
    let mut says = |line: &str| {
        let before = machine.macros.says().count;
        machine.start(&format!("{line}\n"));
        assert!(machine.finish(60), "{line}");
        let says = machine.macros.says();
        let new = (says.count - before) as usize;
        let from = says.lines.len() - new;
        let ended = machine.controller.status().ended;
        let lines: Vec<String> = says.lines.iter().skip(from).cloned().collect();
        (lines.join("\n"), ended)
    };
    let (all, ended) = says("DUMP_TMC STEPPER=stepper_x");
    assert_eq!(ended, Some(Ended::Done), "{all}");
    let has = |what: &str| {
        assert!(
            all.lines().any(|line| line.starts_with(what)),
            "{what} {all}"
        )
    };
    assert!(all.starts_with("========== Write-only registers =========="));
    // What Klipper says of the same settings.
    has("IHOLD_IRUN: 00081f1f ihold=31 irun=31 iholddelay=8");
    has("GCONF:      000001c0 pdn_disable=1 mstep_reg_select=1 multistep_filt=1");
    has("SG_RESULT:");
    assert_eq!(all.lines().count(), 2 + 7 + 15, "{all}");
    let (one, _) = says("DUMP_TMC STEPPER=stepper_z REGISTER=chopconf");
    assert!(
        one.starts_with("CHOPCONF:   ") && one.contains("mres=4(16usteps)"),
        "{one}"
    );
    let (one, _) = says("DUMP_TMC STEPPER=extruder REGISTER=tpowerdown");
    assert_eq!(one, "TPOWERDOWN: 00000014 tpowerdown=20");
    let (_, ended) = says("DUMP_TMC STEPPER=extruder REGISTER=nothing");
    assert!(matches!(ended, Some(Ended::Failed(..))));
    // A field that has nothing to do with how it is set up.
    let (one, _) = says(
        "SET_TMC_FIELD STEPPER=stepper_x FIELD=test_mode VALUE=1\nM400\nG4 P500\n\
         DUMP_TMC STEPPER=stepper_x REGISTER=GCONF",
    );
    assert!(one.contains("test_mode=1"), "{one}");
    let (all, _) = says("QUERY_ADC");
    assert_eq!(
        all,
        "Available ADC objects: \"adc_button:PA5\", \"extruder\", \"heater_bed\""
    );
    let (one, _) = says("QUERY_ADC NAME=adc_button:PA5 PULLUP=4700");
    assert!(
        one.starts_with("ADC object \"adc_button:PA5\" has value 1.000"),
        "{one}"
    );
    let (one, _) = says("QUERY_ADC NAME=extruder PULLUP=4700");
    let ohms = one.split("resistance ").nth(1).unwrap();
    let ohms: f64 = ohms.split(' ').next().unwrap().parse().unwrap();
    // A 104GT has 100 kilohms at 25 °C.
    assert!((80_000.0..150_000.0).contains(&ohms), "{one}");
    let (one, _) = says("SET_DIGIPOT DIGIPOT=pot WIPER=0.5");
    assert_eq!(one, "New value for DIGIPOT = pot, wiper = 0.50");
    machine.run(500);
    let told = board(&mut machine).told(0);
    let last = told.lines().rfind(|line| line.starts_with("47: "));
    assert_eq!(last, Some("47: 32"), "{told}");
}

/// Several things feel filament, and one measures how thick it is.
#[test]
fn boards_feel_filament_in_many_places() {
    let more = "[filament_switch_sensor spool]\nswitch_pin: ^PE4\n\
        [filament_switch_sensor low]\nswitch_pin: !PE5\npause_on_runout: no\n\
        [hall_filament_width_sensor]\nadc1: PA5\nadc2: PA6\nenable: True\n\
        default_nominal_filament_diameter: 1.75\nmeasurement_delay: 70\n\
        [heater_bed]";
    let text = all_on_boards(WAYS[0].0);
    let mut parts = text.split("[filament_");
    let before = parts.next().unwrap().to_string();
    let after = parts.next().and_then(|rest| rest.split_once("\n["));
    let text = before + &after.map_or(String::new(), |(_, rest)| format!("[{rest}"));
    let text = text.replace("[heater_bed]", more);
    let Some(mut machine) = with_boards(&text) else {
        return;
    };
    assert!(machine.until(20, is_ready), "{:?}", status(&machine));
    machine.thick = [0.49, 0.5];
    machine.run(10_000);
    let status = |machine: &Machine| machine.controller.status();
    let thick = status(&machine).thick;
    assert!(
        thick.raw[0].abs_diff(4900) < 5 && thick.raw[1].abs_diff(5000) < 5,
        "{thick:?}"
    );
    assert!((thick.is - 1.7).abs() < 0.006, "{thick:?}");
    assert_eq!(status(&machine).feels, 0b111);
    machine.no_filament = true;
    machine.run(1000);
    assert_eq!(status(&machine).feels, 0b110);
    machine.feels[0] = false;
    machine.thick = [0.2, 0.2];
    machine.run(20_000);
    assert_eq!(status(&machine).feels, 0);
}

/// As on Duet's boards: the bed's sensor has a supply of its own, and two pins read what that is.
#[test]
fn sensors_are_measured_by_their_own_supply() {
    if built().is_none() {
        return;
    }
    let text = all_on_boards(WAYS[0].0);
    let own = "[adc_scaled own]\nvref_pin: PC1\nvssa_pin: PC2\nsmooth_time: 1\n[heater_bed]";
    let text = text.replace("[heater_bed]", own);
    let text = text.replace("sensor_pin: PC5", "sensor_pin: own:PC5");
    let Some(mut machine) = with_boards(&text) else {
        return;
    };
    assert!(machine.until(20, is_ready), "{:?}", status(&machine));
    machine.controller.command(Command::Heat(1, 60.0)).unwrap();
    assert!(machine.until(600, |m| status(m).heat[1] > 59.0));
    let (is, reads) = (machine.blocks[1].now, status(&machine).heat[1]);
    assert!((is - reads).abs() < 0.6, "{is} {reads}");
    let clash = text.replace("vssa_pin: PC2", "vssa_pin: IR3:PC2");
    assert!(Wiring::read(&clash, &mut None).is_err());
}

/// As on a Duet 3 Mini: two drivers with one address on one wire, which a pin connects to either.
#[test]
fn drivers_take_turns_on_a_wire() {
    if built().is_none() {
        return;
    }
    let text = all_on_boards(WAYS[0].0);
    let text = text.replace("uart_pin: PC11\n", "uart_pin: PC11\nselect_pins: PD5\n");
    let text = text.replace("uart_pin: PA10\n", "uart_pin: PC11\nselect_pins: !PD5\n");
    let (_, wiring) = read(&text);
    assert_eq!(wiring.boards[0].motors.len(), 3);
    let Some(mut machine) = with_boards(&text) else {
        return;
    };
    assert!(machine.until(20, is_ready), "{:?}", status(&machine));
    machine.blocks[0].set(200.0);
    machine.run(400);
    let less = "SET_TMC_CURRENT STEPPER=stepper_y CURRENT=0.5\nG28\nG90\nG1 X20 F6000\nM400\n\
                G4 P9000\n";
    machine.start(less);
    assert!(machine.until(60, |m| (status(m).position[0] - 20.0).abs() < 0.01));
    machine.run(1000);
    let [x, y, ..] = board(&mut machine).gives(0);
    assert_eq!([x, y], [31, 15]);
    assert!(machine.finish(60), "{:?}", status(&machine));
    // Two pins that are not the same are none.
    let other = text.replace("select_pins: !PD5", "select_pins: IR3:PB7");
    assert!(Wiring::read(&other, &mut None).is_err());
}

/// Z's switch closes a little earlier or later each time, and its motor knows better: `[endstop_phase]`.
#[test]
fn a_motor_says_where_it_is_when_its_switch_closes() {
    let (before, rest) = {
        let text = all_on_boards(WAYS[0].0);
        let (before, rest) = text.split_once("[probe]").unwrap();
        let (_, rest) = rest.split_once("[extruder]").unwrap();
        (before.to_string(), format!("[extruder]{rest}"))
    };
    let own = "endstop_pin: ^PC0\nposition_endstop: 0.51\n";
    let before = before.replace("endstop_pin: probe:z_virtual_endstop\n", own);
    let text = |more: &str| {
        format!("{before}[endstop_phase stepper_z]\nendstop_accuracy: 0.05\n{more}\n{rest}")
    };
    let home = |machine: &mut Machine, end: f64| {
        machine.ends[2] = end;
        machine.start("G28\nG90\nG1 X20 Y20 Z5 F1200\n");
        machine.finish(90)
    };
    // By how much the head is off.
    let off = |machine: &Machine| {
        machine.position()[2] - f64::from(machine.controller.status().position[2])
    };
    let short = "[tmc2660 stepper_z]\nsense_resistor: 0.051\ncs_pin: PB12\nspi_software";
    let long = "[tmc2240 stepper_z]\ncs_pin: PB12\nspi_software";
    for (kind, is_there) in [(long, true), (short, true), ("", false)] {
        let text = text("").replace(long, if is_there { kind } else { long });
        let made = match is_there {
            true => with_boards(&text),
            // Nothing says where in a round it is. That counts from the beginning.
            false => {
                let text: String = text
                    .split("\n[")
                    .filter(|section| !section.starts_with("tmc"))
                    .map(|section| format!("[{}\n", section.trim_start_matches('[')))
                    .collect();
                Some(wired(&text))
            }
        };
        let Some(mut machine) = made else { continue };
        let all = text.clone();
        machine.set_macros(&all).unwrap();
        if is_there {
            assert!(machine.until(20, is_ready), "{:?}", status(&machine));
        }
        let first = {
            assert!(home(&mut machine, 0.51), "{:?}", status(&machine));
            off(&machine)
        };
        for by in [0.012, -0.018, 0.0, 0.009, -0.004] {
            assert!(home(&mut machine, 0.51 + by), "{:?}", status(&machine));
            let off = off(&machine);
            assert!((off - first).abs() < 0.003, "{off} and {first} with {by}");
        }
        machine.start("ENDSTOP_PHASE_CALIBRATE STEPPER=stepper_z\n");
        assert!(machine.finish(20));
        let said = &machine.macros.says().lines;
        let mut said = said.iter().filter(|line| line.contains("trigger_phase"));
        assert!(said.next().is_some_and(|said| said.contains("stepper_z")));
        // As far off as this it is not where it belongs.
        assert!(!home(&mut machine, 0.58));
        assert_eq!(status(&machine).state, State::Stopped(Fault::Phase(2)));
    }
    // Zero is where the motor stands at a whole step.
    let aligned = text("trigger_phase: 7/64\nendstop_align_zero: True");
    let aligned = aligned.replace("endstop_accuracy: 0.05\n", "");
    let Some(mut machine) = with_boards(&aligned) else {
        return;
    };
    assert!(machine.until(20, is_ready), "{:?}", status(&machine));
    for by in [0.0, 0.01] {
        assert!(home(&mut machine, 0.51 + by), "{:?}", status(&machine));
        machine.run(300);
        let round = board(&mut machine).rounds(0)[2];
        // Within one of its steps.
        assert!([0, 16, 240].contains(&(round % 256)), "{round}");
    }
}

/// `ANGLE_MEASURE` records how far the motor turns while the head goes.
#[test]
fn how_a_motor_turns_is_recorded() {
    for kind in hs_cnc::ANGLES {
        let more = format!(
            "[angle one]\nsensor_type: {kind}\ncs_pin: PB12\nspi_bus: spi2\nstepper: stepper_x\nsample_period: 0.001\n[force_move]\nenable_force_move: True\n[heater_bed]"
        );
        let text = all_on_boards(WAYS[0].0).replace("[heater_bed]", &more);
        let Some(mut machine) = with_boards(&text) else {
            return;
        };
        machine.set_macros(&text).unwrap();
        assert!(machine.until(20, is_ready), "{:?}", status(&machine));
        machine.run(1000);
        let job = "FORCE_MOVE STEPPER=stepper_x DISTANCE=1 VELOCITY=20\nANGLE_MEASURE CHIP=one\nG4 P100\n\
            FORCE_MOVE STEPPER=stepper_x DISTANCE=100 VELOCITY=50 ACCEL=1000\nG4 P100\nANGLE_MEASURE CHIP=one NAME=x\n";
        machine.start(job);
        assert!(machine.finish(60));
        machine.run(500);
        assert_eq!(
            machine.controller.status().ended,
            Some(Ended::Done),
            "{:?}",
            machine.macros.says().lines
        );
        assert_eq!(machine.macros.taped(8).as_deref(), Some("angle-one-x"));
        let (mut turned, mut last, mut count, mut begun) = (0i64, None, 0, 0);
        for (which, taped) in machine.taped.drain(..) {
            assert_eq!(which, hs_cnc::ANGLE_TAPE);
            match taped {
                Taped::Sample([is, ..]) => {
                    turned += last.map_or(0, |last| i64::from(is.wrapping_sub(last)));
                    (last, count) = (Some(is), count + 1);
                }
                Taped::Skips(lost) => count += u32::from(lost),
                // A Klipper of 2023 does not know the last two, and says so with nothing at all.
                Taped::Ends(1.0, _) => assert!(kind.starts_with("mt68") && count == 0),
                Taped::Ends(hertz, _) => assert!((hertz - 1000.0).abs() < 10.0, "{hertz}"),
                Taped::Begins => begun += 1,
            }
        }
        assert_eq!(begun, 1);
        if count == 0 && std::env::var("OWN_BOARD").is_ok_and(|at| at.contains("v0.12")) {
            continue;
        }
        // 2.05 s for the way, and a little before and after it.
        assert!((2100..3000).contains(&count), "{kind}: {count}");
        // 100 mm are two turns and a half, but for how the magnet sits.
        let turns = turned as f64 / 65536.0;
        assert!((turns.abs() - 2.5).abs() < 0.05, "{kind}: {turns}");
    }
}
