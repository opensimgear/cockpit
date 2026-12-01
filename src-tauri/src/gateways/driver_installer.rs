use super::*;
use crate::optional_dependencies::{
    install_tracked,
    installer_jobs::{InstallerJobs, JobPhase},
    InstallOutcome, InstallPhase,
};
use std::path::{Path, PathBuf};

pub(super) struct DriverInstaller {
    resources: PathBuf,
    jobs: InstallerJobs,
}

#[derive(Clone)]
pub(crate) struct DriverInstallPlan {
    pub(crate) id: String,
    pub(crate) manifest: String,
    pub(crate) system: String,
    pub(crate) owner: Value,
    pub(crate) operation: String,
    pub(crate) signature: String,
}

impl DriverInstallPlan {
    fn package(&self, review: &Value) -> Result<Value, String> {
        let package = review["dependencies"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["id"] == self.id))
            .ok_or("Unknown optional dependency.")?;
        if review["supported"] != true {
            return Err("Driver setup requires the native Windows x64 Cockpit.".into());
        }
        if package["expectedManifestHash"] != self.manifest {
            return Err("The bundled package revision changed. Review the installer again.".into());
        }
        if review["expectedSystemRevision"] != self.system {
            return Err(
                "The installed driver state revision changed. Review the installer again.".into(),
            );
        }
        if package["installed"].is_null() {
            return Err("The selected driver's installed state could not be inspected.".into());
        }
        Ok(package.clone())
    }
}

impl GatewayManager {
    pub(crate) fn bind_driver_installer(
        &self,
        resources: PathBuf,
        anchor: &Path,
    ) -> Result<(), String> {
        let jobs = InstallerJobs::open(anchor)?;
        self.driver_installer
            .set(DriverInstaller { resources, jobs })
            .map_err(|_| "Driver installer is already configured.".into())
    }

    fn installer(&self) -> Result<&DriverInstaller, String> {
        self.driver_installer
            .get()
            .ok_or_else(|| "Driver installer is unavailable.".into())
    }

    pub(crate) fn guard_driver_install_idle(&self) -> Result<(), String> {
        if self
            .driver_installer
            .get()
            .is_some_and(|installer| installer.jobs.busy())
        {
            return Err("An optional driver installer is already running or its outcome is uncertain. Check the installer job and Windows before continuing.".into());
        }
        Ok(())
    }

    pub(crate) fn driver_install_replay(
        &self,
        client: &str,
        plan: &DriverInstallPlan,
        authorization: &McpAuthorization,
    ) -> Result<Option<Value>, String> {
        self.check_mcp_authorization(Some(authorization))?;
        let receipt = match self.driver_installer.get() {
            Some(installer) => installer
                .jobs
                .replay(client, &plan.operation, &plan.signature),
            None => Ok(None),
        }?;
        self.check_mcp_authorization(Some(authorization))?;
        Ok(receipt)
    }

    pub(crate) fn driver_install_review(
        &self,
        plan: &DriverInstallPlan,
        authorization: &McpAuthorization,
    ) -> Result<Value, String> {
        let review = self.optional_dependency_installer_review(Some(authorization))?;
        let package = plan.package(&review)?;
        if plan.owner != review["expectedActiveOwner"] {
            return Err("The active profile owner changed. Review the installer again.".into());
        }
        self.installer()?;
        self.guard_driver_install_idle()?;
        Ok(package)
    }

    pub(super) fn driver_install_read(
        &self,
        job: &str,
        authorization: Option<&McpAuthorization>,
    ) -> Result<Value, String> {
        if !uuid::Uuid::parse_str(job).is_ok_and(|id| id.to_string() == job) {
            return Err("Invalid installer job ID.".into());
        }
        self.check_mcp_authorization(authorization)?;
        let mut receipt = self.installer()?.jobs.read(job)?;
        if !matches!(
            receipt["phase"].as_str(),
            Some("preflight" | "awaiting-consent" | "installing")
        ) {
            let review = self.optional_dependency_installer_review(authorization)?;
            let package = review["dependencies"].as_array().and_then(|items| {
                items
                    .iter()
                    .find(|item| item["id"] == receipt["package"]["id"])
            });
            if let Some(package) = package {
                receipt["inspection"] = json!({
                    "installed": package["installed"], "version": package["installedVersion"],
                    "error": package["inspectionError"], "expectedSystemRevision": review["expectedSystemRevision"],
                });
            }
        }
        self.check_mcp_authorization(authorization)?;
        Ok(receipt)
    }

    pub(crate) fn mcp_approved_driver_install(
        self: &Arc<Self>,
        plan: DriverInstallPlan,
        authorization: McpAuthorization,
        client: String,
    ) -> Result<Value, String> {
        if authorization.epoch.is_none() || authorization.client != client {
            return Err("Driver setup requires explicit native authorization.".into());
        }
        if let Some(receipt) = self.driver_install_replay(&client, &plan, &authorization)? {
            return Ok(receipt);
        }
        let package = self.driver_install_review(&plan, &authorization)?;
        let (receipt, is_new) =
            self.reserve_driver_install(&plan, &package, Some((&authorization, &client)))?;
        if is_new {
            let worker = self.clone();
            let job = receipt["jobId"]
                .as_str()
                .ok_or("Invalid installer job receipt.")?
                .to_owned();
            let spawn_job = job.clone();
            if let Err(error) = std::thread::Builder::new()
                .name("optional-driver-install".into())
                .spawn(move || {
                    if let Err(error) = worker.run_driver_install(&job, &plan, Some(&authorization))
                    {
                        eprintln!("Driver installer could not retain its job result: {error}");
                    }
                })
            {
                return self.installer()?.jobs.advance(
                    &spawn_job,
                    JobPhase::Failed,
                    None,
                    &format!("Could not start the installer worker: {error}"),
                );
            }
        }
        Ok(receipt)
    }

