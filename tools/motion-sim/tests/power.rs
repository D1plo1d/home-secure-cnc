// SPDX-License-Identifier: AGPL-3.0-or-later

//! The power goes in the middle of a print, and it goes on from there: on simulated motors,
//! which know no more than real ones where the head was left. What is on the bed in the end
//! has to be what would have been without that.

use std::collections::HashMap;
use std::fmt::Write;

use hs_cnc::{BED, Command, Ended, NOZZLE, Place, Reason, Refusal, Settings, State, Trouble};
use motion_sim::machine::Machine;

const HOT: &str = "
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
[heater_bed]
sensor_type: EPCOS 100K B57560G104F
control: pid
pid_kp: 54
pid_ki: 0.77
pid_kd: 948
max_temp: 110
[home_secure]
filament_path: 100
";

fn slinger(z: &str) -> String {
    format!(
        "
[printer]
kinematics: cartesian
max_velocity: 300
max_accel: 3000
max_z_velocity: 10
max_z_accel: 200
[stepper_x]
rotation_distance: 40
microsteps: 16
position_endstop: 0
position_max: 235
homing_speed: 50
[stepper_y]
rotation_distance: 40
microsteps: 16
position_endstop: 0
position_max: 235
homing_speed: 50
[stepper_z]
rotation_distance: 8
microsteps: 16
position_max: 250
position_min: -3
homing_speed: 8
{z}
{HOT}"
    )
}

const DELTA: &str = "
[printer]
kinematics: delta
max_velocity: 300
max_accel: 3000
max_z_velocity: 200
delta_radius: 130
print_radius: 115
[stepper_a]
rotation_distance: 32
microsteps: 16
endstop_pin: ^PA15
homing_speed: 60
position_endstop: 370
arm_length: 280.0
[stepper_b]
rotation_distance: 32
microsteps: 16
position_endstop: 370.8
[stepper_c]
rotation_distance: 32
microsteps: 16
position_endstop: 369.5
arm_length: 280.4
";

/// How high a bed is at a place.
type Bed = fn(f64, f64) -> f64;

