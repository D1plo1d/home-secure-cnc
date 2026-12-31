// SPDX-License-Identifier: AGPL-3.0-or-later

//! Boards that are ready, and that confirm whatever they are told, to count how much work that
//! is (`bench/device`).

use crate::board::{Moves, Step};
use crate::boards::TO;
use crate::program::Program;
use crate::wire::{BLOCK, Blocks, CONTENT, block};
use crate::wiring::{At, Board, Motor, Pin, Wiring};
use crate::{Boards, Frame, Words};
use alloc::boxed::Box;
use alloc::string::ToString;
use alloc::sync::Arc;
use alloc::vec::Vec;

const SAYS: &[&str] = &[
    "get_clock",
    "queue_step oid=%c interval=%u count=%hu add=%hi",
    "set_next_step_dir oid=%c dir=%c",
    "reset_step_clock oid=%c clock=%u",
    "queue_digital_out oid=%c clock=%u on_ticks=%u",
    "allocate_oids count=%c",
    "get_config",
    "finalize_config crc=%u",
    "reset",
    "config_stepper oid=%c step_pin=%c dir_pin=%c invert_step=%c step_pulse_ticks=%u",
];

/// The boards, and what each has got of a block.
pub struct Bench {
    /// Ours.
    pub boards: Boards,
    blocks: Vec<(Blocks, u8)>,
}

impl Bench {
    /// Some that are ready at `now`, each with the motors of these axes.
    pub fn new(motors: &[&[u8]], now: u64) -> Self {
        let pin = || Pin {
            name: "P0".to_string(),
            pull: 0,
            inverted: false,
        };
        let motor = |axis: &u8| Motor {
            axis: *axis,
            number: *axis,
            step: pin(),
            dir: pin(),
            enable: None,
            driver: None,
            pulse: 1e-7,
        };
        let board = |(i, motors): (usize, &&[u8])| Board {
            head: None,
            head_shakes: None,
            name: i.to_string(),
            at: At::Can([i as u8; 6]),
            motors: motors.iter().map(motor).collect(),
            jobs: Vec::new(),
            stalls: [None; 3],
            shakes: Vec::new(),
            angles: Vec::new(),
            behind: None,
            effector: None,
            front: None,
            crash: false,
            phase: false,
            cell: None,
            balances: Vec::new(),
            pots: Vec::new(),
            glows: Vec::new(),
            expanders: Vec::new(),
            sercoms: Vec::new(),
            clocks: Vec::new(),
        };
        let wiring = Wiring {
            is_bus_on_usb: false,
            has_palette: false,
            boards: motors.iter().enumerate().map(board).collect(),
            goes_far: false,
            pulls: [3, 3, 4],
            chain: Vec::new(),
        };
        let mut boards = Boards::new(&Arc::new(wiring.clone()), now);
        let words = Words::only(SAYS);
        for (i, board) in wiring.boards.iter().enumerate() {
            let program = Program::make_any(board, &words).map(Box::new);
            if let (Some(to), Some(program)) = (boards.board(i), program) {
                to.be_ready(now, program);
                assert!(matches!(to.step, Step::Ready));
            }
        }
        Self {
            boards,
            blocks: motors.iter().map(|_| (Blocks::new(), 1)).collect(),
        }
    }

    /// Everything that is done in a millisecond: the pulses, what is due, so many frames out and
    /// what the boards say to them in. Returns how many blocks there were.
    pub fn turn(&mut self, now: u64, words: &[u16], frames: u32) -> u32 {
        let moves = Moves {
            driven: hs_cnc::Driven::FIRST,
            counts: true,
            lights: false,
            limp: 0,
            fine: [[0; 2]; 2],
            steps: [0; 2],
        };
        self.boards.play(now, now + 11_000, words, moves);
        self.boards.tend(now, false, None, hs_cnc::Heeds::default());
        let mut blocks = 0;
        for _ in 0..frames {
            let Some(frame) = self.boards.say(now) else {
                break;
            };
            let i = usize::from(frame.id.wrapping_sub(TO) / 2);
            let Some((theirs, next)) = self.blocks.get_mut(i) else {
                continue;
            };
            theirs.put(&frame.data[..usize::from(frame.len)]);
            let mut content = [0; CONTENT];
            while let Some((number, _)) = theirs.next(&mut content) {
                *next = number.wrapping_add(1);
                blocks += 1;
                let mut out = [0; BLOCK];
                let len = block(*next, &[], &mut out) as u8;
                let mut data = [0; 8];
                data.copy_from_slice(&out[..8]);
                let id = frame.id + 1;
                self.boards.hear(now, &Frame { id, data, len });
            }
        }
        blocks
    }
}
