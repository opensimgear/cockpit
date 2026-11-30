//! Approval evidence stays inside the serial owner; callers cannot construct or edit it.
use super::*;

pub(crate) const CAN_CONFIGURATION_OUTCOME_UNCERTAIN: &str =
    "The CAN configuration command outcome is uncertain.";
const CHANGED: &str =
    "CAN configuration approval evidence changed. Read the module and request a fresh approval.";
const REVISION_REQUIRED: &str = "Protected CAN configuration requires firmware with a configuration revision and if_revision support.";
type Admission = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;
fn same_evidence(left: &(Value, Arc<()>), right: &(Value, Arc<()>)) -> bool {
    left.0 == right.0 && Arc::ptr_eq(&left.1, &right.1)
}

#[derive(Clone, Debug)]
pub(crate) struct CanConfigurationApproval {
    incarnation: Arc<AtomicBool>,
    module: String,
    requester: String,
    reset: bool,
    revision: u64,
    route: Value,
    claim: Arc<()>,
    active: Value,
    draft: Value,
}
impl CanConfigurationApproval {
    pub(crate) fn module_id(&self) -> &str {
        &self.module
    }
    pub(crate) fn requester(&self) -> &str {
        &self.requester
    }
    pub(crate) fn reset(&self) -> bool {
        self.reset
    }
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }
}

impl Gateway {
    fn approval_route(&self, module: &str, requester: &str) -> Result<(Value, Arc<()>), String> {
        let claim = self
            .claims
            .get(module)
            .filter(|claim| {
                claim.client == requester
                    && claim.boot.is_some()
                    && claim.seen.elapsed() < self.timing.claim_timeout
            })
            .ok_or(CHANGED)?;
        let route = action_route(&self.state, module).ok_or(CHANGED)?;
        let target = self.state["modules"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|target| target["id"] == module)
            .ok_or(CHANGED)?;
        let board = self.board.as_ref().ok_or(CHANGED)?;
        if self.connection.is_none()
            || self.state["connected"] != true
            || target["node"].as_u64() != Some(claim.node)
            || target["lease"].as_u64() != Some(claim.lease)
            || target["boot"].as_u64() != claim.boot
            || target["directUsb"].as_bool() != Some(claim.direct_usb)
        {
            return Err(CHANGED.into());
        }
        Ok((
            json!([
                board.uid,
                board.info.path,
                route,
                target["sourceNode"],
                target["configurationGeneration"],
                target["directUsb"]
            ]),
            claim.incarnation.clone(),
        ))
    }
    pub(super) fn configuration_approval(
        &mut self,
        module: &str,
        requester: &str,
        reset: bool,
    ) -> Result<CanConfigurationApproval, String> {
        if self.role != Role::Can
            || !hex_identity(module, 32)
            || !crate::protocol::identifier(requester, 16, 80)
        {
            return Err("Invalid CAN configuration approval target or requester.".into());
        }
        self.expire_claims(None);
        let original = self.approval_route(module, requester)?;
        // No automatic route recovery or writer reacquisition is allowed here.
        self.exchange("snapshot", self.timing.command)?;
        if !same_evidence(&self.approval_route(module, requester)?, &original) {
            return Err(CHANGED.into());
        }
        self.config_command(module, "get_active")?;
        let active = self.configs.get(module).cloned().ok_or(CHANGED)?;
        if !same_evidence(&self.approval_route(module, requester)?, &original) {
            return Err(CHANGED.into());
        }
        self.config_command(module, "get")?;
        let draft = self.configs.get(module).cloned().ok_or(CHANGED)?;
        if !same_evidence(&self.approval_route(module, requester)?, &original) {
            return Err(CHANGED.into());
        }
        let revision = draft["revision"]
            .as_u64()
            .filter(|n| *n > 0 && *n <= u32::MAX as u64)
            .ok_or(REVISION_REQUIRED)?;
        if active["revision"].as_u64() != Some(revision) {
            return Err(CHANGED.into());
        }
        if draft["owner"].as_u64() != Some(u64::from(crate::runtime::owner(requester)))
            || draft["pendingApply"] != false
            || active["pendingApply"] != false
        {
            return Err(CHANGED.into());
        }
        Ok(CanConfigurationApproval {
            incarnation: self.cancel.clone(),
            module: module.into(),
            requester: requester.into(),
            reset,
            revision,
            route: original.0,
            claim: original.1,
            active,
            draft,
        })
    }
    pub(super) fn apply_configuration_approval(
        &mut self,
        plan: &CanConfigurationApproval,
        admit: Admission,
    ) -> Result<Value, String> {
        if !Arc::ptr_eq(&self.cancel, &plan.incarnation) {
            return Err(CHANGED.into());
        }
        let current = self.configuration_approval(&plan.module, &plan.requester, plan.reset)?;
        if current.route != plan.route
            || !Arc::ptr_eq(&current.claim, &plan.claim)
            || current.revision != plan.revision
            || current.active != plan.active
            || current.draft != plan.draft
        {
            return Err(CHANGED.into());
        }
        // Admission belongs at the physical owner, after every fresh read and
        // immediately before the single guarded destructive request.
        admit()?;
        let verb = if plan.reset { "reset" } else { "discard" };
        let result = self.config_command(
            &plan.module,
            &format!(
                "if_revision {} {verb} {}",
                plan.revision,
                crate::runtime::owner(&plan.requester)
            ),
        );
        if let Err(error) = result {
            // A malformed child acknowledgement is gateway-generated after
            // forwarding; CDC can remain open even if the device committed.
            if self.connection.is_none()
                || error == CONFIG_ROUTE_CHANGED
                || error == CONFIG_UNKNOWN
                || error == "CAN gateway rejected the request: invalid_module_response"
                || error == "CAN gateway rejected the request: response_overflow"
            {
                return Err(format!("{CAN_CONFIGURATION_OUTCOME_UNCERTAIN} {error} Read the module before another approval."));
            }
            return Err(error);
        }
        let confirmed = self
            .configs
            .get(&plan.module)
            .is_some_and(|value| value["revision"].as_u64() == plan.revision.checked_add(1));
        if !confirmed
            || self
                .approval_route(&plan.module, &plan.requester)
                .ok()
                .is_none_or(|(route, seen)| route != plan.route || !Arc::ptr_eq(&seen, &plan.claim))
        {
            return Err(format!("{CAN_CONFIGURATION_OUTCOME_UNCERTAIN} Read the module to confirm its draft and applied settings."));
        }
        Ok(self.decorated(Some(&plan.requester)))
    }
}

