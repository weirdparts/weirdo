#![no_std]
#![no_main]

use weird_flash_protocol::{
    MAX_DATA, crc32,
    diretta::{self as wire, Image, Layout, Packet, Storage},
};
use weird_hal::chip::{
    countdown::{Mode, Prescale},
    fabric::RC_HZ,
    flash::{BASE, Flash, SECTOR},
    system,
};

#[allow(dead_code)]
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}
include!(concat!(env!("OUT_DIR"), "/layout.rs"));

struct Target(Flash);

// The loader, including all USB DMA buffers and the stack, lives above
// both SRAM download slots. Never dereference an address from the wire.
fn fits(layout: Layout, address: u32, length: u32) -> bool {
    [
        (layout.program, layout.limit),
        (layout.fabric, layout.fabric_size),
    ]
    .iter()
    .any(|&(base, size)| {
        address >= base
            && address
                .checked_add(length)
                .is_some_and(|end| end <= base + size)
    })
}

fn stored_record() -> [u8; wire::RECORD] {
    // SAFETY: a fixed, aligned record sector outside every executable image.
    unsafe { (RECORD_ADDRESS as *const [u8; wire::RECORD]).read_volatile() }
}

impl Target {
    fn program(&mut self, address: u32, data: &[u8]) -> bool {
        let mut words = [0u32; MAX_DATA / 4];
        for (word, bytes) in words.iter_mut().zip(data.chunks_exact(4)) {
            *word = u32::from_le_bytes(bytes.try_into().unwrap());
        }
        self.0.program(address, &words[..data.len() / 4]).is_ok()
    }
}

impl Storage for Target {
    fn invalidate(&mut self) -> bool {
        self.0.capacity() == CAPACITY
            && self.0.erase_sector(RECORD_ADDRESS).is_ok()
            && stored_record() == [0xff; wire::RECORD]
    }

    fn erase_application(&mut self) -> bool {
        // The record sector has already been erased. All sectors below the
        // application (including the loader's USB circuit) are off limits.
        let end = BASE + CAPACITY;
        for address in (FLASH.program..end).step_by(SECTOR as usize) {
            if address != RECORD_ADDRESS && self.0.erase_sector(address).is_err() {
                return false;
            }
        }
        // SAFETY: the checked flash capacity covers this fixed application range.
        (FLASH.program..end)
            .step_by(4)
            .all(|addr| unsafe { (addr as *const u32).read_volatile() == u32::MAX })
    }

    fn write(&mut self, persistent: bool, mut address: u32, mut bytes: &[u8]) -> bool {
        if bytes.len() > MAX_DATA
            || !bytes.len().is_multiple_of(4)
            || !address.is_multiple_of(4)
            || !fits(
                if persistent { FLASH } else { RAM },
                address,
                bytes.len() as u32,
            )
        {
            return false;
        }
        if !persistent {
            // SAFETY: the range is in one of the two idle low SRAM slots.
            unsafe {
                core::ptr::copy_nonoverlapping(bytes.as_ptr(), address as *mut u8, bytes.len())
            };
            return true;
        }
        // Uploads are strictly sequential. Erase each sector on first use,
        // including when a short packet straddles the sector boundary.
        while !bytes.is_empty() {
            let pos = address % SECTOR;
            let n = bytes.len().min((SECTOR - pos) as usize);
            if (pos == 0 && self.0.erase_sector(address).is_err())
                || !self.program(address, &bytes[..n])
            {
                return false;
            }
            address += n as u32;
            bytes = &bytes[n..];
        }
        true
    }

    fn verify(&self, layout: Layout, image: Image) -> bool {
        verify_image(layout, image, crc32)
    }

    fn commit(&mut self, record: &[u8; wire::RECORD]) -> bool {
        self.program(RECORD_ADDRESS + 4, &record[4..])
            && self.program(RECORD_ADDRESS, &record[..4])
            && stored_record() == *record
    }
}

fn verify_image(layout: Layout, image: Image, mut checksum: impl FnMut(&[u8]) -> u32) -> bool {
    // SAFETY: read only the fixed application slots after writes finish.
    // The CPU owns them until handoff. No DMA descriptors point into them.
    let mut check = |address, len, sum| {
        fits(if layout.persistent { FLASH } else { RAM }, address, len)
            && checksum(unsafe { core::slice::from_raw_parts(address as *const u8, len as usize) })
                == sum
    };
    check(layout.program, image.program, image.program_crc)
        && check(layout.fabric, image.fabric, image.fabric_crc)
}

// The USB linker reserves these words above the stack for warm resets.
const TAP: *mut [u32; 2] = system::USB_MAILBOX;
const ARMED: [u32; 2] = [0x4442_4c54, !0x4442_4c54];

