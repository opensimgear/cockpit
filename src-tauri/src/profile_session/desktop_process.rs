//! A selected game's first bound process belongs to one ProfileSession run.
//! An external restart must not inherit that run's desktop input authority.
use osg_desktop_output::{ProcessIdentity, Scope};

#[derive(Clone, Default)]
pub(super) enum ProcessPin {
    #[default]
    Unbound,
    Bound(ProcessIdentity),
    Retired,
}

impl ProcessPin {
    /// Record only a scope that the desktop adapter successfully bound.
    pub(super) fn bound(&mut self, scope: Option<&Scope>) {
        if let (Self::Unbound, Some(Scope::Application { identity })) = (&self, scope) {
            *self = Self::Bound(identity.clone());
        }
    }

    /// A positive absence or replacement retires authority for this run. An
    /// unavailable observation is handled separately by withdrawing its scope,
    /// so transient observer gaps can recover the same exact process.
    pub(super) fn observed(&mut self, process: Option<ProcessIdentity>) -> Option<Scope> {
        match (&self, process.as_ref()) {
            (Self::Retired, _) => return None,
            (Self::Bound(bound), observed) if observed != Some(bound) => {
                *self = Self::Retired;
                return None;
            }
            _ => {}
        }
        process.map(|identity| Scope::Application { identity })
    }
}

#[cfg(test)]
#[path = "desktop_process_tests.rs"]
mod tests;
