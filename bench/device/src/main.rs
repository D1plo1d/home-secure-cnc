// SPDX-License-Identifier: AGPL-3.0-or-later

//! Counts the instructions `hs-motion` takes on a 32-bit RISC-V core. See
//! `run.sh`. Instructions, not cycles: a real core takes somewhat longer.

#![cfg_attr(target_os = "none", no_std, no_main)]

use hs_cnc::{
    Command, Controller, HeaterConfig, HomeConfig, Inputs, Kind, Profile, State, Tools, Verify,
};
use hs_motion::{
    Beam, BeamConfig, Bed, Curve, Delta, Engine, EngineConfig, Kinematics, Limits, MachineConfig,
    Move, Planner, Renderer, Round, SLOTS_PER_SAMPLE, Segment, Shaper, StepperConfig,
};

const AT: [f32; 3] = [125.0, 125.0, 0.0];

fn machine() -> MachineConfig {
    let stepper = |steps_per_mm, axis: u8| StepperConfig {
        steps_per_mm,
        step_bit: 2 * axis,
        dir_bit: 2 * axis + 1,
        reversed: false,
    };
    MachineConfig {
        kinematics: Kinematics::CoreXy,
        steppers: [
            stepper(160.0, 0),
            stepper(160.0, 1),
            stepper(400.0, 2),
            stepper(415.3, 3),
        ],
        shapers: [Shaper::ei(45.0, 0.1), Shaper::ei(38.0, 0.1), Shaper::NONE],
        more: [None; hs_motion::LINES],
        pressure_advance: 0.04,
        pressure_smooth: 0.04,
        beam: None,
    }
}

const LIMITS: Limits = Limits {
    speed: 2000.0,
    accel: 20_000.0,
    axis_speed: [2000.0, 2000.0, 20.0, 100.0],
    axis_accel: [20_000.0, 20_000.0, 400.0, 5_000.0],
    feed: 400.0,
    corner_speed: 10.0,
    cruise_ratio: 0.5,
    extruder_jump: 5.0,
    min: [0.0; 3],
    max: [250.0; 3],
    round: None,
    swing: None,
};

/// Says that a millisecond of work begins (N is odd) or ends, to `s31.c`: to the processor it
/// is nothing.
#[inline(always)]
fn mark<const N: i32>() {
    #[cfg(target_os = "none")]
    // SAFETY: it writes to the register that is always zero.
    unsafe {
        core::arch::asm!("slti x0, x0, {n}", n = const N, options(nomem, nostack));
    }
}

/// Mean and worst of some counts.
#[derive(Default)]
struct Tally {
    sum: u64,
    times: u64,
    worst: u64,
}

impl Tally {
    fn add(&mut self, count: u64) {
        self.sum += count;
        self.times += 1;
        self.worst = self.worst.max(count);
    }
}

/// What is drawn: `n` moves of a pattern.
type Pattern = fn(u32) -> Move;

/// Long diagonals, back and forth at up to 2 m/s, which is 450,000 steps a second for one of
/// the motors: the most steps.
fn fast(i: u32) -> Move {
    let far = if i % 2 == 0 { 100.0 } else { -100.0 };
    Move {
        to: [AT[0] + far, AT[1] + far, 0.0],
        extrude: 4.0,
        speed: 2000.0,
        beam: Beam::Off,
        mark: i,
    }
}

/// The same where a delta gets to, whose carriages go three times as fast as that.
fn fast_delta(i: u32) -> Move {
    let Move { to: [x, y, z], .. } = fast(i);
    Move {
        to: [x, AT[1] + 0.3 * (y - AT[1]), z],
        speed: 500.0,
        ..fast(i)
    }
}

/// A wobbly curve in pieces of about 0.02 mm: the most moves.
fn fine(i: u32) -> Move {
    let t = i as f32 * 0.02;
    // A parabola to and fro stands in for a sine.
    let wave = |t: f32| {
        let phase = t - (t as i32) as f32;
        let up = 4.0 * phase * (1.0 - phase);
        if (t as i32) % 2 == 0 { up } else { -up }
    };
    Move {
        to: [AT[0] + 1.0 * wave(t), AT[1] + 1.0 * wave(t + 0.5), 0.0],
        extrude: 0.001,
        speed: 300.0,
        beam: Beam::Off,
        mark: i,
    }
}

