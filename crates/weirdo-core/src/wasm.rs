//! Synchronous JSON messages. Rust owns both buffers. The caller copies the
//! result before requesting another command, and never passes a pointer back.
use std::cell::RefCell;

thread_local! {
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
pub extern "C" fn input(size: usize) -> *mut u8 {
    if size > 16 * 1024 * 1024 {
        return std::ptr::null_mut();
    }
    INPUT.with_borrow_mut(|bytes| {
        bytes.resize(size, 0);
        bytes.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn execute() -> usize {
    let reply = INPUT
        .with_borrow(|bytes| super::browser::execute(bytes))
        .unwrap_or_else(|error| serde_json::json!({"error":format!("{error:#}")}));
    OUTPUT.with_borrow_mut(|out| {
        *out = reply.to_string().into_bytes();
        out.len()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn output() -> *const u8 {
    OUTPUT.with_borrow(|bytes| bytes.as_ptr())
}
