// SPDX-License-Identifier: AGPL-3.0-or-later

//! The power goes in the middle of a print with several filaments: from several print heads, on
//! two carriages, out of a changer, or changed by hand. In the end each of them has to lie where
//! it would have without that.

use std::collections::HashMap;
use std::fmt::Write;

use hs_cnc::{Block, Command, Ended, FEEDS, Feeds, NOZZLE, Place, Reason, Settings, State};
use motion_sim::machine::Machine;

/// `Z`: where its switch is.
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
Z
position_min: -3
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

const SECOND: &str = "
[extruder1]
step_pin: gpio55
dir_pin: !gpio56
rotation_distance: 7.7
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
[gcode_macro T0]
gcode:
    SAVE_GCODE_STATE NAME=ride
    G90
    G1 X335 F9000
    SET_DUAL_CARRIAGE CARRIAGE=0
    RESTORE_GCODE_STATE NAME=ride
    ACTIVATE_EXTRUDER EXTRUDER=extruder
[gcode_macro T1]
gcode:
    SAVE_GCODE_STATE NAME=ride
    G90
    G1 X5 F9000
    SET_DUAL_CARRIAGE CARRIAGE=1
    RESTORE_GCODE_STATE NAME=ride
    ACTIVATE_EXTRUDER EXTRUDER=extruder1
";

/// Of its three places the one is in that the selector is at.
const CHANGER: &str = "
[manual_stepper selector]
step_pin: gpio7
dir_pin: gpio8
rotation_distance: 8
microsteps: 16
velocity: 40
accel: 400
[gcode_macro T0]
gcode:
    CHANGE TO=0
[gcode_macro T1]
gcode:
    CHANGE TO=1
[gcode_macro T2]
gcode:
    CHANGE TO=2
[gcode_macro CHANGE]
variable_is: -1
gcode:
    {% if params.TO|int != is|int %}
        M83
        {% if is|int >= 0 %}
            G1 E-30 F2400
        {% endif %}
        MANUAL_STEPPER STEPPER=selector MOVE={params.TO|int * 10}
        SET_GCODE_VARIABLE MACRO=CHANGE VARIABLE=is VALUE={params.TO}
        G1 E30 F2400
    {% endif %}
";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Heads,
    Carriages,
    Changer,
    ByHand,
}

/// The file has them the other way round than the machine.
fn feeds(kind: Kind) -> Feeds {
    let mut from = [0; FEEDS];
    (from[0], from[1]) = match kind {
        Kind::Heads => (1, 0),
        Kind::Carriages => (0, 1),
        Kind::Changer => (2, 1),
        Kind::ByHand => (0, 1),
    };
    Feeds {
        from,
        first: 0,
        opens: false,
        by_hand: kind == Kind::ByHand,
    }
}

/// A line of each filament in each layer, and nothing in between: no filament goes back, and the
/// head does not go up.
fn bare(layers: usize) -> String {
    let mut job = String::from(
        "M140 S60\nM104 T0 S205\nM104 T1 S225\nG28\nM190 S60\nM109 T0 S205\nM109 T1 S225\nG90\nM83\nT0\n",
    );
    for layer in 1..=layers {
        writeln!(job, ";LAYER_CHANGE\nG1 Z{:.2} F900", 0.2 * layer as f64).unwrap();
        for no in [(layer + 1) % 2, layer % 2] {
            let (hot, y) = ([205, 225][no], 100 + 20 * no);
            writeln!(
                job,
                "T{no}\nG90\nM83\nM104 T{} S180\nM109 T{no} S{hot}",
                1 - no
            )
            .unwrap();
            writeln!(job, "G1 X90 Y{y} F9000\nG1 X150 E2 F2400").unwrap();
        }
    }
    job + "G1 Z20 F900\nM104 T0 S0\nM104 T1 S0\nM140 S0\n"
}

