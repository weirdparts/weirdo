//! Reads a program's debug information for the IDE's debugger: which addresses
//! a line has, where a stopped program is, what its variables hold and how to
//! step from there. The IDE runs this as WebAssembly in the browser and in the
//! desktop app, and talks to the board itself.
//!
//! The registers and memory of the board come in through [`Session`]. A
//! question that needs memory it doesn't have yet says so in `want`.

mod frames;
mod program;
mod session;
mod steps;
#[cfg(test)]
mod tests;
mod values;
#[cfg(target_arch = "wasm32")]
mod wasm;

pub use program::Program;
pub use session::Session;
