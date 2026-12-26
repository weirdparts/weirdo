//! What the IDE's tools in a program share: how a request reaches the right
//! one, and its answer.
//!
//! The USB driver hands each packet to the first tool, which passes on what is
//! not for it. The linker connects them, see
//! `weird_board_config::ch32::tool_symbols`.

use core::ptr::addr_of_mut;
use weird_link::Writer;

pub type Request = unsafe extern "C" fn(*const u8, usize) -> bool;
/// Only the place, because the message would add 7 KB to every program.
pub type Panicked = extern "C" fn(&core::panic::Location<'_>);

// In a section of its own, so that builds without tools drop it.
#[unsafe(link_section = ".data.weird_tool_reply")]
static mut REPLY: ([u8; weird_link::LONGEST], usize) = ([0; weird_link::LONGEST], 0);

core::arch::global_asm!(
    r#"
    .section .text.weird_tool_reply, "ax", @progbits
    .globl weird_tool_reply
    .type weird_tool_reply, @function
weird_tool_reply:
    tail {reply}
    .text
"#,
    reply = sym reply,
);

/// Answer the request in `packet` if it is for `service`, or ask the `next`
/// tool. Returns whether it was for one of them.
///
/// # Safety
/// `packet` has `length` bytes, and interrupts are off.
#[inline(always)]
pub unsafe fn answer(
    packet: *const u8,
    length: usize,
    service: u8,
    next: Option<Request>,
    respond: impl FnOnce(&[u8], &mut Writer) -> Option<()>,
) -> bool {
    // SAFETY: the caller's packet, and nothing else has the answer meanwhile.
    unsafe {
        let bytes = core::slice::from_raw_parts(packet, length);
        if weird_link::request(bytes) != Some(service) {
            return next.is_some_and(|next| next(packet, length));
        }
        let reply = &mut *addr_of_mut!(REPLY);
        reply.1 = weird_link::reply(bytes, &mut reply.0, respond);
    }
    true
}

/// Put a waiting answer in `to` and return its length, or 0.
unsafe extern "C" fn reply(to: *mut u8) -> usize {
    // SAFETY: an idle endpoint's 64-byte buffer, with interrupts off.
    unsafe {
        let reply = &mut *addr_of_mut!(REPLY);
        let length = core::mem::take(&mut reply.1);
        for (at, byte) in reply.0[..length].iter().enumerate() {
            to.add(at).write_volatile(*byte);
        }
        length
    }
}