/// Two rings in each layer, one round the other, of a filament each. Every other layer begins
/// with the one that is in.
fn job(layers: usize) -> String {
    let mut job = String::from(
        "M140 S60\nM104 T0 S205\nM104 T1 S225\nG28\nM190 S60\nM109 T0 S205\nM109 T1 S225\nG90\nM83\nT0\nG1 E1.5 F2400\nG1 E-1.5\n",
    );
    for layer in 1..=layers {
        let z = 0.2 * layer as f64;
        writeln!(job, ";LAYER_CHANGE\nG1 Z{z:.2} F900").unwrap();
        for k in 0..2 {
            let no = (layer + k + 1) % 2;
            if k == 1 {
                writeln!(job, "G1 Z{:.2} F900\nT{no}\nG90\nM83", z + 0.6).unwrap();
                writeln!(job, "M104 T{} S180\nM109 T{no} S{}", 1 - no, [205, 225][no]).unwrap();
            }
            let r = [30.0, 22.0][no];
            let (l, h) = (120.0 - r, 120.0 + r);
            writeln!(job, "G0 X{l} Y{l} F9000\nG1 Z{z:.2} F900\nG1 E1.5 F2400").unwrap();
            for (x, y) in [(h, l), (h, h), (l, h), (l, l)] {
                writeln!(job, "G1 X{x} Y{y} E{:.3} F2400", 0.033 * 2.0 * r).unwrap();
            }
            for i in 0..5 {
                let (a, b) = (l + 4.0 * f64::from(i), h - 4.0 * f64::from(i));
                writeln!(
                    job,
                    "G1 X{a} Y{b} E0.1\nG1 X{b} Y{a} E{:.3}",
                    0.033 * (b - a)
                )
                .unwrap();
            }
            writeln!(job, "G1 E-1.5 F2400").unwrap();
        }
    }
    job + "G1 Z20 F900\nM104 T0 S0\nM104 T1 S0\nM140 S0\n"
}

fn settings(kind: Kind, z: &str) -> String {
    let more = match kind {
        Kind::Heads => SECOND.to_string(),
        Kind::Carriages => format!("{SECOND}{CARRIAGE}"),
        Kind::Changer => CHANGER.to_string(),
        Kind::ByHand => String::new(),
    };
    COMMON.replace("Z\nposition_min", &format!("{z}\nposition_min")) + &more
}

/// How everything really is, whatever the machine makes of it.
#[derive(Clone, Copy, Debug)]
struct Now {
    head: [f64; 3],
    /// Where the second carriage is, or the selector.
    other: f64,
    /// How much filament has gone through each nozzle.
    fed: [f64; 2],
    /// Which one is in, if a person changes them.
    held: u8,
}

struct Rig {
    m: Machine,
    kind: Kind,
    from: Now,
}

impl Rig {
    fn new(kind: Kind, z: &str, from: Now) -> Self {
        let text = settings(kind, z);
        let read = Settings::read(&text).unwrap_or_else(|why| panic!("{why:?}"));
        let mut m = Machine::new(read.profile, from.head);
        m.set_macros(&text).unwrap();
        m.others[0] = from.other;
        // The second nozzle is like the first.
        m.blocks[2] = Block::new(5.0, 0.012);
        Self { m, kind, from }
    }

    fn now(&self) -> Now {
        let at = self.m.position();
        let height = |motor| self.m.motors.height(motor);
        Now {
            head: [at[0], at[1], at[2]],
            other: self.from.other
                + match self.kind {
                    Kind::Carriages | Kind::Changer => height(4),
                    _ => 0.0,
                },
            fed: match self.kind {
                Kind::Heads => [height(3), height(4)],
                Kind::Carriages => [height(3), height(5)],
                _ => [height(3), 0.0],
            },
            held: self.from.held,
        }
    }
}

/// Where each filament was laid down, by its number in the file.
type Laid = Vec<(u8, [f64; 3], f64)>;

fn laid(kind: Kind, path: &[Now]) -> Laid {
    let map = feeds(kind).from;
    let mut all = Vec::new();
    for w in path.windows(6) {
        let (now, before) = (w[5], w[4]);
        for nozzle in 0..2 {
            let more = now.fed[nozzle] - before.fed[nozzle];
            let own = |n: &Now| match (kind, nozzle) {
                (Kind::Carriages, 1) => [n.other, n.head[1]],
                _ => [n.head[0], n.head[1]],
            };
            let ([x, y], [a, b]) = (own(&now), own(&w[0]));
            if more <= 0.0 || (x - a).hypot(y - b) < 0.08 {
                continue;
            }
            let place = match kind {
                Kind::Heads | Kind::Carriages => nozzle as u8,
                Kind::Changer => {
                    let at = now.other / 10.0;
                    assert!((at - at.round()).abs() < 0.01, "between two places: {at}");
                    at.round() as u8
                }
                Kind::ByHand => now.held,
            };
            let no = map.iter().position(|at| *at == place);
            let no = no.unwrap_or_else(|| panic!("nobody wants what is in {place}"));
            all.push((no as u8, [x, y, now.head[2]], more));
        }
    }
    all
}

