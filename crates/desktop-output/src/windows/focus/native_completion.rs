use super::Observation;
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(5);
const INITIAL_DELAY: u32 = 25;
const MAX_DELAY: u32 = 400;

fn same(a: &Observation, b: &Observation) -> bool {
    a.foreground == b.foreground && a.error == b.error
}
struct Pending {
    generation: usize,
    target: Observation,
    last: Observation,
    deadline: Instant,
    delay: u32,
}
/// A foreground notification can precede completion of cross-thread activation.
/// Only a mismatching event starts this bounded, backing-off completion window.
#[derive(Default)]
pub(super) struct Completion {
    generation: usize,
    pending: Option<Pending>,
}
pub(super) struct Sample {
    pub observation: Option<Observation>,
    pub next: Option<(usize, u32)>,
}
impl Completion {
    pub(super) fn cancel(&mut self) -> Option<usize> {
        self.pending.take().map(|pending| pending.generation)
    }
    pub(super) fn accepts(&self, generation: usize) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.generation == generation)
    }
    pub(super) fn begin(
        &mut self,
        target: Observation,
        current: Observation,
        now: Instant,
    ) -> Result<Option<(usize, u32)>, String> {
        self.pending = None;
        if same(&target, &current) {
            return Ok(None);
        }
        self.generation = self
            .generation
            .checked_add(1)
            .ok_or("Desktop completion generation exhausted.")?;
        self.pending = Some(Pending {
            generation: self.generation,
            target,
            last: current,
            deadline: now + WINDOW,
            delay: INITIAL_DELAY,
        });
        Ok(Some((self.generation, INITIAL_DELAY)))
    }
    pub(super) fn sample(
        &mut self,
        generation: usize,
        current: Observation,
        now: Instant,
    ) -> Option<Sample> {
        let pending = self
            .pending
            .as_mut()
            .filter(|pending| pending.generation == generation)?;
        let observation = (!same(&pending.last, &current)).then(|| current.clone());
        pending.last = current.clone();
        let next = if same(&pending.target, &current) || now >= pending.deadline {
            None
        } else {
            pending.delay = (pending.delay * 2).min(MAX_DELAY);
            Some((
                generation,
                pending
                    .delay
                    .min(pending.deadline.saturating_duration_since(now).as_millis() as u32)
                    .max(1),
            ))
        };
        if next.is_none() {
            self.pending = None;
        }
        Some(Sample { observation, next })
    }
}

#[cfg(test)]
#[path = "native_completion_tests.rs"]
mod tests;
