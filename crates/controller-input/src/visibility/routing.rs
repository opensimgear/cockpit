use super::Service;
use osg_streams::NativeWake;
use std::sync::Arc;

impl crate::ControllerService {
    /// Register a scoped waiter before starting profile visibility.
    pub fn watch_visibility_activation(&self, wake: &Arc<NativeWake>) {
        self.visibility.watch_activation(wake);
    }

    /// Register the profile scheduler independently of inventory observers.
    pub fn watch_visibility_routing(&self, wake: &Arc<NativeWake>) {
        self.visibility.watch_routing(wake);
    }
}

impl Service {
    pub(super) fn watch_activation(&self, wake: &Arc<NativeWake>) {
        self.worker.lock().unwrap_or_else(std::sync::PoisonError::into_inner).activation = Arc::downgrade(wake);
        self.suppression.watch_activation(wake);
    }

    pub(super) fn watch_routing(&self, wake: &Arc<NativeWake>) {
        let mut worker = self.worker.lock().unwrap_or_else(|error| error.into_inner());
        worker.routing = Arc::downgrade(wake);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suppression_updates_wake_only_the_current_activation_listener() {
        let controller = crate::ControllerService::new(None, false);
        let routing = Arc::new(NativeWake::default());
        controller.watch_visibility_routing(&routing);
        let previous = Arc::new(NativeWake::default());
        controller.watch_visibility_activation(&previous);
        let activation = Arc::new(NativeWake::default());
        controller.watch_visibility_activation(&activation);
        let before = (activation.observed(), previous.observed(), routing.observed());

        controller.visibility.suppression.update("active", "");

        assert!(activation.observed() > before.0);
        assert_eq!(previous.observed(), before.1);
        assert_eq!(routing.observed(), before.2);
    }
}