fn run(mut now: impl FnMut() -> u64, mut report: impl FnMut(&str, &str, &Tally)) {
    let patterns: [(&str, Pattern, u32); 2] = [("fast", fast, 12), ("fine", fine, 3000)];
    for (name, pattern, count) in patterns {
        let mut planner = Planner::<128>::new(LIMITS, AT).unwrap();
        let mut renderer = Renderer::new(&machine(), AT).unwrap();
        let mut out = [0u16; SLOTS_PER_SAMPLE];
        let (mut push, mut plan, mut render) =
            (Tally::default(), Tally::default(), Tally::default());
        let mut queued = 0;
        // As on a device: segments wait in a short ring between the two.
        let mut ring: [Option<Segment>; 16] = [None; 16];
        let mut ended = false;
        while !(ended && renderer.is_settled() && ring[0].is_none()) {
            while queued < count && !planner.is_full() {
                let next = pattern(queued);
                let start = now();
                planner.push(next).unwrap();
                push.add(now() - start);
                queued += 1;
            }
            for slot in ring.iter_mut().filter(|slot| slot.is_none()) {
                let start = now();
                *slot = planner.next_segment();
                plan.add(now() - start);
                ended = slot.is_none();
            }
            let mut taken = 0;
            let start = now();
            renderer.render(&mut out, || {
                let segment = ring.get_mut(taken)?.take();
                taken += 1;
                segment
            });
            render.add(now() - start);
            let used = ring.iter().position(Option::is_some).unwrap_or(0);
            ring.rotate_left(used);
        }
        assert!(renderer.faults() == Default::default());
        report(name, "push a move", &push);
        report(name, "next segment", &plan);
        report(name, "render 100 us", &render);
    }

    let mut renderer = Renderer::new(&machine(), AT).unwrap();
    let mut out = [0u16; SLOTS_PER_SAMPLE];
    let mut idle = Tally::default();
    for _ in 0..100 {
        let start = now();
        renderer.render(&mut out, || None);
        idle.add(now() - start);
    }
    report("idle", "render 100 us", &idle);
}

/// Three arms over a bed that is not flat: the most to work out for each sample.
/// Planning is in it too.
fn delta(mut now: impl FnMut() -> u64, mut report: impl FnMut(&str, &str, &Tally)) {
    let mut machine = machine();
    let delta = Delta::new(130.0, [280.0, 280.2, 279.9], [210.0, 330.0, 90.0]);
    machine.kinematics = Kinematics::Delta(delta);
    machine.steppers[2] = StepperConfig {
        step_bit: 4,
        dir_bit: 5,
        ..machine.steppers[0]
    };
    let mut limits = LIMITS;
    (limits.min, limits.max) = ([-120.0, -120.0, 0.0], [120.0, 120.0, 370.0]);
    limits.axis_speed[2] = 200.0;
    limits.round = Some(Round::new(&delta, 130.0, 120.0, [620.0; 3]));
    let config = EngineConfig {
        machine,
        limits,
        start: 0.25,
        patience: 0.1,
    };
    let mut heights = [0.0; 81];
    for (i, height) in heights.iter_mut().enumerate() {
        *height = 0.01 * (((i % 9) * 7 + (i / 9) * 5) % 9) as f32;
    }
    let bed = Bed {
        min: [-100.0; 2],
        max: [100.0; 2],
        count: [9; 2],
        curve: Curve::USUAL,
        fade: [1.0, 10.0],
        target: None,
        shift: [0.0; 3],
    };
    for (name, pattern, count) in [
        ("delta fast", fast_delta as Pattern, 12),
        ("delta fine", fine as Pattern, 3000),
    ] {
        let mut engine = Engine::<128>::new(&config, [0.0; 3]).unwrap();
        let mesh = engine.shape_bed(&bed, None, &mut heights);
        engine.set_mesh(mesh.ok());
        let mut out = [0u16; SLOTS_PER_SAMPLE];
        let mut render = Tally::default();
        let (mut queued, mut turn) = (0, 0);
        while queued < count || !engine.is_done() {
            while queued < count && !engine.is_full() {
                let mut next = pattern(queued);
                next.to = [next.to[0] - AT[0], next.to[1] - AT[1], 0.2];
                engine.push(next).unwrap();
                queued += 1;
            }
            if turn % 10 == 0 {
                mark::<3>();
            }
            let start = now();
            engine.render(&mut out);
            render.add(now() - start);
            if turn % 10 == 9 {
                mark::<4>();
            }
            turn += 1;
        }
        assert!(engine.faults() == Default::default());
        report(name, "plan and render 100 us", &render);
    }
}