/// Its Z finds itself at the bed, at the top, or with a probe on a bed that is not flat; and
/// a delta.
fn kinds() -> [(&'static str, String, [f64; 2], Bed); 4] {
    let flat = |_: f64, _: f64| 0.0;
    let warped = |x: f64, y: f64| 0.3 * x / 235.0 - 0.15 * y / 235.0 + 0.05;
    [
        ("down", slinger("position_endstop: 0"), [110.0; 2], flat),
        (
            "up",
            slinger("position_endstop: 250\nhoming_positive_dir: true"),
            [110.0; 2],
            flat,
        ),
        (
            "probe",
            slinger(
                "endstop_pin: probe:z_virtual_endstop\n[bltouch]\nx_offset: -30\ny_offset: 5\n\
                 z_offset: 0.8\n[bed_mesh]\nmesh_min: 10, 10\nmesh_max: 200, 225\n\
                 probe_count: 4,4\nfade_end: 10",
            ),
            [110.0; 2],
            warped,
        ),
        ("delta", format!("{DELTA}{HOT}"), [0.0; 2], flat),
    ]
}

/// What it starts with, and says of each layer.
const MACROS: &str = "
[gcode_macro START]
gcode:
    M140 S{params.BED}
    M104 S205
    G28
    G90
    M82
    M190 S{params.BED}
    M109 S205
    _READY
[gcode_macro _READY]
gcode:
    G92 E0
    G1 Z0.2 F1200
    M220 S90
[gcode_macro LAYER]
variable_seen: 0
gcode:
    SET_GCODE_VARIABLE MACRO=LAYER VARIABLE=seen VALUE={seen + 1}
    {% if params.N|int == seen + 1 %}
        ; as many as there were
        SAVE_GCODE_STATE NAME=layer
        G91
        G92 X0
        RESTORE_GCODE_STATE NAME=layer
    {% else %}
        { action_raise_error('it has lost count') }
    {% endif %}
";

/// Something with walls, arcs, infill, retractions and hops, in all the ways to say it.
fn job([x0, y0]: [f64; 2], layers: usize) -> String {
    let mut job = String::from("START BED=60\n");
    let mut e = 0.0;
    for layer in 1..=layers {
        let z = 0.2 * layer as f64;
        let (l, h) = (-20.0, 20.0);
        writeln!(
            job,
            ";LAYER_CHANGE\nG1 Z{:.2} F1200\nLAYER N={layer}",
            z + 0.6
        )
        .unwrap();
        writeln!(job, "G0 X{} Y{} F9000\nG1 Z{z:.2} F1200", x0 + l, y0 + l).unwrap();
        if layer > 1 {
            // Undoes the retraction.
            writeln!(job, "G1 E{e:.4} F2400").unwrap();
        }
        if layer == 2 {
            writeln!(job, "M106 S200\nM104 S210").unwrap();
        }
        for (x, y) in [(h, l), (h, h), (l, h), (l, l)] {
            e += 1.33;
            writeln!(job, "G1 X{} Y{} E{e:.4} F2400", x0 + x, y0 + y).unwrap();
        }
        // A ring, in two halves, and then a whole one.
        writeln!(job, "G0 X{} Y{y0} F9000", x0 + 10.0).unwrap();
        for to in [x0 - 10.0, x0 + 10.0] {
            e += 1.0;
            writeln!(
                job,
                "G3 X{to} Y{y0} I{} J0 E{e:.4} F2400",
                x0 - (2.0 * x0 - to)
            )
            .unwrap();
        }
        e += 1.6;
        writeln!(job, "G2 I-8 J0 E{e:.4}").unwrap();
        // Infill, relative.
        writeln!(job, "G0 X{} Y{} F9000\nG91\nM83", x0 - 18.0, y0 - 18.0).unwrap();
        for k in 0..12 {
            let along = if k % 2 == 0 { 36.0 } else { -36.0 };
            writeln!(job, "G1 X{along} E1.2 F4800\nG1 Y3 E0.1").unwrap();
        }
        writeln!(job, "G90\nM82\nG92 E{e:.4}\nG1 E{:.4} F2400", e - 1.5).unwrap();
        // What Klipper's own commands say has to be known again, too.
        match layer {
            1 => job += "SET_GCODE_OFFSET Z=-0.1\nG92 Z0.2\nSAVE_GCODE_STATE NAME=a\n",
            2 => {
                job += "G91\nM221 S70\nG92 X0 Y0 E3\nRESTORE_GCODE_STATE NAME=a\n";
                writeln!(job, "G92 E{:.4}", e - 1.5).unwrap();
            }
            _ => {}
        }
    }
    writeln!(
        job,
        "G1 Z{:.2} F1200\nM107\nM104 S0\nM140 S0",
        0.2 * layers as f64 + 5.0
    )
    .unwrap();
    job
}

fn machine(text: &str, bed: Bed, start: [f64; 3]) -> Machine {
    let settings = Settings::read(text).unwrap_or_else(|why| panic!("{why:?}"));
    let mut machine = Machine::new(settings.profile, start);
    machine.set_macros(MACROS).unwrap();
    machine.bed = bed;
    machine.watch();
    machine.heights = HEIGHTS.take();
    HEIGHTS.set(machine.heights.clone());
    machine
}

/// Where the head laid something down on its way: X, Y, Z above the bed, and how much.
fn laid(path: &[[f64; 4]], bed: Bed) -> Vec<[f64; 4]> {
    // Over five milliseconds: a delta's head trembles by a step while filament that was
    // pulled back comes again.
    path.windows(6)
        .filter(|w| w[5][3] > w[4][3] && (w[5][0] - w[0][0]).hypot(w[5][1] - w[0][1]) > 0.08)
        .map(|w| {
            let [x, y, z, e] = w[5];
            [x, y, z - bed(x, y), e - w[4][3]]
        })
        .collect()
}

struct Print {
    path: Vec<[f64; 4]>,
    /// What was known of it in each tenth of a second.
    places: Vec<Option<Place>>,
    states: Vec<State>,
}

fn print(text: &str, bed: Bed, job: &str) -> Print {
    let mut m = machine(text, bed, [40.0, 30.0, 12.0]);
    m.start(job);
    let (mut places, mut states) = (Vec::new(), Vec::new());
    while m.controller.status().job || m.ms == 0 {
        if m.ms.is_multiple_of(100) {
            places.push(m.controller.place());
        }
        states.push(m.controller.status().state);
        m.step();
        assert!(m.ms < 2_000_000);
    }
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    let path = m.path.take().unwrap();
    HEIGHTS.set(m.measured());
    Print {
        path,
        places,
        states,
    }
}

/// What the person sees who takes the nozzle down to a sheet on the print: how high what is
/// under it is.
fn under(there: &[[f64; 4]], at: [f64; 4], bed: Bed) -> f64 {
    let near = there
        .iter()
        .filter(|p| (p[0] - at[0]).hypot(p[1] - at[1]) < 0.25);
    bed(at[0], at[1]) + near.map(|p| p[2]).fold(0.0, f64::max)
}

const SHEET: f64 = 0.1;

std::thread_local! {
    /// How far back the filament has been at most over a print, in any that came back here.
    static BACKS: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    /// How uneven the last print found its bed: whoever keeps the place keeps that, too.
    static HEIGHTS: std::cell::Cell<Vec<f32>> = const { std::cell::Cell::new(Vec::new()) };
}

/// Switches it on again while the nozzle is still hot, and has it take that off the print.
fn put_aside(text: &str, bed: Bed, place: &Place, left: [f64; 4], there: &[[f64; 4]]) -> Machine {
    let mut m = machine(text, bed, [left[0], left[1], left[2]]);
    m.blocks[0].set(200.0);
    m.blocks[1].set(58.0);
    m.run(300);
    m.put_aside(place, place.heat[NOZZLE] - 30.0).unwrap();
    let top = there.iter().map(|p| p[2]).fold(0.0, f64::max);
    let (start, mut before, mut lifted) = (m.position(), m.position(), None);
    while m.controller.status().state != State::Idle {
        m.step();
        let (at, status) = (m.position(), m.controller.status());
        assert_eq!(m.outputs.heat, [0.0; 2]);
        if (0..3).any(|i| (at[i] - before[i]).abs() > 1e-9) && lifted.is_none() {
            assert!(start[3] - at[3] > 0.5, "the filament is back first: {at:?}");
            assert!(status.heat[NOZZLE] > 175.0);
            lifted = Some(m.ms);
        }
        if (at[0] - before[0]).hypot(at[1] - before[1]) > 1e-4 {
            assert!(at[2] > top + 0.5, "{at:?} {top}");
        }
        before = at;
        assert!(m.ms < 60_000, "{status:?}");
    }
    // Before it can stick.
    assert!(lifted.unwrap() < 1500, "{lifted:?}");
    let at = m.position();
    let near = |p: &[f64; 4]| (p[0] - at[0]).hypot(p[1] - at[1]) < 20.0;
    assert!(!there.iter().any(near), "it is beside the print: {at:?}");
    assert!(m.controller.place().unwrap().raised > 0.0);
    // It stays there, for however long, and has the motors hold it.
    m.run(5 * 60_000);
    assert_eq!(m.position(), at);
    assert!(m.controller.status().holds);
    assert!(m.controller.status().heat[NOZZLE] < 40.0);
    m
}

/// Switches it on again and goes on from `place`. Returns it once it can go on.
fn back(
    text: &str,
    bed: Bed,
    job: &str,
    place: &Place,
    left: [f64; 4],
    there: &[[f64; 4]],
) -> Machine {
    let mut m = machine(text, bed, [left[0], left[1], left[2]]);
    // Nothing gets warm or moves by itself.
    m.run(2000);
    assert_eq!(m.outputs.heat, [0.0; 2]);
    assert!(m.path.as_ref().unwrap().iter().all(|p| *p == m.position()));
    go_on(m, text, bed, job, place, there)
}

/// Has it go on from `place`. Returns it once it can.
fn go_on(
    mut m: Machine,
    text: &str,
    bed: Bed,
    job: &str,
    place: &Place,
    there: &[[f64; 4]],
) -> Machine {
    let is_aside = m.controller.place().is_some();
    m.return_to(job, place);
    let top = there.iter().map(|p| p[2]).fold(0.0, f64::max);
    let (mut before, mut asked, mut holds) = (m.position(), false, 0);
    let mut lifted = is_aside;
    for _ in 0..900_000 {
        let status = m.controller.status();
        let at = m.position();
        // Switched on, the motors jump by a step or two, so not while it sticks.
        assert!(
            is_aside || !status.holds || status.heat[NOZZLE] > 164.0,
            "{status:?}"
        );
        let moved = (0..3).any(|i| (at[i] - before[i]).abs() > 1e-9);
        assert!(!moved || holds > 400, "{holds}");
        holds = if status.holds { holds + 1 } else { 0 };
        // The filament goes back before the head goes anywhere.
        lifted |= moved;
        assert!(lifted || at[3] <= before[3], "{at:?}");
        if moved {
            // By then the bed holds the print again, and the nozzle has let go of it.
            assert!(status.heat[BED] > 55.0, "{:?}", status.heat);
            assert!(status.heat[NOZZLE] > 164.0, "{:?}", status.heat);
        }
        if (at[0] - before[0]).hypot(at[1] - before[1]) > 1e-4 {
            // Over what is there, whatever is unknown.
            assert!(at[2] > top + 0.5, "{at:?} {top}");
        }
        before = at;
        match status.state {
            State::Returning | State::Homing | State::Pausing => {}
            State::Waiting(Reason::Height) if status.moving => {}
            State::Waiting(Reason::Height) => {
                asked = true;
                // Nothing drips on the print meanwhile: the job pulls back by 1.5 mm, but for
                // what it had pulled back already.
                assert!(at[3] < 0.01 && at[3] > -2.6, "{at:?}");
                BACKS.with(|backs| backs.set(backs.get().min(at[3])));
                let gap = at[2] - under(there, at, bed) - SHEET;
                // It is taken down by 0.05 at a time, for as long as there is more than 0.026.
                assert!(gap > -0.025, "{gap}");
                if gap > 0.026 {
                    m.controller.command(Command::Trim(-0.05)).unwrap();
                } else {
                    let resume = m.controller.command(Command::Resume);
                    assert_eq!(resume, Err(Refusal::Nothing));
                    let sheet = Command::Touches(SHEET as f32);
                    m.controller.command(sheet).unwrap();
                }
            }
            State::Waiting(Reason::Returned) => {
                let home = Settings::read(text).unwrap().profile.home[2];
                assert_eq!(asked, !home.at_max);
                assert!((status.heat[NOZZLE] - place.heat[NOZZLE]).abs() < 4.0);
                // It was full, and is back as far as the job does it, or as printers do.
                assert!((12.9..15.1).contains(&at[3]), "{at:?}");
                return m;
            }
            other => panic!("{other:?} {:?}", status.ended),
        }
        m.step();
    }
    panic!("it does not find back: {:?}", m.controller.status());
}

/// Whether everything that is in `wanted` is in `there`, and nothing that is not.
fn same(wanted: &[[f64; 4]], there: &[[f64; 4]], what: &str) {
    // It does not go round the first corner as it would on its way, so there is some room.
    let cell = |p: &[f64; 4]| [p[0], p[1], p[2] * 2.0].map(|v| (v / 0.35).floor() as i32);
    let map = |of: &[[f64; 4]]| {
        let mut map: HashMap<[i32; 3], Vec<[f64; 4]>> = HashMap::new();
        of.iter()
            .for_each(|p| map.entry(cell(p)).or_default().push(*p));
        map
    };
    let check = |a: &[[f64; 4]], b: &[[f64; 4]], how: &str| {
        let map = map(b);
        for p in a {
            let [i, j, k] = cell(p);
            let near = (-1..2)
                .flat_map(|a| (-1..2).flat_map(move |b| (-1..2).map(move |c| [a, b, c])))
                .filter_map(|[a, b, c]| map.get(&[i + a, j + b, k + c]))
                .flatten()
                .any(|q| (p[0] - q[0]).hypot(p[1] - q[1]) < 0.35 && (p[2] - q[2]).abs() < 0.06);
            assert!(near, "{what}: {how} at {p:?}");
        }
    };
    check(wanted, there, "nothing is laid down");
    check(there, wanted, "something is laid down");
}

#[test]
fn a_print_goes_on_from_where_the_power_went() {
    for (kind, text, middle, bed) in kinds() {
        let job = job(middle, 4);
        let whole = print(&text, bed, &job);
        let wanted = laid(&whole.path, bed);
        let amount: f64 = wanted.iter().map(|p| p[3]).sum();
        let running: Vec<usize> = (0..whole.places.len())
            .filter(|i| whole.places[*i].is_some())
            .collect();
        assert!(running.len() > 200, "{kind}: {}", running.len());
        let mut random = 12345u32;
        for n in 0..6 {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
            // What was written down last is up to a second old.
            let known = running[(random >> 8) as usize % (running.len() - 11)];
            let ms = known * 100 + (random >> 4) as usize % 1000;
            let place = whole.places[known].unwrap();
            let left = whole.path[ms];
            let what = format!("{kind} {n} at {ms} ms, {left:?}");
            let mut there = laid(&whole.path[..ms], bed);
            // Every other time it is back soon enough for the nozzle not to stick.
            let mut m = if n % 2 == 0 {
                back(&text, bed, &job, &place, left, &there)
            } else {
                let m = put_aside(&text, bed, &place, left, &there);
                go_on(m, &text, bed, &job, &place, &there)
            };
            let known = m.controller.place().unwrap();
            assert_eq!((known.at, known.heat), (place.at, place.heat), "{what}");

            m.watch();
            m.controller.command(Command::Resume).unwrap();
            assert!(m.finish(900), "{what}: {:?}", m.controller.status());
            let status = m.controller.status();
            assert_eq!(status.ended, Some(Ended::Done), "{what}");
            assert_eq!(m.motors.bad_pulses, 0);
            assert_eq!(m.controller.steps(), m.motors.steps());
            assert_eq!(m.dragged, 0);
            // What the nozzle was filled with again does not count.
            there.extend(laid(m.path.as_ref().unwrap(), bed));
            same(&wanted, &there, &what);
            let twice = there.iter().map(|p| p[3]).sum::<f64>() - amount;
            // A line, and what there is of others in a second.
            assert!((-0.5..6.0).contains(&twice), "{what}: {twice}");
        }
    }
    assert!(BACKS.get() < -1.4, "it drips on the print");
}

#[test]
fn it_may_go_in_a_pause_and_again_on_the_way_back() {
    let [(_, text, middle, bed), ..] = kinds();
    let job = job(middle, 4);
    let whole = print(&text, bed, &job);
    let wanted = laid(&whole.path, bed);
    let mut m = machine(&text, bed, [40.0, 30.0, 12.0]);
    m.start(&job);
    assert!(m.until(600, |m| m.controller.status().laying == 3));
    m.run(3000);
    m.controller.command(Command::Speed(0.7)).unwrap();
    m.controller.command(Command::Heat(NOZZLE, 215.0)).unwrap();
    m.controller.command(Command::Pause).unwrap();
    assert!(m.until(60, |m| m.controller.status().state
        == State::Waiting(Reason::Asked)));
    // The heaters go off, and still it is known what they were.
    m.run(11 * 60_000);
    assert_eq!(m.controller.status().heat_target, [0.0; 2]);
    let place = m.controller.place().unwrap();
    assert_eq!((place.heat, place.speed), ([215.0, 60.0], 0.7));
    let mut there = laid(m.path.as_ref().unwrap(), bed);
    let left = m.position();

    // The way back is cut short after a while, wherever that is.
    let mut left_at = left;
    for ms in [40_000, 200_000] {
        let mut m = machine(&text, bed, [left_at[0], left_at[1], left_at[2]]);
        m.return_to(&job, &place);
        for _ in 0..ms {
            // Nothing newer to write down.
            assert_eq!(m.controller.place(), None);
            m.step();
        }
        left_at = m.position();
    }
    let mut m = back(&text, bed, &job, &place, left_at, &there);
    // Somebody takes their time, and then changes the filament.
    m.run(11 * 60_000);
    assert_eq!(m.controller.status().heat_target, [0.0; 2]);
    m.controller.command(Command::Heat(NOZZLE, 215.0)).unwrap();
    assert!(m.until(300, |m| m.controller.status().heat[NOZZLE] > 212.0));
    m.controller.command(Command::Extrude(-30.0, 20.0)).unwrap();
    m.controller.command(Command::Extrude(60.0, 5.0)).unwrap();
    assert!(m.until(60, |m| !m.controller.status().moving));
    m.controller.command(Command::PullBack).unwrap();
    m.watch();
    m.controller.command(Command::Resume).unwrap();
    assert!(m.finish(900), "{:?}", m.controller.status());
    assert_eq!(m.controller.status().ended, Some(Ended::Done));
    there.extend(laid(m.path.as_ref().unwrap(), bed));
    same(&wanted, &there, "after a pause");
}

#[test]
fn a_person_can_take_their_time_or_give_up() {
    let [(_, text, middle, bed), ..] = kinds();
    let job = job(middle, 3);
    let whole = print(&text, bed, &job);
    let known = whole.places.iter().rposition(Option::is_some).unwrap() - 100;
    let place = whole.places[known].unwrap();
    let left = whole.path[known * 100];
    let start = [left[0], left[1], left[2]];

    let mut m = machine(&text, bed, start);
    m.return_to(&job, &place);
    let height = |m: &Machine| m.controller.status().state == State::Waiting(Reason::Height);
    assert!(m.until(600, |m| height(m) && !m.controller.status().moving));
    // Nothing that would run into the print.
    for command in [
        Command::Home([true; 3]),
        Command::Jog([0.0, 0.0, -1.0], 5.0),
        Command::Nudge(2, -1.0),
        Command::Resume,
        Command::PullBack,
    ] {
        assert!(m.controller.command(command).is_err(), "{command:?}");
    }
    let refused = m.controller.command(Command::Trim(-1.5));
    assert_eq!(refused, Err(Refusal::CannotDo));
    // It cools down after a while, and has to be warm again before it moves.
    m.run(12 * 60_000);
    assert_eq!(m.controller.status().heat_target, [0.0; 2]);
    let refused = m.controller.command(Command::Trim(-0.1));
    assert_eq!(refused, Err(Refusal::Cold));
    assert!(m.controller.status().heat_target[NOZZLE] >= 170.0);
    assert!(m.until(300, |m| m.controller.status().heat[NOZZLE] > 172.0));
    m.controller.command(Command::Trim(-0.1)).unwrap();
    // It does not go down for ever.
    let mut last = Ok(());
    for _ in 0..30 {
        assert!(m.until(5, |m| !m.controller.status().moving));
        last = m.controller.command(Command::Trim(-1.0));
    }
    assert_eq!(last, Err(Refusal::OutOfBounds));
    // Giving up takes it away from the print, and no further than is sure.
    let before = m.position();
    m.controller.command(Command::Cancel).unwrap();
    assert!(m.finish(60));
    let status = m.controller.status();
    assert_eq!(
        (status.ended, status.heat_target),
        (Some(Ended::Cancelled), [0.0; 2])
    );
    let at = m.position();
    assert!(at[2] > before[2] + 2.0 && (at[0], at[1]) == (before[0], before[1]));

    // While it still sticks to the print, it stays.
    let mut m = machine(&text, bed, start);
    m.return_to(&job, &place);
    m.run(20_000);
    assert_eq!(m.controller.status().state, State::Returning);
    m.controller.command(Command::Cancel).unwrap();
    assert!(m.finish(60));
    assert_eq!(m.position()[..3], start);

    // A switch that does not work stops it.
    let mut m = machine(&text, bed, start);
    m.switches = false;
    m.return_to(&job, &place);
    let stopped = |m: &Machine| matches!(m.controller.status().state, State::Stopped(_));
    assert!(m.until(600, stopped));
    m.run(100);
    assert_eq!(m.outputs.heat, [0.0; 2]);
}

#[test]
fn it_is_only_put_aside_when_that_is_safe() {
    let [(_, text, middle, bed), ..] = kinds();
    let job = job(middle, 3);
    let whole = print(&text, bed, &job);
    let known = whole.places.iter().rposition(Option::is_some).unwrap() - 100;
    let place = whole.places[known].unwrap();
    let left = whole.path[known * 100];
    let start = [left[0], left[1], left[2]];
    let try_it = |hot: f32, warm: f32, place: &Place| {
        let mut m = machine(&text, bed, start);
        m.blocks[0].set(hot);
        m.run(300);
        let answer = m.put_aside(place, warm);
        m.run(3000);
        assert_eq!(answer.is_ok(), m.position()[..3] != start);
        assert_eq!(answer.is_ok(), m.controller.status().holds);
        answer
    };
    assert_eq!(try_it(200.0, 180.0, &place), Ok(()));
    assert_eq!(try_it(175.0, 180.0, &place), Err(Refusal::Cold));
    // Whatever somebody has set, not once it is too cold to push filament.
    assert_eq!(try_it(165.0, 100.0, &place), Err(Refusal::Cold));
    // There is no room above it.
    let mut high = place;
    (high.z, high.made[1][2]) = (249.8, 249.8);
    assert_eq!(try_it(200.0, 180.0, &high), Err(Refusal::OutOfBounds));
    // In a pause it is beside the print already.
    let mut m = machine(&text, bed, [40.0, 30.0, 12.0]);
    m.start(&job);
    assert!(m.until(600, |m| m.controller.status().laying == 2));
    m.run(3000);
    m.controller.command(Command::Pause).unwrap();
    let paused = |m: &Machine| m.controller.status().state == State::Waiting(Reason::Asked);
    assert!(m.until(60, paused));
    let place = m.controller.place().unwrap();
    assert!(place.raised > 5.0, "{}", place.raised);
    assert_eq!(try_it(200.0, 180.0, &place), Err(Refusal::CannotDo));
}

#[test]
fn what_cannot_go_on_does_not() {
    let [(_, text, middle, bed), ..] = kinds();
    let job = job(middle, 3);
    let whole = print(&text, bed, &job);
    // There is nothing to go on with before the first line is laid down.
    let first = whole.places.iter().position(Option::is_some).unwrap();
    let begun = whole
        .path
        .windows(2)
        .position(|w| w[1][3] > w[0][3])
        .unwrap();
    // The motors are up to 20 ms behind the plan, whose place it is.
    assert!(first * 100 + 200 > begun, "{first} {begun}");
    assert_eq!(whole.states[begun], State::Running);
    let place = whole.places[first + 50].unwrap();
    let mut m = machine(&text, bed, [40.0, 30.0, 12.0]);
    let mut try_it = |change: fn(&mut Place)| {
        let mut place = place;
        change(&mut place);
        m.controller.return_to(&place)
    };
    assert_eq!(try_it(|p| p.at = 0), Err(Refusal::CannotDo));
    assert_eq!(try_it(|p| p.at = p.len + 1), Err(Refusal::CannotDo));
    assert_eq!(try_it(|p| p.heat[0] = 100.0), Err(Refusal::CannotDo));
    assert_eq!(try_it(|p| p.heat[0] = 280.0), Err(Refusal::TooHot));
    assert_eq!(try_it(|p| p.speed = f32::NAN), Err(Refusal::CannotDo));
    // A place from another file: nothing was laid down by then.
    let other = format!(";{}\n{job}", " ".repeat(place.len as usize));
    let mut place = place;
    (place.at, place.len) = (100, other.len() as u32);
    let mut m = machine(&text, bed, [40.0, 30.0, 12.0]);
    m.return_to(&other, &place);
    assert!(m.finish(60));
    let ended = m.controller.status().ended;
    assert!(
        matches!(ended, Some(Ended::Failed(Trouble::CannotDo, _))),
        "{ended:?}"
    );
    assert_eq!(m.position()[..3], [40.0, 30.0, 12.0]);
}

#[test]
fn it_goes_over_what_was_made_before() {
    // One thing after another: the first is higher than the second gets by then.
    let [(_, text, _, bed), ..] = kinds();
    let mut tower =
        String::from("M140 S60\nG28\nG90\nM83\nM190 S60\nM109 S205\nG1 X60 Y60 Z0.2 F9000\n");
    for k in 1..=80 {
        writeln!(tower, "G1 Z{:.2} F1200", 0.2 * f64::from(k)).unwrap();
        let x = if k % 2 == 0 { 60 } else { 66 };
        writeln!(tower, "G1 X{x} Y60 E0.3 F2400").unwrap();
    }
    let second = "G1 Z20 F1200\nG1 X150 Y150 F9000\nG1 Z0.2 F1200\nG1 X190 E2 F1200\n\
                  G1 Y190 E2\nG1 X150 E2\nG1 Y150 E2\nM104 S0\nG1 Z20\n";
    let job = format!("{tower}{second}");
    let whole = print(&text, bed, &job);
    let wanted = laid(&whole.path, bed);
    let known = whole.places.iter().rposition(Option::is_some).unwrap() - 30;
    let (place, left) = (whole.places[known].unwrap(), whole.path[known * 100]);
    assert!(left[2] < 0.3 && left[0] > 140.0, "{left:?}");
    let mut there = laid(&whole.path[..known * 100], bed);
    // It checks that nothing goes across lower than the tower.
    let m = put_aside(&text, bed, &place, left, &there);
    let mut m = go_on(m, &text, bed, &job, &place, &there);
    m.watch();
    m.controller.command(Command::Resume).unwrap();
    assert!(m.finish(900));
    there.extend(laid(m.path.as_ref().unwrap(), bed));
    same(&wanted, &there, "beside a tower");
}