    pub(crate) fn driver_install_manual(&self, id: &str) -> Result<String, String> {
        let review = self.optional_dependency_installer_review(None)?;
        let package = review["dependencies"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["id"] == id))
            .ok_or("Unknown optional dependency.")?;
        let plan = DriverInstallPlan {
            id: id.into(),
            manifest: package["expectedManifestHash"]
                .as_str()
                .unwrap_or("")
                .into(),
            system: review["expectedSystemRevision"]
                .as_str()
                .unwrap_or("")
                .into(),
            owner: review["expectedActiveOwner"].clone(),
            operation: String::new(),
            signature: String::new(),
        };
        plan.package(&review)?;
        let (receipt, _) = self.reserve_driver_install(&plan, package, None)?;
        let result = self.run_driver_install(
            receipt["jobId"]
                .as_str()
                .ok_or("Invalid installer job receipt.")?,
            &plan,
            None,
        )?;
        let message = result["message"]
            .as_str()
            .unwrap_or("Setup ended without a retained message.")
            .to_owned();
        if matches!(
            result["phase"].as_str(),
            Some("completed" | "restart-required")
        ) {
            Ok(message)
        } else {
            Err(message)
        }
    }

    fn guard_driver_install_admission(&self, plan: &DriverInstallPlan) -> Result<(), String> {
        if self.closed.load(Ordering::Acquire) || !self.profile_native {
            return Err("Driver setup requires the running native Cockpit.".into());
        }
        let owner = serde_json::from_value(plan.owner.clone())
            .map_err(|_| "Provide the exact observed active profile owner or null.")?;
        let session = self
            .profile_session
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        session.check_expected_owner(&owner)?;
        session.guard_request("claim")?;
        drop(session);
        if self.controllers.vjoy_debug_active() {
            return Err("Close the vJoy debug capture before installing an optional driver.".into());
        }
        if self.games.active() || self.games.recovery_pending() {
            return Err(
                "Finish game setup and recovery before installing an optional driver.".into(),
            );
        }
        self.guard_learning_resources()
    }

    fn reserve_driver_install(
        &self,
        plan: &DriverInstallPlan,
        package: &Value,
        caller: Option<(&McpAuthorization, &str)>,
    ) -> Result<(Value, bool), String> {
        let _profile = self
            .profile_admission
            .write()
            .unwrap_or_else(|p| p.into_inner());
        let _game = self
            .game_admission
            .write()
            .unwrap_or_else(|p| p.into_inner());
        let authorization = caller.map(|(authorization, _)| authorization);
        let _authorized = self.mcp_authorization_guard(authorization)?;
        self.guard_driver_install_admission(plan)?;
        let identity =
            caller.map(|(_, client)| (client, plan.operation.as_str(), plan.signature.as_str()));
        let reservation = self.installer()?
            .jobs
            .reserve(&uuid::Uuid::new_v4().to_string(), identity, package)?;
        if reservation.1 {
            self.invalidate_learning();
        }
        Ok(reservation)
    }

    fn run_driver_install(
        &self,
        job: &str,
        plan: &DriverInstallPlan,
        authorization: Option<&McpAuthorization>,
    ) -> Result<Value, String> {
        self.run_driver_install_with(
            job,
            plan,
            authorization,
            |resources, id, consent, installing| {
                install_tracked(resources, id, consent, installing)
            },
        )
    }

    fn run_driver_install_with(
        &self,
        job: &str,
        plan: &DriverInstallPlan,
        authorization: Option<&McpAuthorization>,
        run: impl FnOnce(
            &Path,
            &str,
            &mut dyn FnMut() -> Result<(), String>,
            &mut dyn FnMut(),
        ) -> InstallOutcome,
    ) -> Result<Value, String> {
        let installer = self.installer()?;
        let outcome = run(
            &installer.resources,
            &plan.id,
            &mut || {
                let review = self.optional_dependency_installer_review(authorization)?;
                plan.package(&review)?;
                let _profile = self
                    .profile_admission
                    .write()
                    .unwrap_or_else(|p| p.into_inner());
                let _game = self
                    .game_admission
                    .write()
                    .unwrap_or_else(|p| p.into_inner());
                let _authorized = self.mcp_authorization_guard(authorization)?;
                self.guard_driver_install_admission(plan)?;
                // Commit the authorized handoff before Windows owns the consent prompt.
                installer
                    .jobs
                    .advance(
                        job,
                        JobPhase::AwaitingConsent,
                        None,
                        "Waiting for Windows elevation.",
                    )
                    .map(drop)
            },
            &mut || {
                if let Err(error) = installer.jobs.advance(
                    job,
                    JobPhase::Installing,
                    None,
                    "Windows launched the installer.",
                ) {
                    eprintln!("Could not retain installer handoff: {error}");
                }
            },
        );
        let phase = match outcome.phase {
            InstallPhase::Completed => JobPhase::Completed,
            InstallPhase::Cancelled => JobPhase::Cancelled,
            InstallPhase::Failed => JobPhase::Failed,
            InstallPhase::RestartRequired => JobPhase::RestartRequired,
            InstallPhase::Uncertain => JobPhase::Uncertain,
        };
        let receipt = installer
            .jobs
            .advance(job, phase, outcome.exit_code, &outcome.message);
        self.system_inventory_changed();
        self.profile_wake.notify();
        self.games.read_model_signal().wake_profile_admission();
        receipt
    }
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
mod tests;