/// A laser that engraves a picture: a piece every 0.1 mm at 300 mm/s, each with another power.
/// Planning is in it too.
fn picture(mut now: impl FnMut() -> u64, mut report: impl FnMut(&str, &str, &Tally)) {
    let mut machine = machine();
    machine.pressure_advance = 0.0;
    machine.pressure_smooth = 0.0;
    machine.beam = Some(BeamConfig {
        bit: 6,
        cycle: 50,
        most: 0.8,
        least: 0.05,
    });
    let config = EngineConfig {
        machine,
        limits: LIMITS,
        start: 0.25,
        patience: 0.1,
    };
    let mut engine = Engine::<128>::new(&config, AT).unwrap();
    engine.use_laser(true);
    engine.set_dark(false);
    let mut out = [0u16; SLOTS_PER_SAMPLE];
    let mut render = Tally::default();
    let mut queued = 0;
    while queued < 1200 || !engine.is_done() {
        while queued < 1200 && !engine.is_full() {
            queued += 1;
            let power = (queued * 37 % 100) as f32 / 100.0;
            let to = [AT[0] + queued as f32 * 0.1, AT[1], AT[2]];
            let wanted = Move {
                to,
                extrude: 0.0,
                speed: 300.0,
                beam: Beam::Even(power, 300.0),
                mark: queued,
            };
            engine.push(wanted).unwrap();
        }
        let start = now();
        engine.render(&mut out);
        render.add(now() - start);
    }
    assert!(engine.faults() == Default::default());
    report("laser", "a picture's 100 us", &render);
}

/// A whole machine printing a circle in fine pieces, as fast as it can: what the
/// core with the motors does between two pulse buffers.
fn job(mut now: impl FnMut() -> u64, mut report: impl FnMut(&str, &str, &Tally)) {
    let heater = Some(HeaterConfig {
        min_temp: 0.0,
        max_temp: 290.0,
        max_power: 1.0,
        pid_kp: 21.5,
        pid_ki: 1.06,
        pid_kd: 109.0,
        max_delta: None,
        every: 0.0,
        is_told: false,
        smooth_time: hs_cnc::SMOOTH_TIME,
        verify: Verify::NOZZLE,
    });
    let home = HomeConfig {
        stalls: false,
        by_hand: false,
        at_max: false,
        at: 0.0,
        fast: 100.0,
        slow: 20.0,
        back_off: 2.0,
        back_speed: 20.0,
    };
    let profile = Profile {
        firsts: hs_cnc::usual_firsts(),
        rows: None,
        hop: [0.0, 15.0, 50.0],
        tools: Tools::only(Kind::Printer),
        offset: [[0.0; 2]; 4],
        turns: false,
        engine: EngineConfig {
            machine: machine(),
            limits: LIMITS,
            start: 0.25,
            patience: 0.1,
        },
        home_order: [0, 1, 2],
        home: [home; 3],
        home_z_over: None,
        probe: None,
        bed: None,
        belt: None,
        heaters: core::array::from_fn(|i| (i < 2).then_some(heater).flatten()),
        extras: hs_cnc::Extras::NONE,
        coldest: 170.0,
        lift: 10.0,
        retract: 2.0,
        fan: hs_cnc::FanConfig::USUAL,
        nozzle_fan: hs_cnc::NozzleFan::USUAL,
        idle: 600.0,
        spindle: 0.0,
        laser: None,
        sensor: hs_cnc::FilamentSensor::Switch,
        pauses: true,
        feelers: [None; hs_cnc::FEELERS],
        shaping: None,
        retraction: None,
        filament_turn: 0.0,
        unmeasured: [None; 4],
        more: hs_cnc::More::NONE,
        motors: [None; hs_cnc::MORE_MOTORS],
        buttons: [None; hs_cnc::BUTTONS],
        feeders: [None; hs_cnc::EXTRUDERS],
        carriages: None,
    };
    let mut controller = Controller::<128>::new(&profile, 0.008).unwrap();
    let mut out = [0u16; 10 * SLOTS_PER_SAMPLE];
    let mut ms = 0;
    let _ = controller.command(Command::Home([true; 3]));
    // The switches close when the machine believes it has gone 5 mm down.
    let mut start = [0.0f32; 3];
    while controller.status().state != State::Idle {
        let at = controller.status().position;
        if !controller.is_seeking() {
            start = at;
        }
        let pressed = [0, 1, 2].map(|i| controller.is_seeking() && start[i] - at[i] > 3.0);
        while controller.work() {}
        controller.render(
            &mut out,
            Inputs {
                home: pressed,
                ..Inputs::default()
            },
        );
        ms += 1;
    }

    let mut text = Text {
        bytes: [0; TEXT],
        len: 0,
    };
    use core::fmt::Write;
    let _ = text.write_str("M83\nM109 S205\nG1 X125 Y125 F9000\n");
    for i in 0..1200u32 {
        let m = fine(i);
        let _ = write!(
            text,
            "G1 X{:.3} Y{:.3} E{:.5} F18000\n",
            m.to[0], m.to[1], 0.00123
        );
    }
    controller.command(Command::Start(text.len as u32)).unwrap();
    let (mut work, mut turn, mut tick, mut feed) = Default::default();
    let tallies: [&mut Tally; 4] = [&mut work, &mut turn, &mut tick, &mut feed];
    while controller.status().job {
        // Everything done for a millisecond of pulses, together.
        mark::<1>();
        let began = now();
        if let Some((at, room)) = controller.wants() {
            let from = at as usize;
            let start = now();
            controller.feed(at, &text.bytes[from..from + room.min(2048)]);
            tallies[3].add(now() - start);
        }
        for _ in 0..4 {
            let start = now();
            let more = controller.work();
            tallies[0].add(now() - start);
            if !more {
                break;
            }
        }
        if ms % 100 == 0 {
            let start = now();
            controller.tick(ms, [Some(205.0); hs_cnc::SENSORS]);
            tallies[2].add(now() - start);
        }
        controller.render(&mut out, Inputs::default());
        ms += 1;
        tallies[1].add(now() - began);
        mark::<2>();
    }
    let status = controller.status();
    assert!(status.ended == Some(hs_cnc::Ended::Done), "{status:?}");
    report("job", "read a line", &work);
    report("job", "take 2 kB", &feed);
    report("job", "look at the heat", &tick);
    report("job", "all of 1 ms", &turn);
}

