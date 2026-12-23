// Buffer ownership bookkeeping shared by polled and async D121 scanout.
// Hardware must report a completed shadow-register latch, then a NEW frame
// boundary. An event observed alongside the latch cannot retire the old front.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Phase {
    Idle,
    Latch,
    Retire,
    Fault,
}

pub(crate) struct FlipState {
    front: usize,
    phase: Phase,
}

impl FlipState {
    pub(crate) const fn new() -> Self {
        Self {
            front: 0,
            phase: Phase::Idle,
        }
    }
    pub(crate) fn writable(&self) -> Option<usize> {
        (self.phase == Phase::Idle).then_some(1 - self.front)
    }
    pub(crate) fn submit(&mut self) -> Option<usize> {
        let next = self.writable()?;
        self.phase = Phase::Latch;
        Some(next)
    }
    pub(crate) fn phase(&self) -> Phase {
        self.phase
    }
    pub(crate) fn observe(&mut self, latched: bool, boundary: bool, fault: bool) {
        if fault {
            self.phase = Phase::Fault;
            return;
        }
        match self.phase {
            Phase::Latch if latched => self.phase = Phase::Retire,
            Phase::Retire if boundary => {
                self.front = 1 - self.front;
                self.phase = Phase::Idle;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_boundary_cannot_retire_a_new_submission() {
        let mut state = FlipState::new();
        assert_eq!(state.submit(), Some(1));
        state.observe(false, true, false);
        assert_eq!(state.writable(), None);
        state.observe(true, true, false);
        assert_eq!(state.phase(), Phase::Retire);
        assert_eq!(state.writable(), None);
        state.observe(true, false, false);
        assert_eq!(state.writable(), None);
        state.observe(true, true, false);
        assert_eq!(state.writable(), Some(0));
    }

    #[test]
    fn cancellation_does_not_release_either_buffer() {
        let mut state = FlipState::new();
        for next in (0..1000).map(|i| 1 - i % 2) {
            assert_eq!(state.submit(), Some(next));
            // A cancelled wait changes no driver state. Resubmission is busy.
            assert_eq!(state.submit(), None);
            for _ in 0..4 {
                state.observe(false, false, false);
                assert_eq!(state.writable(), None);
            }
            state.observe(true, false, false);
            assert_eq!(state.submit(), None);
            state.observe(true, true, false);
            assert_eq!(state.writable(), Some(1 - next));
        }
    }

    #[test]
    fn fault_keeps_all_buffers_owned_even_after_more_interrupts() {
        for when in 0..3 {
            let mut state = FlipState::new();
            if when > 0 {
                state.submit();
            }
            if when > 1 {
                state.observe(true, false, false);
            }
            state.observe(true, true, true);
            for _ in 0..4 {
                state.observe(true, true, false);
            }
            assert_eq!(state.phase(), Phase::Fault);
            assert_eq!(state.submit(), None);
            assert_eq!(state.writable(), None);
        }
    }
}
