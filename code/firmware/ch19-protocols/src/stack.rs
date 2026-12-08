//! How deep the main stack has been: paint what is free of it with a pattern,
//! run the code, and find the lowest word that no longer holds the pattern.
//! The stack grows down, from `_stack_start` toward `_stack_end`.

use core::ptr;

// Symbols that esp-hal's linker script defines at the stack's edges: their
// addresses are all that is used.
unsafe extern "C" {
    static _stack_end: u8;
    static _stack_start: u8;
}

/// The pattern painted on the free stack.
const PAINT: u32 = 0x5a5a_5a5a;

/// esp-hal keeps a guard word 60 bytes above the stack's end, which a debugger
/// may watch: the paint starts above it.
const GUARD: usize = 64;

/// What the caller's own frame may still grow by: the paint stops this far
/// below the current stack pointer.
const MARGIN: usize = 512;

// ANCHOR: paint
/// Paints the main stack's free words below the caller, so that [`deepest`]
/// can tell later how far the stack reached. Call it from the main task.
pub fn paint() {
    let (low, high) = (bottom() + GUARD, sp() - MARGIN);
    for address in (low..high).step_by(4) {
        // SAFETY: the words between the guard and the stack pointer, less a
        // margin, belong to no live frame: nothing reads them before they are
        // written again.
        unsafe { ptr::write_volatile(address as *mut u32, PAINT) };
    }
}

/// The most of the main stack used since [`paint`], in bytes from its top.
pub fn deepest() -> usize {
    let low = bottom() + GUARD;
    let untouched = (low..top())
        .step_by(4)
        // SAFETY: every word of the main stack is readable.
        .take_while(
            |&address| unsafe { ptr::read_volatile(address as *const u32) } == PAINT,
        )
        .count();
    top() - low - untouched * 4
}

/// The size of the main stack, in bytes.
pub fn size() -> usize {
    top() - bottom()
}
// ANCHOR_END: paint

fn bottom() -> usize {
    (&raw const _stack_end).addr()
}

fn top() -> usize {
    (&raw const _stack_start).addr()
}

/// About where the stack pointer is: the address of a local.
#[inline(never)]
fn sp() -> usize {
    let local = 0_u32;
    (&raw const local).addr()
}