fn saved_boot(cause: system::ResetCause) -> bool {
    // SAFETY: the first stage exclusively owns these aligned mailbox words.
    let marker = if cause.pin_only() || cause.software() {
        unsafe { TAP.read_volatile() }
    } else {
        [0; 2]
    };
    unsafe { TAP.write_volatile([0; 2]) };
    if (cause.pin_only() && marker == ARMED) || system::requested_usb(cause, marker) {
        return false;
    }
    let Some(image) = Image::parse(&stored_record(), FLASH.limit, FLASH.fabric_size) else {
        return false;
    };
    let mut chip = weird_hal::chip::init();
    let timer = &mut chip.countdown0;
    if cause.pin_only() {
        // Count verification time as part of the half-second window.
        timer.start(RC_HZ / 2, Prescale::By1, Mode::OneShot, false);
        unsafe { TAP.write_volatile(ARMED) };
    }
    let valid = verify_image(FLASH, image, |bytes| chip.crc.crc32(bytes));
    if cause.pin_only() {
        while valid && !timer.expired() {}
        unsafe { TAP.write_volatile([0; 2]) };
        timer.stop();
        timer.clear();
    }
    valid
}

fn jump(entry: u32, cause: system::ResetCause) -> ! {
    system::forward_reset_cause(cause);
    // SAFETY: verified entry is the start of an application slot. DMA is
    // idle. The supplied _start replaces gp, sp and mtvec before using RAM.
    unsafe { core::arch::asm!("fence.i", "jr {entry}", entry = in(reg) entry, options(noreturn)) }
}

// Keep this symbol in the final ELF so the installer can check that it
// selected the first stage and not a regular AG32 flash application.
#[unsafe(no_mangle)]
#[inline(never)]
extern "C" fn diretta_usb_loader_v1() -> ! {
    // The flags accumulate across resets. Clear them before arming a tap.
    let cause = system::reset_cause();
    system::clear_reset_cause();
    if saved_boot(cause) {
        jump(FLASH.program, cause);
    }

    let board = board::init();
    let mut target = Target(board.chip.flash);
    let mut usb = board.fabric.usb;
    usb.set_product(wire::PRODUCT);
    let mut timer = board.chip.countdown0;
    let mut session = wire::Session::default();
    let mut frame = [0u8; wire::FRAME];
    let mut used = 0;
    let mut want = wire::HEADER;
    let mut receiving = false;

    let entry = loop {
        // Discard stalled transfers, including a partial header. A deliberate
        // double tap stays in recovery until a successful upload or reset.
        if receiving && timer.expired() {
            receiving = false;
            timer.stop();
            timer.clear();
            session = wire::Session::default();
            used = 0;
            want = wire::HEADER;
        }
        let count = usb.read(&mut frame[used..want]);
        if count != 0 {
            receiving = true;
            timer.start(
                8 * board::FABRIC_CLOCK_HZ,
                Prescale::By1,
                Mode::OneShot,
                false,
            );
            used += count;
        }
        if used < want {
            continue;
        }
        if want == wire::HEADER {
            if let Some(size) = wire::frame_len(&frame[..used]) {
                want = size;
            } else {
                used = 0;
            }
            continue;
        }
        let packet = Packet::decode(wire::REQUEST, &frame[..used]);
        want = wire::HEADER;
        used = 0;
        let Some(packet) = packet else {
            session = wire::Session::default();
            continue;
        };
        let seq = packet.seq;
        let outcome = session.handle(packet, RAM, FLASH, &mut target);
        let response = Packet {
            seq,
            offset: system::device_id(),
            op: outcome.err().unwrap_or(wire::OK),
            data: &[],
        };
        usb.write_all(response.encode(wire::RESPONSE, &mut [0; wire::OVERHEAD]));
        if let Ok(Some(entry)) = outcome {
            timer.start(
                board::FABRIC_CLOCK_HZ / 4,
                Prescale::By1,
                Mode::OneShot,
                false,
            );
            while !usb.tx_idle() && !timer.expired() {}
            break entry;
        }
    };
    if !usb.detach() {
        system::reset();
    }
    // Let the host observe a disconnect even if the new program uses USB too.
    timer.start(
        board::FABRIC_CLOCK_HZ / 20,
        Prescale::By1,
        Mode::OneShot,
        false,
    );
    while !timer.expired() {}
    timer.stop();
    timer.clear();
    system::use_internal_clock();
    jump(entry, cause);
}

#[weird_hal::entry]
fn main() -> ! {
    diretta_usb_loader_v1()
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    system::reset()
}
