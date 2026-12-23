//! One upload per WebAssembly instance. The host fills PROGRAM and FABRIC,
//! writes each outgoing FRAME and replaces it with the loader's reply.
#![no_std]

mod chiare;

use weird_flash_protocol::{MAX_DATA, diretta as wire};

// Diretta v1 USB slots, relative to the application only. Never expose an
// arbitrary address or an erase command to the tutorial.
const RAM_LIMIT: usize = 8192;
const FLASH_LIMIT: usize = 36 * 1024;
const CIRCUIT: usize = 99_944;
const DEVICE: u32 = 0x4020_0001;

// One transfer per instance. Keep Diretta's smaller bound in finish_seq.
const _: () = assert!(chiare::LIMIT >= FLASH_LIMIT);
#[unsafe(no_mangle)]
pub static mut PROGRAM: [u8; chiare::LIMIT] = [0; chiare::LIMIT];
#[unsafe(no_mangle)]
pub static mut FABRIC: [u8; CIRCUIT] = [0; CIRCUIT];
#[unsafe(no_mangle)]
pub static mut FRAME: [u8; wire::FRAME] = [0; wire::FRAME];

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    core::arch::wasm32::unreachable()
}

#[unsafe(no_mangle)]
pub extern "C" fn response_size() -> usize {
    wire::OVERHEAD
}

// Return the index of FINISH. The program and FPGA image each begin at a
// packet boundary even when the last program packet is short.
#[unsafe(no_mangle)]
pub extern "C" fn finish_seq(program: usize, fabric: usize, flash: bool) -> usize {
    let limit = if flash { FLASH_LIMIT } else { RAM_LIMIT };
    if program == 0
        || program > limit
        || !program.is_multiple_of(4)
        || !matches!(fabric, 0 | CIRCUIT)
    {
        return 0;
    }
    2 + program.div_ceil(MAX_DATA) + fabric.div_ceil(MAX_DATA)
}

#[unsafe(no_mangle)]
pub extern "C" fn request(seq: usize, program: usize, fabric: usize, flash: bool) -> usize {
    let end = finish_seq(program, fabric, flash);
    if seq != 0 && (end == 0 || seq > end) {
        return 0;
    }
    // SAFETY: wasm32, no threads, imports or callbacks. No references
    // escape a call. The three fixed regions are disjoint and sized above.
    let frame = unsafe { &mut FRAME[..] };
    let record;
    let (op, offset, bytes): (_, _, &[u8]) = if seq == 0 {
        (wire::HELLO, 0, &[])
    } else if seq == end {
        (wire::FINISH, program + fabric, &[])
    } else {
        let code = unsafe { &PROGRAM[..program] };
        let circuit = unsafe { &FABRIC[..fabric] };
        if seq == 1 {
            record = wire::Image::new(code, circuit).record();
            (if flash { wire::FLASH } else { wire::RAM }, 0, &record)
        } else {
            let index = seq - 2;
            let split = program.div_ceil(MAX_DATA);
            let (base, payload, chunk) = if index < split {
                (0, code, index)
            } else {
                (program, circuit, index - split)
            };
            let start = chunk * MAX_DATA;
            (
                wire::DATA,
                base + start,
                &payload[start..payload.len().min(start + MAX_DATA)],
            )
        }
    };
    wire::Packet {
        seq: seq as u32,
        offset: offset as u32,
        op,
        data: bytes,
    }
    .encode(wire::REQUEST, frame)
    .len()
}

#[unsafe(no_mangle)]
pub extern "C" fn acknowledge(seq: u32) -> i32 {
    // SAFETY: same synchronous ownership as request().
    let bytes = unsafe { &FRAME[..wire::OVERHEAD] };
    match wire::Packet::decode(wire::RESPONSE, bytes) {
        Some(reply) if reply.seq == seq && reply.offset == DEVICE => reply.op.into(),
        _ => -1,
    }
}
