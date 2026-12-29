// SPDX-License-Identifier: AGPL-3.0-or-later

//! `crates/hs-board` as a module for the browser. `web/board/worker.js` calls it, as the other
//! slicers have a worker around their own. What goes in and comes out: `hs_board::Engine`.

#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

#[cfg(target_arch = "wasm32")]
mod wasm {
    use alloc::vec::Vec;
    use core::cell::RefCell;
    use hs_board::Engine;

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

    /// Does what is asked with the input. Returns how long the output is; or below zero, by one more
    /// than that, how long the sentence is that says why not.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn hs_call(op: u32) -> i32 {
        let (input, output, engine) = &mut *GLOBAL.0.borrow_mut();
        let engine = engine.get_or_insert_with(Engine::new);
        match engine.call(op, input, &mut |v| hs_said(v)) {
            Ok(out) => {
                *output = out;
                output.len() as i32
            }
            Err(why) => {
                *output = why.into_bytes();
                -1 - output.len() as i32
            }
        }
    }

    /// Where the output of the last call is.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn hs_output() -> *const u8 {
        GLOBAL.0.borrow().1.as_ptr()
    }
}
