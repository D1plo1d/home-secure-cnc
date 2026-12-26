// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the core with the network does while a print goes on must not show in the print: it
//! encrypts pictures, waits for the card, lets browsers in, and gets to the job's file when
//! it can. Here it is held up on purpose, and the motors have to do the same all the same.

use core::fmt::Write;

use hs_cnc::{Ahead, Command, Ended};
use motion_sim::machine::{Machine, printer_profile};

/// As in `firmware/src/link.rs`.
const HOLDS: usize = 256 * 1024;
const PIECE: usize = 2048;

/// Rings in pieces of a tenth of a millimetre, as fast as a quick printer does them: some 1500
/// lines a second, which is more than slicers make of all but the finest models.
fn job() -> String {
    let mut job = String::from("M83\nG28\nM109 S205\nG1 X110 Y100 Z0.2 F9000\n");
    for i in 1..=30_000 {
        let angle = f64::from(i) * 0.1 / 10.0;
        let (x, y) = (100.0 + 10.0 * angle.cos(), 100.0 + 10.0 * angle.sin());
        writeln!(job, "G1 X{x:.3} Y{y:.3} E0.00333 F9000").unwrap();
    }
    job
}

/// Prints it. `held(ms)`: whether the core with the network is held up then. Returns where the
/// head was in every millisecond, and the least that was still ahead of the motion while there
/// was more to come.
fn print(holds: usize, held: impl Fn(u32) -> bool) -> (Vec<[f64; 4]>, usize) {
    let mut machine = Machine::new(printer_profile(), [30.0, 20.0, 5.0]);
    let (job, mut memory) = (job(), vec![0; holds]);
    let mut ahead = Ahead::new(&mut memory);
    machine.fed = true;
    machine.watch();
    let start = Command::Start(job.len() as u32);
    machine.controller.command(start).unwrap();
    ahead.begin(job.len() as u32);
    let (begun, mut least) = (machine.ms, usize::MAX);
    let mut piece = [0; PIECE];
    while machine.controller.status().job {
        let ms = machine.ms - begun;
        assert!(ms < 400_000, "it does not end");
        // Once in twenty milliseconds, a few kilobytes: `Shop::tick`.
        if ms.is_multiple_of(20) && !held(ms) {
            for _ in 0..8 {
                let Some((at, room)) = ahead.wants() else {
                    break;
                };
                let from = at as usize;
                ahead.put(at, &job.as_bytes()[from..from + room.min(1024)]);
            }
        }
        // The motion's side: `firmware/src/motion.rs`.
        if let Some((at, room)) = machine.controller.wants() {
            let len = ahead.take(at, &mut piece[..room.min(PIECE)]);
            machine.controller.feed(at, &piece[..len]);
        }
        if ms > 5000 && ahead.wants().is_some() {
            least = least.min(ahead.holds());
        }
        machine.step();
    }
    let status = machine.controller.status();
    assert_eq!(status.ended, Some(Ended::Done), "{status:?}");
    assert!(machine.finish(10));
    (machine.path.take().unwrap(), least)
}

#[test]
fn a_print_is_the_same_whatever_the_other_core_does() {
    let (free, _) = print(HOLDS, |_| false);
    // A picture a second goes to the card, which takes a quarter of a second for it; browsers
    // come and go; and now and then something takes three seconds.
    let busy = |ms: u32| {
        ms > 6000
            && (ms % 1000 < 250 || ms % 1700 < 300 || (ms % 9000 < 3000 && ms.is_multiple_of(7)))
            || (ms % 9000) < 3000 && ms > 9000
    };
    let (held, least) = print(HOLDS, busy);
    assert_eq!(free.len(), held.len());
    assert!(free == held, "the motors did something else");
    assert!(least > HOLDS / 8, "{least}");
}

#[test]
fn without_room_for_it_the_print_stops_and_starts() {
    // What this is for: with only what the controller holds itself, a third of a second is
    // enough for the head to stand still in the middle of a line.
    let (free, _) = print(HOLDS, |_| false);
    let (held, _) = print(PIECE, |ms| ms > 6000 && ms % 1700 < 400);
    assert!(
        held.len() > free.len() + 1000,
        "{} {}",
        held.len(),
        free.len()
    );
}
