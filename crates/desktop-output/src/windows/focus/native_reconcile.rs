use super::{Observation, Shared};

/// A notification HWND records an ordered boundary, but activation can finish
/// after that event. Reconcile only after retaining every original boundary.
#[derive(Default)]
pub(super) struct EventBatch {
    foreground: bool,
    last: Option<Observation>,
    target: Option<Observation>,
}
impl EventBatch {
    pub(super) fn observe(
        &mut self,
        shared: &Shared,
        observation: Observation,
        forced_loss: bool,
        foreground: bool,
    ) {
        self.foreground |= foreground;
        if foreground {
            self.target = Some(observation.clone());
        }
        self.last = Some(observation.clone());
        shared.observe(observation, forced_loss);
    }

    pub(super) fn cancel_completion(&mut self) {
        self.foreground = false;
        self.target = None;
    }

    pub(super) fn reconcile(
        &self,
        shared: &Shared,
        current: impl FnOnce() -> Observation,
    ) -> Option<(Observation, Observation)> {
        if !self.foreground {
            return None;
        }
        let current = current();
        // Repeating an ineligible event deliberately records another boundary;
        // a reconciliation of that same state must not invent another event.
        if self
            .last
            .as_ref()
            .is_none_or(|last| last.foreground != current.foreground || last.error != current.error)
        {
            shared.observe(current.clone(), false);
        }
        Some((self.target.clone().expect("foreground target"), current))
    }
}

#[cfg(test)]
#[path = "native_reconcile_tests.rs"]
mod tests;
