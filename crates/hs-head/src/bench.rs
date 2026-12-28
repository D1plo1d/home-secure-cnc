// SPDX-License-Identifier: AGPL-3.0-or-later

//! A head that is ready, and a board that confirms whatever it is told, to count how much work
//! that is (`bench/device`).

use crate::head::{FROM, Step};
use crate::wire::{BLOCK, Blocks, CONTENT, block};
use crate::words::form;
use crate::{Frame, Head, Words};
use hs_cnc::{HeadConfig, Thermistor};

const SAYS: &[&str] = &[
    "get_clock",
    "queue_step oid=%c interval=%u count=%hu add=%hi",
    "set_next_step_dir oid=%c dir=%c",
    "reset_step_clock oid=%c clock=%u",
    "queue_digital_out oid=%c clock=%u on_ticks=%u",
];

/// The head, and what the board has got of a block.
pub struct Bench {
    /// The head.
    pub head: Head,
    blocks: Blocks,
    next: u8,
}

impl Bench {
    /// One that is ready at `now`.
    pub fn new(config: &HeadConfig, now: u64) -> Self {
        let mut head = Head::new(config, &Thermistor::epcos(), now);
        let mut words = Words::none();
        for (id, text) in SAYS.iter().enumerate() {
            if let Some((name, form)) = form(text, id as f64) {
                words.set(name, form);
            }
        }
        head.be_ready(now, &words);
        assert!(matches!(head.step, Step::Ready));
        Self {
            head,
            blocks: Blocks::new(),
            next: 1,
        }
    }

    /// Everything that is done in a millisecond: the pulses, what is due, four frames out and
    /// what the board says to them in. Returns how many blocks there were.
    pub fn turn(&mut self, now: u64, words: &[u16], pins: [u16; 2]) -> u32 {
        self.head.play(now, now + 11_000, words, pins);
        self.head.tend(now);
        let mut blocks = 0;
        for _ in 0..4 {
            let Some(frame) = self.head.say(now) else {
                break;
            };
            if frame.id == FROM - 1 {
                self.blocks.put(&frame.data[..usize::from(frame.len)]);
            }
            let mut content = [0; CONTENT];
            while let Some((number, _)) = self.blocks.next(&mut content) {
                self.next = number.wrapping_add(1);
                blocks += 1;
                let mut out = [0; BLOCK];
                let len = block(self.next, &[], &mut out);
                let mut data = [0; 8];
                data.copy_from_slice(&out[..8]);
                let len = len as u8;
                self.head.hear(
                    now,
                    &Frame {
                        id: FROM,
                        data,
                        len,
                    },
                );
            }
        }
        blocks
    }
}
