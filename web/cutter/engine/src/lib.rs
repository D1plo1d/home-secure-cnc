// SPDX-License-Identifier: AGPL-3.0-or-later

//! `crates/hs-cut` as a module for the browser. `web/cutter/worker.js` calls it, as the slicer
//! for printers has a worker around its own.
//!
//! What goes in and comes out are numbers (`hs_cut::Ops`), eight bytes each, the lowest first,
//! but for `gcode` (7): there it is text both ways.

#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

use alloc::vec::Vec;
use hs_cut::Engine;

/// `gcode`: the name, and on a second line the sheet.
const GCODE: u32 = 7;

/// Does what is asked of it. `None`: it makes no sense.
pub fn call(engine: &mut Engine, op: u32, input: &[u8]) -> Option<Vec<u8>> {
    if op == GCODE {
        let about = core::str::from_utf8(input).ok()?;
        return Some(engine.text(about).into_bytes());
    }
    let (numbers, rest) = input.as_chunks::<8>();
    rest.is_empty().then_some(())?;
    let numbers: Vec<f64> = numbers.iter().map(|v| f64::from_le_bytes(*v)).collect();
    let out = engine.call(op, &numbers)?;
    Some(out.iter().flat_map(|v| v.to_le_bytes()).collect())
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use alloc::vec::Vec;
    use core::cell::RefCell;
    use hs_cut::Engine;

    #[global_allocator]
    static ALLOCATOR: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

    #[panic_handler]
    fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
        core::arch::wasm32::unreachable()
    }

    struct SingleThreaded(RefCell<(Vec<u8>, Vec<u8>, Option<Engine>)>);

    // SAFETY: wasm32-unknown-unknown has no threads; nothing else can reach
    // the cell while a call is using it.
    #[allow(unsafe_code)]
    unsafe impl Sync for SingleThreaded {}

    static GLOBAL: SingleThreaded = SingleThreaded(RefCell::new((Vec::new(), Vec::new(), None)));

    /// Makes room for `len` bytes of input and returns where to write them.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn hs_input(len: u32) -> *mut u8 {
        let input = &mut GLOBAL.0.borrow_mut().0;
        input.clear();
        input.resize(len as usize, 0);
        input.as_mut_ptr()
    }

    /// Does what is asked with the input. Returns how long the output is, or -1.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn hs_call(op: u32) -> i32 {
        let (input, output, engine) = &mut *GLOBAL.0.borrow_mut();
        let result = super::call(engine.get_or_insert_with(Engine::new), op, input);
        let ok = result.is_some();
        *output = result.unwrap_or_default();
        if ok { output.len() as i32 } else { -1 }
    }

    /// Where the output of the last call is.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn hs_output() -> *const u8 {
        GLOBAL.0.borrow().1.as_ptr()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_go_in_and_come_out() {
        let mut engine = Engine::new();
        let bytes =
            |numbers: &[f64]| -> Vec<u8> { numbers.iter().flat_map(|v| v.to_le_bytes()).collect() };
        let line = [1.0, 0.0, 0.0, 1.0, 0.0, 2.0, 0.0, 0.0, 9.0, 0.0];
        assert_eq!(call(&mut engine, 2, &bytes(&line)), Some(bytes(&[1.0])));
        assert_eq!(call(&mut engine, 2, &bytes(&line)[1..]), None);
        let text = call(&mut engine, GCODE, b"A line\nCard").unwrap();
        assert!(text.starts_with(b"; for a laser cutter\n"));
    }
}