/// Boards of the printer's own: a millisecond in which filament goes in fast and with pressure
/// advance, so that every step comes a little sooner or later than the last; and one in which X
/// and Y go as fast as printers do as well, on a second board.
fn boards(now: impl Fn() -> u64, report: impl Fn(&str, &str, &Tally)) {
    let head: &[&[u8]] = &[&[3]];
    let all: &[&[u8]] = &[&[0, 1, 2], &[3]];
    for (name, motors, gaps) in [
        ("head 35 mm/s", head, [0.0f32, 0.0, 24.0]),
        ("head flat out", head, [0.0, 0.0, 6.0]),
        // 32 microsteps, 160 steps for a millimetre.
        ("all 300 mm/s", all, [20.0, 31.0, 40.0]),
        ("all 600 mm/s", all, [10.0, 13.0, 24.0]),
    ] {
        let mut bench = hs_boards::bench::Bench::new(motors, 1_000_000);
        let mut turn = Tally::default();
        let (mut at, mut words, mut blocks) = ([0.0f32; 3], [0u16; 1000], 0);
        for ms in 0..2000u32 {
            words.fill(0);
            for (i, bit) in [0, 2, 6]
                .into_iter()
                .enumerate()
                .filter(|(i, _)| gaps[*i] > 0.0)
            {
                let at = &mut at[i];
                while *at < 1000.0 {
                    words[*at as usize] |= 1 << bit;
                    *at += gaps[i] * (1.0 + 0.3 * libm::sinf(ms as f32 * 0.02 + i as f32));
                }
                *at -= 1000.0;
            }
            let start = now();
            let time = 1_000_000 + u64::from(ms) * 1000;
            blocks += bench.turn(time, &words, 8);
            turn.add(now() - start);
        }
        let fault = bench.boards.fault();
        assert!(
            fault.is_none() && blocks > 500,
            "{fault:?}, {blocks} blocks"
        );
        report("boards", name, &turn);
    }
}

