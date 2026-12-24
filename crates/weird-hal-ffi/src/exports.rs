mod analog;
mod analog_front;
mod console;
pub use analog::*;
pub use analog_front::*;
mod can;
mod display;
mod gpio;
mod i2c;
mod pioc;
pub(crate) mod pixels;
mod power;
mod spi;
mod storage;
mod time;
mod touch;
mod usb;
pub use {
    can::*, console::*, display::*, gpio::*, i2c::*, pioc::*, power::*, spi::*, storage::*,
    time::*, touch::*, usb::*,
};

use crate::{
    backend::{Console, Pin, Platform},
    handles::Handles,
    *,
};
use core::{
    cell::{Cell, UnsafeCell},
    mem::MaybeUninit,
};

enum Resource {
    Watchdog(crate::backend::Watchdog),
    Pin(Pin),
    Console(Console),
    Uart(Console),
    #[cfg(feature = "i2c")]
    I2c(crate::backend::I2cBus),
    #[cfg(all(feature = "i2c-target", any(feature = "host-test", feature = "x035")))]
    I2cTarget(crate::backend::I2cTarget),
    #[cfg(feature = "soft-spi")]
    Spi(crate::backend::SoftSpi),
    #[cfg(feature = "spi")]
    HardwareSpi(crate::backend::HardwareSpi),
    #[cfg(feature = "can")]
    Can(crate::backend::Can),
    #[cfg(feature = "analog")]
    Adc(crate::backend::AnalogPin),
    #[cfg(feature = "analog")]
    Pwm(crate::backend::Pwm),
    #[cfg(feature = "analog-front")]
    Opamp(crate::backend::Opamp),
    #[cfg(feature = "analog-front")]
    Comparator(crate::backend::Comparator),
    #[cfg(feature = "analog-front")]
    TouchKey(crate::backend::TouchKey),
    #[cfg(feature = "storage")]
    Storage,
    #[cfg(feature = "pioc-abi")]
    Pioc(crate::backend::Pioc),
    #[cfg(feature = "usb-hid-abi")]
    UsbHid,
    #[cfg(feature = "usb-midi-abi")]
    UsbMidi,
    #[cfg(feature = "pd-sink-abi")]
    UsbPd,
    Display(u32),
    Touch(u32),
}
struct State {
    platform: Platform,
    handles: Handles<Resource>,
}
impl State {
    fn release(&mut self, handle: u32) -> Result<(), u32> {
        match self.handles.remove(handle)? {
            Resource::Watchdog(w) => self.platform.watchdog_release(w),
            Resource::Pin(pin) => {
                #[cfg(feature = "irq")]
                let mut pin = pin;
                #[cfg(feature = "irq")]
                let _ = pin.irq(0, None);
                self.platform.release(pin);
            }
            Resource::Console(console) => self.platform.console = Some(console),
            Resource::Uart(uart) => self.platform.release_uart(uart),
            #[cfg(feature = "i2c")]
            Resource::I2c(bus) => return self.platform.release_i2c(bus),
            #[cfg(all(feature = "i2c-target", any(feature = "host-test", feature = "x035")))]
            Resource::I2cTarget(target) => {
                self.platform.release_i2c_target(target);
                crate::i2c_target::set(None);
            }
            #[cfg(feature = "soft-spi")]
            Resource::Spi(bus) => self.platform.release_spi(bus),
            #[cfg(feature = "spi")]
            Resource::HardwareSpi(bus) => self.platform.release_hardware_spi(bus),
            #[cfg(feature = "can")]
            Resource::Can(can) => self.platform.release_can(can),
            #[cfg(feature = "analog")]
            Resource::Adc(pin) => self.platform.release_adc(pin),
            #[cfg(feature = "analog")]
            Resource::Pwm(pwm) => self.platform.release_pwm(pwm),
            #[cfg(feature = "analog-front")]
            Resource::Opamp(opamp) => self.platform.release_opamp(opamp),
            #[cfg(feature = "analog-front")]
            Resource::Comparator(comparator) => self.platform.release_comparator(comparator),
            #[cfg(feature = "analog-front")]
            Resource::TouchKey(key) => self.platform.release_touchkey(key),
            #[cfg(feature = "storage")]
            Resource::Storage => self.platform.storage_claimed = false,
            #[cfg(feature = "pioc-abi")]
            Resource::Pioc(pioc) => self.platform.release_pioc(pioc),
            // The functions stay enumerated and the sink keeps running.
            #[cfg(feature = "usb-hid-abi")]
            Resource::UsbHid => self.platform.hid_claimed = false,
            #[cfg(feature = "usb-midi-abi")]
            Resource::UsbMidi => self.platform.midi_claimed = false,
            #[cfg(feature = "pd-sink-abi")]
            Resource::UsbPd => self.platform.usbpd_claimed = false,
            Resource::Display(index) => self.platform.release_display(index),
            Resource::Touch(index) => self.platform.release_touch(index),
        }
        Ok(())
    }
    fn console(&mut self, handle: u32) -> Result<&mut Console, u32> {
        match self.handles.get(handle)? {
            Resource::Console(u) => Ok(u),
            _ => Err(WEIRD_INVALID_HANDLE),
        }
    }
    fn uart(&mut self, handle: u32) -> Result<&mut Console, u32> {
        match self.handles.get(handle)? {
            Resource::Uart(u) => Ok(u),
            _ => Err(WEIRD_INVALID_HANDLE),
        }
    }
    fn display(&mut self, handle: u32) -> Result<u32, u32> {
        match self.handles.get(handle)? {
            Resource::Display(index) => Ok(*index),
            _ => Err(WEIRD_INVALID_HANDLE),
        }
    }
    fn touch(&mut self, handle: u32) -> Result<u32, u32> {
        match self.handles.get(handle)? {
            Resource::Touch(index) => Ok(*index),
            _ => Err(WEIRD_INVALID_HANDLE),
        }
    }
}
// `installed` says whether `state` holds a value. Unlike `Option<State>`, an
// all-zero Global is valid, so it occupies .bss rather than flash-backed .data.
struct Global {
    busy: critical_section::Mutex<Cell<bool>>,
    installed: UnsafeCell<bool>,
    state: UnsafeCell<MaybeUninit<State>>,
}
// SAFETY: every access to state holds the nonblocking borrow guard. Critical
// sections serialize guard acquisition/release, including their memory effects.
// No reference escapes a call, and no peripheral uses caller storage asynchronously.
unsafe impl Sync for Global {}
static GLOBAL: Global = Global {
    busy: critical_section::Mutex::new(Cell::new(false)),
    installed: UnsafeCell::new(false),
    state: UnsafeCell::new(MaybeUninit::uninit()),
};
struct Guard;
// Every export takes the guard. Out-of-line acquire/release keep the two
// critical sections from being copied into each export (about 1.5 KiB on CH32).
impl Guard {
    #[inline(never)]
    fn acquire() -> Result<Self, u32> {
        // Keep interrupt masking to the flag update. Transfers and delays run
        // with the caller's interrupt state restored. This needs no memory AMO,
        // which is unavailable in the D121's uncached PSRAM mapping.
        if critical_section::with(|cs| GLOBAL.busy.borrow(cs).replace(true)) {
            Err(WEIRD_BUSY)
        } else {
            Ok(Self)
        }
    }
    fn state(&mut self) -> Option<&mut State> {
        // SAFETY: Guard is uniquely acquired above, and the reference cannot
        // outlive it. `installed` is set only after `state` was written.
        unsafe {
            if *GLOBAL.installed.get() {
                Some((*GLOBAL.state.get()).assume_init_mut())
            } else {
                None
            }
        }
    }
    fn install(&mut self, state: State) {
        // SAFETY: as above; called at most once, while `installed` is false.
        unsafe {
            (*GLOBAL.state.get()).write(state);
            *GLOBAL.installed.get() = true;
        }
    }
}
impl Drop for Guard {
    #[inline(never)]
    fn drop(&mut self) {
        critical_section::with(|cs| GLOBAL.busy.borrow(cs).set(false));
    }
}
fn with<T>(f: impl FnOnce(&mut State) -> Result<T, u32>) -> Result<T, u32> {
    f(Guard::acquire()?.state().ok_or(WEIRD_NOT_INITIALIZED)?)
}
fn result(value: Result<u32, u32>) -> WeirdResult {
    match value {
        Ok(value) => WeirdResult {
            status: WEIRD_OK,
            value,
        },
        Err(status) => WeirdResult { status, value: 0 },
    }
}

