//! Private, native-only reset/discard capabilities bound to one worker and claim.
use super::*;

const CHANGED: &str = "The USB configuration or writer claim changed; prepare a fresh approval.";
type Admission = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

#[derive(Clone)]
pub(crate) struct UsbConfigurationApproval {
    key: String,
    route: UsbRouteToken,
    requester: String,
    reset: bool,
    instance: uuid::Uuid,
    claim: uuid::Uuid,
    active: Value,
    draft: Value,
}
impl UsbConfigurationApproval {
    pub(crate) fn key(&self) -> &str {
        &self.key
    }
    pub(crate) fn route(&self) -> &UsbRouteToken {
        &self.route
    }
    pub(crate) fn requester(&self) -> &str {
        &self.requester
    }
    pub(crate) fn reset(&self) -> bool {
        self.reset
    }
}
impl Worker {
    fn configuration_observation(
        &mut self,
        route: &UsbRouteToken,
        requester: &str,
    ) -> Result<(uuid::Uuid, Value, Value), String> {
        self.guard(route)?;
        self.writer(route, requester)?;
        self.status()?;
        let active = self.config_command("get_active")?;
        let draft = self.config_command("get")?;
        self.guard(route)?;
        let owner = self.writer(route, requester)?;
        let writer = self.writer.as_ref().ok_or(CHANGED)?;
        if active["view"] != "active"
            || active["valid"] != true
            || draft["view"] != "draft"
            || draft["owner"] != json!(owner)
            || draft["claimExpiresMs"].as_u64().is_none_or(|ttl| ttl == 0)
            || active["revision"] != draft["revision"]
            || draft["revision"] != json!(writer.revision)
        {
            return Err(CHANGED.into());
        }
        Ok((writer.claim, active, draft))
    }
    pub(super) fn prepare_configuration(
        &mut self,
        key: String,
        route: UsbRouteToken,
        requester: String,
        reset: bool,
    ) -> Result<UsbConfigurationApproval, String> {
        let (claim, active, draft) = self.configuration_observation(&route, &requester)?;
        Ok(UsbConfigurationApproval {
            key,
            route,
            requester,
            reset,
            instance: self.instance,
            claim,
            active,
            draft,
        })
    }
    pub(super) fn apply_configuration(
        &mut self,
        plan: &UsbConfigurationApproval,
        admit: Admission,
    ) -> Result<(), String> {
        if plan.instance != self.instance {
            return Err(CHANGED.into());
        }
        let (claim, active, draft) = self
            .configuration_observation(&plan.route, &plan.requester)
            .map_err(|error| format!("{CHANGED} {error}"))?;
        if claim != plan.claim || active != plan.active || draft != plan.draft {
            return Err(CHANGED.into());
        }
        self.guard(&plan.route)?;
        let owner = self.writer(&plan.route, &plan.requester)?;
        let attempted = std::cell::Cell::new(false);
        let admission = || {
            admit()?;
            attempted.set(true);
            Ok(())
        };
        let verb = if plan.reset { "reset" } else { "discard" };
        // The common configuration command calls admission after its metadata
        // and writer checks, directly before handing the guarded write to I/O.
        self.config_command_admitted(&format!("{verb} {owner}"), Some(&admission))
            .map(|_| ())
            .map_err(|error| {
                if attempted.get() && !error.starts_with("The USB module rejected configuration:") {
                    format!("{USB_CONFIGURATION_OUTCOME_UNCERTAIN} {error}")
                } else {
                    error
                }
            })
    }
}
impl ModuleUsbService {
    pub(crate) fn prepare_configuration_approval(
        &self,
        key: &str,
        route: UsbRouteToken,
        requester: &str,
        reset: bool,
    ) -> Result<UsbConfigurationApproval, String> {
        let (reply, receiver) = mpsc::channel();
        self.send_configuration(Message::PrepareConfiguration(
            key.into(),
            route,
            requester.into(),
            reset,
            reply,
        ))?;
        receiver.recv().map_err(|_| CLOSED.to_owned())?
    }
    pub(crate) fn apply_configuration_approval(
        &self,
        plan: &UsbConfigurationApproval,
        admit: Admission,
    ) -> Result<UsbSnapshot, String> {
        let (reply, receiver) = mpsc::channel();
        self.send_configuration(Message::ApplyConfiguration(plan.clone(), admit, reply))?;
        receiver.recv().map_err(|_| CLOSED.to_owned())?
    }
    fn send_configuration(&self, message: Message) -> Result<(), String> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CLOSED.into());
        }
        self.sender.try_send(message).map_err(|error| match error {
            mpsc::TrySendError::Full(_) => {
                "The USB module is busy; wait for the current request.".to_owned()
            }
            mpsc::TrySendError::Disconnected(_) => CLOSED.to_owned(),
        })?;
        self.wake.notify();
        Ok(())
    }
}