impl Stm32Service {
    pub(crate) fn prepare_configuration_approval(
        &self,
        module: &str,
        requester: &str,
        reset: bool,
    ) -> Result<CanConfigurationApproval, String> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CLOSED.into());
        }
        let (sender, receiver) = mpsc::channel();
        self.sender
            .try_send(Message::PrepareConfiguration(
                module.into(),
                requester.into(),
                reset,
                sender,
            ))
            .map_err(|error| {
                match error {
                    mpsc::TrySendError::Full(_) => {
                        "CAN gateway is busy; wait for the current request."
                    }
                    mpsc::TrySendError::Disconnected(_) => CLOSED,
                }
                .to_owned()
            })?;
        receiver.recv().map_err(|_| CLOSED.to_owned())?
    }
    pub(crate) fn apply_configuration_approval(
        &self,
        plan: &CanConfigurationApproval,
        admit: Admission,
    ) -> Result<Value, String> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CLOSED.into());
        }
        if !Arc::ptr_eq(&self.closed, &plan.incarnation) {
            return Err(CHANGED.into());
        }
        let (sender, receiver) = mpsc::channel();
        self.sender
            .try_send(Message::ApplyConfiguration(plan.clone(), admit, sender))
            .map_err(|error| {
                match error {
                    mpsc::TrySendError::Full(_) => {
                        "CAN gateway is busy; wait for the current request."
                    }
                    mpsc::TrySendError::Disconnected(_) => CLOSED,
                }
                .to_owned()
            })?;
        receiver.recv().map_err(|_|format!("{CAN_CONFIGURATION_OUTCOME_UNCERTAIN} Read the module to confirm its draft and applied settings."))?
    }
}