/// Install platform resources once, after HAL/board startup and before entering C.
/// Returns the unchanged resources if another platform is installed or a call is active.
/// Does not reset hardware or install a runtime, trap handler, executor or allocator.
#[allow(
    clippy::result_large_err,
    reason = "return owned hardware on failure without requiring a heap"
)]
pub fn install(platform: Platform) -> Result<(), Platform> {
    let Ok(mut guard) = Guard::acquire() else {
        return Err(platform);
    };
    if guard.state().is_some() {
        return Err(platform);
    }
    guard.install(State {
        platform,
        handles: Handles::new(),
    });
    Ok(())
}

/// Query the ABI revision; callable before platform installation.
#[unsafe(no_mangle)]
pub extern "C" fn weird_abi_version() -> u32 {
    WEIRD_ABI_VERSION
}

/// Close a device handle. Stale handles cannot access a reused slot.
/// GPIO becomes a floating input. Pending console bytes are not drained or cleared.
/// Display/touch hardware remains installed, including scanout buffer ownership.
#[unsafe(no_mangle)]
pub extern "C" fn weird_close(handle: u32) -> u32 {
    with(|s| s.release(handle)).err().unwrap_or(WEIRD_OK)
}

/// Release all foreign handles and invalidate them, retaining the platform.
/// Does not rerun startup, initialize PSRAM or drain/clear the console. The caller
/// must finish protocol traffic before a runtime soft reset. No caller buffers
/// are retained by these polling operations.
#[unsafe(no_mangle)]
pub extern "C" fn weird_release_all() -> u32 {
    with(|s| {
        let mut error = None;
        while let Some(h) = s.handles.first() {
            if let Err(status) = s.release(h) {
                error.get_or_insert(status);
            }
        }
        error.map_or(Ok(()), Err)
    })
    .err()
    .unwrap_or(WEIRD_OK)
}

