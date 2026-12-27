// SPDX-License-Identifier: AGPL-3.0-or-later

//! `crates/hs-mill` as a module for the browser. `web/mill/worker.js` calls it, as the slicer
//! for printers has a worker around its own.
//!
//! What goes in and comes out are numbers (`hs_mill::Ops`), eight bytes each, the lowest first,
//! but for `gcode` (7): there it is text both ways.

#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

use alloc::vec::Vec;
use hs_mill::Engine;

/// `gcode`: the name, and on a second line the sheet.
const GCODE: u32 = 7;

/// Does what is asked of it. `None`: it makes no sense.
pub fn call(
    engine: &mut Engine,
    op: u32,
    input: &[u8],
    said: &mut dyn FnMut(f64),
) -> Option<Vec<u8>> {
    if op == GCODE {
        let about = core::str::from_utf8(input).ok()?;
        return Some(engine.text(about)?.into_bytes());
    }
    let (numbers, rest) = input.as_chunks::<8>();
    rest.is_empty().then_some(())?;
    let numbers: Vec<f64> = numbers.iter().map(|v| f64::from_le_bytes(*v)).collect();
    let out = engine.call(op, &numbers, said)?;
    Some(out.iter().flat_map(|v| v.to_le_bytes()).collect())
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use alloc::vec::Vec;
    use core::cell::RefCell;
    use hs_mill::Engine;

    #[global_allocator]
    static ALLOCATOR: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

    #[panic_handler]
    fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
        core::arch::wasm32::unreachable()
    }

    #[allow(unsafe_code)]
    #[link(wasm_import_module = "env")]
    unsafe extern "C" {
        /// Hears how much of it is done.
        safe fn hs_said(part: f64);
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
        let result = super::call(
            engine.get_or_insert_with(Engine::new),
            op,
            input,
            &mut |v| hs_said(v),
        );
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
        let mut ask = |op: u32, input: &[u8]| call(&mut engine, op, input, &mut |_| {});
        let stock = [50.0, 40.0, 6.0, 0.3, 5.0, 0.2, 1.5, 5.0, 80.0];
        assert_eq!(ask(1, &bytes(&stock)), Some(Vec::new()));
        let square = [
            1.0, 0.0, 6.0, 0.0, 1.0, 1.0, 4.0, 10.0, 10.0, 40.0, 10.0, 40.0, 30.0, 10.0, 30.0,
        ];
        assert_eq!(ask(8, &bytes(&square)), Some(bytes(&[1.0])));
        assert_eq!(ask(8, &bytes(&square)[1..]), None);
        assert_eq!(ask(GCODE, b"Nothing"), None);
        let tool = [1.0, 0.0, 3.0, 2.0, 1.2, 0.3, 1000.0, 300.0, 1e4, 20.0, 60.0];
        assert_eq!(ask(4, &bytes(&tool)), Some(Vec::new()));
        let mut placed = [0.0; 14];
        (placed[0], placed[1]) = (1.0, 1.0);
        for i in [2, 6, 10] {
            placed[i] = 1.0;
        }
        let said = ask(5, &bytes(&placed)).unwrap();
        assert_eq!(said.len(), 8 * (3 + 6 + 1));
        let text = ask(GCODE, b"A square\nPlywood").unwrap();
        assert!(text.starts_with(b"; for a mill\n"));
    }
}
