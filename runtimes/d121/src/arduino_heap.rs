//! C allocation adapter over rust-embedded's first-fit allocator. The fixed
//! arena is BSS, so the checked image reserves it before display memory adoption.
//! Symbols are prefixed to avoid replacing the host libc during conformance tests.
use core::{
    alloc::{GlobalAlloc, Layout},
    cell::Cell,
    mem::MaybeUninit,
    ptr,
};
use embedded_alloc::LlffHeap;

const ALIGN: usize = 16;
const HEADER: usize = ALIGN;
const SIZE: usize = crate::ARDUINO_HEAP_SIZE;
#[repr(C, align(16))]
struct Arena([MaybeUninit<u8>; SIZE]);
static mut ARENA: Arena = Arena([MaybeUninit::uninit(); SIZE]);
static HEAP: LlffHeap = LlffHeap::empty();
static INITIALIZED: critical_section::Mutex<Cell<bool>> =
    critical_section::Mutex::new(Cell::new(false));
fn initialize() {
    critical_section::with(|cs| {
        if !INITIALIZED.borrow(cs).replace(true) {
            // SAFETY: one initialization, exclusive static arena for this heap.
            unsafe {
                HEAP.init((&raw mut ARENA) as usize, SIZE);
            }
        }
    });
}
fn layout(size: usize) -> Option<Layout> {
    Layout::from_size_align(size.max(1).checked_add(HEADER)?, ALIGN).ok()
}
#[unsafe(no_mangle)]
pub extern "C" fn weird_arduino_malloc(size: usize) -> *mut u8 {
    let Some(layout) = layout(size) else {
        return ptr::null_mut();
    };
    initialize();
    // SAFETY: valid nonzero layout. Null is preserved on allocation failure.
    unsafe {
        let block = HEAP.alloc(layout);
        if block.is_null() {
            return block;
        }
        block.cast::<usize>().write(layout.size());
        block.add(HEADER)
    }
}
/// # Safety
/// Pointer must be null or a live allocation from this allocator, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_arduino_free(data: *mut u8) {
    if !data.is_null() {
        // SAFETY: caller supplies a live block; its stored size is allocator-owned.
        unsafe {
            let block = data.sub(HEADER);
            let size = block.cast::<usize>().read();
            HEAP.dealloc(block, Layout::from_size_align_unchecked(size, ALIGN));
        }
    }
}
/// # Safety
/// Pointer must be null or a live uniquely accessible allocation from this heap.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_arduino_realloc(data: *mut u8, size: usize) -> *mut u8 {
    if data.is_null() {
        return weird_arduino_malloc(size);
    }
    if size == 0 {
        // SAFETY: forwarded caller contract.
        unsafe {
            weird_arduino_free(data);
        }
        return ptr::null_mut();
    }
    let Some(new_layout) = layout(size) else {
        return ptr::null_mut();
    };
    // SAFETY: the caller owns the original block. GlobalAlloc::realloc preserves
    // it on failure; both the old and new layouts include the same header.
    unsafe {
        let block = data.sub(HEADER);
        let old_size = block.cast::<usize>().read();
        let resized = HEAP.realloc(
            block,
            Layout::from_size_align_unchecked(old_size, ALIGN),
            new_layout.size(),
        );
        if resized.is_null() {
            return resized;
        }
        resized.cast::<usize>().write(new_layout.size());
        resized.add(HEADER)
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn weird_arduino_calloc(count: usize, size: usize) -> *mut u8 {
    let Some(total) = count.checked_mul(size) else {
        return ptr::null_mut();
    };
    let data = weird_arduino_malloc(total);
    if !data.is_null() {
        // SAFETY: fresh allocation covers total writable bytes.
        unsafe {
            data.write_bytes(0, total);
        }
    }
    data
}

/// # Safety
/// `out` must be writable for the formatted value and its NUL terminator, as
/// required by Arduino's dtostrf. No pointer is retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_arduino_dtostrf(
    value: f64,
    width: i8,
    precision: u8,
    out: *mut u8,
) -> *mut u8 {
    use core::fmt::Write;
    struct Output(*mut u8);
    impl Write for Output {
        fn write_str(&mut self, text: &str) -> core::fmt::Result {
            // SAFETY: dtostrf's caller provides capacity for its requested format.
            unsafe {
                ptr::copy_nonoverlapping(text.as_ptr(), self.0, text.len());
                self.0 = self.0.add(text.len());
            }
            Ok(())
        }
    }
    let mut output = Output(out);
    let precision = usize::from(precision);
    let width_abs = usize::from(width.unsigned_abs());
    if width < 0 {
        let _ = write!(output, "{value:<width_abs$.precision$}");
    } else {
        let _ = write!(output, "{value:>width_abs$.precision$}");
    }
    // SAFETY: the caller also reserves the terminating byte.
    unsafe {
        output.0.write(0);
    }
    out
}