/// Whether everything that is in `wanted` is in `there`, and nothing that is not.
fn same(wanted: &Laid, there: &Laid, what: &str) {
    type Cell = (u8, [i32; 3]);
    let cell = |no: u8, p: &[f64; 3]| -> Cell {
        (
            no,
            [p[0], p[1], 2.0 * p[2]].map(|v| (v / 0.35).floor() as i32),
        )
    };
    let map = |of: &Laid| {
        let mut map: HashMap<Cell, Vec<[f64; 3]>> = HashMap::new();
        for (no, p, _) in of {
            map.entry(cell(*no, p)).or_default().push(*p);
        }
        map
    };
    let check = |a: &Laid, b: &Laid, how: &str| {
        let map = map(b);
        for (no, p, _) in a {
            let (_, [i, j, k]) = cell(*no, p);
            let near = (-1..2)
                .flat_map(|a| (-1..2).flat_map(move |b| (-1..2).map(move |c| [a, b, c])))
                .filter_map(|[a, b, c]| map.get(&(*no, [i + a, j + b, k + c])))
                .flatten()
                .any(|q| (p[0] - q[0]).hypot(p[1] - q[1]) < 0.35 && (p[2] - q[2]).abs() < 0.06);
            assert!(near, "{what}: {how} of {no} at {p:?}");
        }
    };
    check(wanted, there, "nothing is laid down");
    check(there, wanted, "something is laid down");
}

struct Print {
    path: Vec<Now>,
    places: Vec<Option<Place>>,
}

/// Makes it to the end, with somebody there who puts in what it asks for.
fn finish(rig: &mut Rig, places: &mut Vec<Option<Place>>) -> Vec<Now> {
    let mut path = Vec::new();
    while rig.m.controller.status().job || rig.m.ms == 0 {
        if rig.m.ms.is_multiple_of(100) {
            places.push(rig.m.controller.place());
        }
        let status = rig.m.controller.status();
        if let State::Waiting(Reason::Feed(no)) = status.state
            && !status.moving
        {
            rig.from.held = feeds(rig.kind).from[usize::from(no)];
            rig.m.controller.command(Command::Resume).unwrap();
        }
        path.push(rig.now());
        rig.m.step();
        assert!(rig.m.ms < 2_000_000, "{status:?}");
    }
    let status = rig.m.controller.status();
    assert_eq!(status.ended, Some(Ended::Done), "{status:?}");
    assert_eq!(rig.m.motors.bad_pulses, 0);
    path
}

const START: Now = Now {
    head: [40.0, 60.0, 20.0],
    other: 250.0,
    fed: [0.0; 2],
    held: 0,
};

/// Where a selector is at first is where it is to be.
fn start(kind: Kind) -> Now {
    Now {
        other: if kind == Kind::Changer { 0.0 } else { 250.0 },
        ..START
    }
}

fn print(kind: Kind, z: &str, job: &str) -> Print {
    let mut rig = Rig::new(kind, z, start(kind));
    rig.m
        .controller
        .command(Command::Feeds(feeds(kind)))
        .unwrap();
    rig.m.start(job);
    let mut places = Vec::new();
    let path = finish(&mut rig, &mut places);
    Print { path, places }
}

/// Switches it on again and has it go on from there. `hot`: right away.
fn go_on(kind: Kind, z: &str, job: &str, place: &Place, left: Now, there: &Laid, hot: bool) -> Rig {
    let mut rig = Rig::new(kind, z, left);
    let top = there.iter().map(|(_, p, _)| p[2]).fold(0.0, f64::max);
    let several = matches!(kind, Kind::Heads | Kind::Carriages);
    if hot {
        for (block, to) in [(0, 0), (2, 1)] {
            rig.m.blocks[block].set(f64::from(place.heads[to]).max(25.0) as f32 - 8.0);
        }
        rig.m.run(300);
        let warm = place.heat[NOZZLE] - 30.0;
        // If one of them was only standing by, the other counts.
        let done = rig.m.put_aside(place, warm);
        assert_eq!(done, Ok(()), "{place:?}");
        assert!(
            rig.m
                .until(60, |m| m.controller.status().state == State::Idle)
        );
        assert_eq!(rig.m.outputs.heat, [0.0; 2]);
        assert!(rig.m.controller.place().unwrap().raised > 0.0);
        rig.m.run(5 * 60_000);
    }
    rig.m.return_to(job, place);
    let mut before = rig.now();
    loop {
        let status = rig.m.controller.status();
        let now = rig.now();
        let across = |i: usize| (now.head[i] - before.head[i]).abs() > 1e-4;
        let other = kind == Kind::Carriages && (now.other - before.other).abs() > 1e-4;
        if across(0) || across(1) || other {
            assert!(now.head[2] > top + 0.5, "{now:?} {top}");
        }
        if across(2) && !hot {
            // Neither of them sticks any more, if it was hot enough to.
            let coldest = 170.0;
            assert!(status.heat[NOZZLE] > 160.0 || place.heads[0] < coldest);
            let second = rig.m.blocks[2].now;
            assert!(
                !several || second > 160.0 || place.heads[1] < coldest,
                "{second}"
            );
        }
        before = now;
        match status.state {
            State::Waiting(Reason::Height) if !status.moving => {
                let near = there.iter().filter(|(_, p, _)| {
                    let x = match (kind, status.feed) {
                        (Kind::Carriages, 1) => now.other,
                        _ => now.head[0],
                    };
                    (p[0] - x).hypot(p[1] - now.head[1]) < 0.25
                });
                let under = near.map(|(_, p, _)| p[2]).fold(0.0, f64::max);
                let gap = now.head[2] - under - 0.1;
                assert!(gap > -0.025, "{gap}");
                rig.m
                    .controller
                    .command(match gap > 0.026 {
                        true => Command::Trim(-0.05),
                        false => Command::Touches(0.1),
                    })
                    .unwrap();
            }
            State::Waiting(Reason::Returned) => {
                if kind == Kind::Changer {
                    // It may have been at work when the power went. Somebody has it be where it is
                    // said to be.
                    let at = f64::from(status.feed) * 10.0;
                    rig.from.other += at - rig.now().other;
                }
                return rig;
            }
            State::Returning | State::Homing | State::Pausing | State::Waiting(_) => {}
            other => panic!("{other:?} {status:?}"),
        }
        rig.m.step();
        assert!(rig.m.ms < 1_500_000, "it does not find back: {status:?}");
    }
}