#[cfg(all(test, feature = "host-test"))]
mod tests {
    use super::*;
    #[test]
    fn reentry_does_not_alias_or_wait() {
        {
            let _guard = Guard::acquire().unwrap();
            assert_eq!(weird_console_open().status, WEIRD_BUSY);
            assert_eq!(weird_gpio_read(0).status, WEIRD_BUSY);
            assert_eq!(weird_time_now().status, WEIRD_BUSY);
            assert_eq!(weird_release_all(), WEIRD_BUSY);
        }
        assert!(install(Platform::new()).is_ok());
        let a = weird_display_open(0).value;
        let b = weird_display_open(1).value;
        assert_ne!(a, b);
        assert_eq!(weird_display_open(0).status, WEIRD_BUSY);
        assert_eq!(weird_display_open(2).status, WEIRD_NOT_SUPPORTED);
        assert_eq!(weird_display_fill_rect(a, -1, -1, 2, 2, 0xf800), WEIRD_OK);
        with(|s| {
            assert_eq!(s.platform.pixels(0)[0], 0xf800);
            assert!(s.platform.pixels(0)[1..].iter().all(|p| *p == 0));
            assert!(s.platform.pixels(1).iter().all(|p| *p == 0));
            Ok(())
        })
        .unwrap();
        let t = weird_touch_open(1).value;
        let mut bytes = [0x34, 0x12, 0x78, 0x56];
        // SAFETY: live arrays are readable for their declared lengths.
        unsafe {
            assert_eq!(
                weird_display_blit_rgb565(a, -1, 0, 2, 1, 2, bytes.as_ptr(), 4),
                WEIRD_OK
            );
            assert_eq!(
                weird_display_blit_rgb565(t, 0, 0, 2, 1, 2, bytes.as_ptr(), 4),
                WEIRD_INVALID_HANDLE
            );
            assert_eq!(
                weird_display_blit_rgb565(a, 0, 0, 2, 1, 2, bytes.as_ptr(), 3),
                WEIRD_INVALID_ARGUMENT
            );
        }
        bytes.fill(0); // The display owns the copy, not this caller's storage.
        with(|s| {
            assert_eq!(s.platform.pixels(0)[0], 0x5678);
            Ok(())
        })
        .unwrap();
        assert_eq!(weird_display_info(t).status, WEIRD_INVALID_HANDLE);
        assert_eq!(weird_touch_poll(a).status, WEIRD_INVALID_HANDLE);
        assert_eq!(weird_close(a), WEIRD_OK);
        assert_eq!(weird_touch_poll(t).contacts[0].id, 1);
        let reopened = weird_display_open(0).value;
        assert_ne!(reopened, a);
        assert_eq!(weird_display_present(a), WEIRD_INVALID_HANDLE);
        assert_eq!(weird_display_present(b), WEIRD_OK);
        assert_eq!(weird_release_all(), WEIRD_OK);
        assert_eq!(weird_display_info(reopened).status, WEIRD_INVALID_HANDLE);
        assert_eq!(weird_touch_poll(t).status, WEIRD_INVALID_HANDLE);
        // Exhaustion must not claim an otherwise free device.
        for pin in 2..18 {
            assert_eq!(weird_gpio_open(pin, WEIRD_INPUT, 0).status, WEIRD_OK);
        }
        assert_eq!(weird_display_open(0).status, WEIRD_CAPACITY);
        assert_eq!(weird_release_all(), WEIRD_OK);
        assert_eq!(weird_display_open(0).status, WEIRD_OK);
        assert_eq!(weird_touch_open(1).status, WEIRD_OK);
        assert_eq!(weird_release_all(), WEIRD_OK);
        usb::tests::usb_functions_are_claimed_validated_and_released();
        can::tests::frames_are_checked_and_handles_are_exclusive();
        analog_front::tests::analog_front_handles_are_kind_checked();
    }
}
