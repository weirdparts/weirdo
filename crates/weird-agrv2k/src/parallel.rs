//! Scoped threads, or the same work in place in a browser build, which has none.

use std::thread::{Scope, ScopedJoinHandle};

pub enum Job<'scope, T> {
    Running(ScopedJoinHandle<'scope, T>),
    Done(T),
}

impl<T> Job<'_, T> {
    pub fn join(self) -> std::thread::Result<T> {
        match self {
            Job::Running(handle) => handle.join(),
            Job::Done(value) => Ok(value),
        }
    }
}

pub fn spawn<'scope, T: Send + 'scope>(
    scope: &'scope Scope<'scope, '_>,
    work: impl FnOnce() -> T + Send + 'scope,
) -> Job<'scope, T> {
    if cfg!(target_family = "wasm") {
        Job::Done(work())
    } else {
        Job::Running(scope.spawn(work))
    }
}
