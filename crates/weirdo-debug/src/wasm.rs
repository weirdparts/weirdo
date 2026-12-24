//! The IDE's side of [`Session`]. Rust owns both buffers. The caller copies an
//! answer before it asks the next question.
use crate::{Program, Session};
use std::cell::RefCell;

thread_local! {
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

fn reply(result: anyhow::Result<serde_json::Value>) -> usize {
    let reply = result.unwrap_or_else(|e| serde_json::json!({ "error": format!("{e:#}") }));
    OUTPUT.with_borrow_mut(|out| {
        *out = reply.to_string().into_bytes();
        out.len()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn input(size: usize) -> *mut u8 {
    INPUT.with_borrow_mut(|bytes| {
        *bytes = vec![0; size];
        bytes.as_mut_ptr()
    })
}

/// Read the ELF file in the input.
#[unsafe(no_mangle)]
pub extern "C" fn load() -> usize {
    reply(INPUT.with_borrow(|elf| {
        let session = Session::new(Program::load(elf)?);
        SESSION.set(Some(session));
        Ok(serde_json::json!({}))
    }))
}

/// Answer the question in the input.
#[unsafe(no_mangle)]
pub extern "C" fn ask() -> usize {
    reply(INPUT.with_borrow(|request| {
        SESSION.with_borrow_mut(|session| match session {
            Some(session) => session.ask(request),
            None => anyhow::bail!("No program is loaded"),
        })
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn output() -> *const u8 {
    OUTPUT.with_borrow(|bytes| bytes.as_ptr())
}