/// Returns how often each print head was in use then.
fn is_cut(kind: Kind, z: &str, job: &str, times: usize) -> [usize; 2] {
    let whole = print(kind, z, job);
    let wanted = laid(kind, &whole.path);
    assert!(wanted.iter().any(|w| w.0 == 0) && wanted.iter().any(|w| w.0 == 1));
    let amount: f64 = wanted.iter().map(|w| w.2).sum();
    let known: Vec<usize> = (0..whole.places.len())
        .filter(|i| whole.places[*i].is_some())
        .collect();
    assert!(known.len() > 200, "{}", known.len());
    let mut random = 4711u32;
    let mut heads = [0; 2];
    for n in 0..times {
        random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
        // One after the other, where there are two.
        let in_use = |i: &usize| whole.places[*i].map(|place| usize::from(place.head));
        let own = known.iter().copied().filter(|i| in_use(i) == Some(n % 2));
        let own: Vec<usize> = own.collect();
        let known = if own.len() > 100 { &own } else { &known };
        let at = known[(random >> 8) as usize % (known.len() - 11)];
        // What was written down last is up to a second old.
        let ms = at * 100 + (random >> 4) as usize % 1000;
        let place = whole.places[..=ms / 100]
            .iter()
            .rev()
            .skip(random as usize % 10);
        let place = place
            .flatten()
            .next()
            .copied()
            .unwrap_or(whole.places[at].unwrap());
        let left = whole.path[ms];
        let what = format!("{kind:?} {n} at {ms} ms, {left:?} {place:?}");
        let mut there = laid(kind, &whole.path[..ms]);
        let mut rig = go_on(kind, z, job, &place, left, &there, n % 3 == 0);
        heads[usize::from(place.head)] += 1;
        let path = {
            rig.m.controller.command(Command::Resume).unwrap();
            finish(&mut rig, &mut Vec::new())
        };
        there.extend(laid(kind, &path));
        same(&wanted, &there, &what);
        let twice = there.iter().map(|w| w.2).sum::<f64>() - amount;
        assert!((-0.5..8.0).contains(&twice), "{what}: {twice}");
    }
    heads
}

/// Whether both were, in all of them.
fn is_cut_in_both(kind: Kind) {
    let down = is_cut(kind, DOWN, &job(5), times(3));
    let up = is_cut(kind, UP, &job(5), times(2));
    is_cut(kind, DOWN, &bare(9), times(3));
    assert!((0..2).all(|i| down[i] + up[i] > 0), "{down:?} {up:?}");
}

const DOWN: &str = "position_endstop: 0";
const UP: &str = "position_endstop: 250\nhoming_positive_dir: true";

/// `TIMES`: how often, for a longer look.
fn times(usual: usize) -> usize {
    let times = std::env::var("TIMES").ok();
    times.and_then(|times| times.parse().ok()).unwrap_or(usual)
}

#[test]
fn with_two_print_heads() {
    is_cut_in_both(Kind::Heads);
}

#[test]
fn with_two_carriages() {
    is_cut_in_both(Kind::Carriages);
}

#[test]
fn with_a_changer() {
    is_cut(Kind::Changer, UP, &job(5), times(3));
}

#[test]
fn changed_by_hand() {
    is_cut(Kind::ByHand, DOWN, &job(5), times(3));
    is_cut(Kind::ByHand, DOWN, &bare(9), times(3));
}
