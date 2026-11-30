use super::*;

const STALE: &str = "The selected USB device changed. Select the companion again.";
/// Renewable caller authority, sampled again at each destructive serial boundary.
pub type FlashAuthorization =
    Arc<dyn Fn(&mut dyn FnMut() -> Result<(), String>) -> Result<(), String> + Send + Sync>;

/// Exact native selection evidence. Only this Manager can construct it.
#[derive(Clone, Debug)]
pub struct FlashApprovalEvidence {
    candidate: Value,
    owner: Option<String>,
    incarnation: u64,
    scope: Arc<AtomicU64>,
}
impl FlashApprovalEvidence {
    pub fn summary(&self) -> Value {
        self.candidate.clone()
    }
    pub fn port(&self) -> &str {
        self.candidate["port"].as_str().unwrap_or("")
    }
}

#[derive(Clone)]
pub(crate) struct FlashBoundary {
    evidence: FlashApprovalEvidence,
    candidates: Arc<Mutex<Vec<Value>>>,
    owner: Arc<Mutex<Option<String>>>,
    operation: Arc<Mutex<()>>,
    authorize: FlashAuthorization,
}
impl FlashBoundary {
    pub(crate) fn usb_identity(&self) -> (u16, u16, Option<String>) {
        let row = &self.evidence.candidate;
        (
            row["vid"].as_u64().unwrap_or(0) as u16,
            row["pid"].as_u64().unwrap_or(0) as u16,
            row["serial"].as_str().map(str::to_owned),
        )
    }
    /// Hold the serial operation fence through the effect it authorizes.
    pub(crate) fn run<T>(&self, effect: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        self.run_with_enumeration(ports, effect)
    }
    pub(super) fn run_with_enumeration<T>(
        &self,
        enumerate: impl FnOnce() -> Result<Value, String>,
        effect: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let _operation = self.operation.lock().unwrap_or_else(|p| p.into_inner());
        self.check_with_rows(&enumerate()?)?;
        self.authorized(effect)
    }
    pub(super) fn authorized<T>(
        &self,
        effect: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let mut effect = Some(effect);
        let mut output = None;
        (self.authorize)(&mut || {
            let effect = effect.take().ok_or("Serial effect was already admitted.")?;
            output = Some(effect()?);
            Ok(())
        })?;
        output.ok_or_else(|| "Serial effect was not admitted.".into())
    }
    pub(super) fn check_with_rows(&self, rows: &Value) -> Result<(), String> {
        validate(
            &self.evidence,
            &self.evidence.scope,
            &self.candidates,
            &self.owner,
            rows,
        )
    }
}
fn validate(
    evidence: &FlashApprovalEvidence,
    scope: &Arc<AtomicU64>,
    candidates: &Mutex<Vec<Value>>,
    owner: &Mutex<Option<String>>,
    rows: &Value,
) -> Result<(), String> {
    if !Arc::ptr_eq(scope, &evidence.scope)
        || scope.load(Ordering::SeqCst) != evidence.incarnation
        || *owner.lock().unwrap_or_else(|p| p.into_inner()) != evidence.owner
        || !candidates
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .any(|row| same_usb_candidate(row, &evidence.candidate))
        || !rows.as_array().is_some_and(|rows| {
            rows.iter()
                .any(|row| same_usb_candidate(row, &evidence.candidate))
        })
    {
        return Err(STALE.into());
    }
    Ok(())
}
impl Manager {
    /// Catalogue polling during an install must never open the bootloader UART.
    pub(super) fn refresh_install_candidates(
        &self,
        rows: &Value,
        selected: Option<&str>,
    ) -> Vec<Value> {
        let cached = self
            .flash_candidates
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let same_owner = self
            .flash_owner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_deref()
            == selected;
        let candidates = rows
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| {
                same_owner
                    && cached
                        .iter()
                        .any(|candidate| same_usb_candidate(candidate, row))
            })
            .cloned()
            .collect::<Vec<_>>();
        self.cache_flash_candidates(&candidates, selected);
        candidates
    }
    pub(super) fn cache_flash_candidates(&self, rows: &[Value], selected: Option<&str>) {
        let mut cached = self
            .flash_candidates
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let mut owner = self.flash_owner.lock().unwrap_or_else(|p| p.into_inner());
        if owner.as_deref() != selected
            || cached.len() != rows.len()
            || cached
                .iter()
                .any(|cached| !rows.iter().any(|row| same_usb_candidate(cached, row)))
        {
            self.flash_incarnation.fetch_add(1, Ordering::SeqCst);
        }
        *cached = rows.to_vec();
        *owner = selected.map(str::to_owned);
    }
    /// Reads the exact cached selection and current enumeration; never opens the UART.
    pub fn prepare_flash_approval(
        &self,
        port: &str,
        owner: Option<&str>,
    ) -> Result<FlashApprovalEvidence, String> {
        let _operation = self.operation.lock().unwrap_or_else(|p| p.into_inner());
        self.prepare_flash_approval_with_rows(port, owner, &ports()?)
    }
    pub(super) fn prepare_flash_approval_with_rows(
        &self,
        port: &str,
        owner: Option<&str>,
        rows: &Value,
    ) -> Result<FlashApprovalEvidence, String> {
        if self.flash_state.lock().unwrap_or_else(|p| p.into_inner())["flashing"] == true {
            return Err("Firmware installation is already running.".into());
        }
        if owner.is_none()
            && self
                .statuses()
                .iter()
                .any(|row| row["port"] == port && row["connected"] == true)
        {
            return Err("Disconnect the selected USB device before firmware installation.".into());
        }
        let candidate = self
            .flash_candidates
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .find(|row| row["port"] == port)
            .cloned()
            .ok_or(STALE)?;
        // A port name or VID/PID alone cannot identify a replacement board.
        if !candidate["serial"]
            .as_str()
            .is_some_and(|serial| !serial.trim().is_empty())
        {
            return Err(
                "Exact USB identity is unavailable. Use the desktop firmware installer.".into(),
            );
        }
        let evidence = FlashApprovalEvidence {
            candidate,
            owner: owner.map(str::to_owned),
            incarnation: self.flash_incarnation.load(Ordering::SeqCst),
            scope: self.flash_incarnation.clone(),
        };
        self.validate_flash_approval_with_rows(&evidence, rows)?;
        Ok(evidence)
    }
    pub(super) fn validate_flash_approval_with_rows(
        &self,
        evidence: &FlashApprovalEvidence,
        rows: &Value,
    ) -> Result<(), String> {
        if self.statuses().iter().any(|row| {
            row["port"] == evidence.port()
                && row["connected"] == true
                && (evidence.owner.is_none()
                    || row["device"]["companionId"].as_str() != evidence.owner.as_deref())
        }) {
            return Err(STALE.into());
        }
        validate(
            evidence,
            &self.flash_incarnation,
            &self.flash_candidates,
            &self.flash_owner,
            rows,
        )
    }
    pub(super) fn flash_boundary(
        &self,
        evidence: &FlashApprovalEvidence,
        authorize: FlashAuthorization,
    ) -> FlashBoundary {
        FlashBoundary {
            evidence: evidence.clone(),
            candidates: self.flash_candidates.clone(),
            owner: self.flash_owner.clone(),
            operation: self.operation.clone(),
            authorize,
        }
    }
}