/// Looking at a picture of a webcam's, 1280 x 720, on the core that has nothing to do with the
/// motors: reading it, and finding a part on a needle or a round mark in it.
fn sight(now: impl Fn() -> u64, report: impl Fn(&str, &str, &Tally)) {
    use hs_see::{Place, jpeg, round, thing};
    let time = |what: &str, work: &mut dyn FnMut()| {
        let (mut tally, start) = (Tally::default(), now());
        work();
        tally.add(now() - start);
        report("sight", what, &tally);
    };
    let read = |bytes: &[u8]| jpeg::grey(bytes, 1280 * 720).ok();
    let empty = read(include_bytes!("../empty.jpg")).expect("a picture");
    let mut part = None;
    time("read a picture", &mut || {
        part = read(include_bytes!("../part.jpg"));
    });
    let part = part.expect("a picture");
    let near = Place {
        at: [640.0, 360.0],
        reach: 100.0,
    };
    let mut found = None;
    time("find a part", &mut || {
        found = thing(&part, &empty, 330.0, &near);
    });
    let turned = found.expect("a part").turn;
    assert!((3.5..4.5).contains(&-turned), "{turned}");
    time("find a round mark", &mut || {
        found = round(&empty, 34.0, &near);
    });
    assert!(found.is_some());
}

const TEXT: usize = 48 * 1024;

struct Text {
    bytes: [u8; TEXT],
    len: usize,
}

impl core::fmt::Write for Text {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let end = self.len + s.len();
        self.bytes
            .get_mut(self.len..end)
            .ok_or(core::fmt::Error)?
            .copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

#[cfg(target_os = "none")]
mod bare_metal {
    use core::fmt::Write;

    /// For the queues, which the firmware lends from a `static`. Nothing is taken from it while
    /// anything is counted.
    #[global_allocator]
    static HEAP: embedded_alloc::LlffHeap = embedded_alloc::LlffHeap::empty();

    /// QEMU `virt` machine: 16550 UART data register.
    const UART: *mut u8 = 0x1000_0000 as *mut u8;
    /// QEMU `virt` machine: test finisher. Writing here stops the emulator.
    const FINISHER: *mut u32 = 0x0010_0000 as *mut u32;

    struct Console;

    impl Write for Console {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            for byte in s.bytes() {
                // SAFETY: the UART data register is always writable on this
                // machine and has no side effect other than output.
                unsafe { UART.write_volatile(byte) };
            }
            Ok(())
        }
    }

    fn exit(failed: bool) -> ! {
        let code = if failed { (1 << 16) | 0x3333 } else { 0x5555 };
        // SAFETY: writing the finisher register powers the machine off.
        unsafe { FINISHER.write_volatile(code) };
        loop {
            core::hint::spin_loop();
        }
    }

    fn instructions() -> u64 {
        loop {
            let high = riscv::register::minstreth::read();
            let low = riscv::register::minstret::read();
            if high == riscv::register::minstreth::read() {
                return ((high as u64) << 32) | low as u64;
            }
        }
    }

    #[riscv_rt::entry]
    fn main() -> ! {
        // SAFETY: turns the FPU on before anything uses it; harmless without.
        unsafe { riscv::register::mstatus::set_fs(riscv::register::mstatus::FS::Initial) };
        // SAFETY: it is only called here, before anything is allocated.
        unsafe {
            embedded_alloc::init!(HEAP, 8 << 20);
        }
        let report = |name: &str, what: &str, tally: &super::Tally| {
            let mean = tally.sum / tally.times;
            let _ = writeln!(
                Console,
                "BENCH,{name},{what},times {},mean {mean},worst {}",
                tally.times, tally.worst
            );
        };
        super::run(instructions, report);
        super::delta(instructions, report);
        super::picture(instructions, report);
        super::job(instructions, report);
        super::boards(instructions, report);
        super::sight(instructions, report);
        let _ = writeln!(
            Console,
            "SIZE,renderer {},planner {},segment {},controller {},head {}",
            size_of::<super::Renderer>(),
            size_of::<super::Planner<128>>(),
            size_of::<super::Segment>(),
            size_of::<super::Controller<128>>(),
            size_of::<hs_boards::Boards>()
        );
        exit(false)
    }

    #[panic_handler]
    fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
        let _ = writeln!(Console, "PANIC {info}");
        exit(true)
    }
}

#[cfg(not(target_os = "none"))]
fn main() {
    let start = std::time::Instant::now();
    let now = || start.elapsed().as_nanos() as u64;
    let report = |name: &str, what: &str, tally: &Tally| {
        println!("{name}, {what}: {} ns on average", tally.sum / tally.times);
    };
    run(now, report);
    delta(now, report);
    picture(now, report);
    job(now, report);
    boards(now, report);
    sight(now, report);
}
