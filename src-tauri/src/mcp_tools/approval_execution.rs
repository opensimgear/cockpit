use super::{approval::TargetEvidence, operation_ledger::Proposal, *};
use crate::gateways::McpAuthorization;

impl Tools {
    pub(super) fn execute_native_approval(
        &self,
        manager: &Arc<GatewayManager>,
        authorization: McpAuthorization,
        client: &str,
        operation: &str,
        proposal: Proposal,
        local_password: Option<String>,
        execute_integration: impl FnOnce(IntegrationChange, &str, u64, Instant, Option<String>) -> Result<Value, String>,
    ) -> Value {
        if !manager.mcp_runtime_open() && !matches!(&proposal.evidence, TargetEvidence::StorageRestart(_)) {
            return failure("access_denied", "Cockpit stopped for restore before approval could execute.", false);
        }
        let authorization = authorization.valid_until(proposal.expires);
        let mut request =
            json!({"clientId":native_client(client),"expectedRevision":proposal.revision});
        let discovery = matches!(&proposal.evidence, TargetEvidence::Discovery { .. });
        let saved_tags = match &proposal.evidence {
            TargetEvidence::TagDefinitions { arguments } => Some(arguments["tags"].clone()),
            _ => None,
        };
        let (response, section) = match proposal.evidence {
            TargetEvidence::ProfileReset { hash, owner } =>
                (manager.mcp_approved_profile_reset(&hash, &owner, authorization), "profileLibraryReset"),
            TargetEvidence::DriverUtility { hash, owner } => {
                return Self::driver_utility_result(
                    manager.mcp_approved_driver_utility(&proposal.target, &hash, &owner, authorization)
                );
            }
            TargetEvidence::DriverInstall(plan) => {
                return match manager.mcp_approved_driver_install((*plan).clone(), authorization, native_client(client)) {
                    Ok(receipt) => Self::driver_install_reply(receipt),
                    Err(error) => Self::driver_install_error(&error),
                };
            }
            TargetEvidence::Profile { owner } => {
                request["command"] = json!("profile_delete");
                request["id"] = json!(proposal.target);
                (
                    manager.mcp_approved_profile_delete(request, owner, authorization),
                    "profiles",
                )
            }
            TargetEvidence::Game => {
                request["command"] = json!("game_remove");
                request["gameId"] = json!(proposal.target);
                (
                    manager.mcp_approved_game_remove(request, authorization),
                    "games",
                )
            }
            TargetEvidence::GameLaunch { arguments } => {
                return Self::execute_approved_game_launch(manager, authorization, client, (*arguments).clone());
            }
            TargetEvidence::GameArtworkReset => {
                request["command"] = json!(ApprovalAction::GameArtworkReset.tool());
                request["gameId"] = json!(proposal.target);
                request["path"] = Value::Null;
                let result = manager.mcp_approved_game_artwork_reset(request, authorization);
                return match native_result(result, Some("games"))
                    .and_then(|state| game_library::metadata_receipt(&state, &proposal.target))
                {
                    Ok(mut data) => {
                        data["reset"] = json!(true);
                        json!({"ok":true,"data":data})
                    }
                    Err(error) => error,
                };
            }
            TargetEvidence::GameIntegrationRemoval { plan, folder } => {
                let request = integration_removal::integration_removal_request(
                    client,
                    &proposal.target,
                    folder.as_deref(),
                );
                (
                    manager.mcp_approved_integration_removal(request, plan, authorization),
                    "integrationRemoval",
                )
            }
            TargetEvidence::RetiredOutput { reference } => {
                let mut request = retired_recovery_approval::native_request(client, &reference);
                request["target"] = json!(proposal.target);
                (
                    manager.mcp_approved_retired_recovery_acknowledgement(request, authorization),
                    "retiredRecovery",
                )
            }
            TargetEvidence::CompanionPairing(plan) => (
                manager.mcp_approved_companion_pairing(plan, authorization),
                "companions",
            ),
            TargetEvidence::CompanionRevocation(plan) => (
                manager.mcp_approved_companion_revocation(plan, authorization),
                "companions",
            ),
            TargetEvidence::CompanionListener(plan) => (
                manager.mcp_approved_companion_listener(plan, authorization),
                "companionListener",
            ),
            TargetEvidence::CompanionAssignment { plan, .. } => (
                manager.mcp_approved_companion_assignment(plan, authorization),
                "companions",
            ),
            TargetEvidence::CompanionPrune { plan, request } => (
                manager.mcp_approved_companion_prune(plan, &request, authorization),
                "companions",
            ),
            TargetEvidence::CompanionPublishSelection { plan, request } => (
                manager.mcp_approved_companion_selection((*request).clone(), plan, authorization),
                "companions",
            ),
            TargetEvidence::CompanionFirmwareFlash(plan) => (
                manager.mcp_approved_companion_firmware_flash(&plan, authorization),
                "companions",
            ),
            TargetEvidence::CompanionUsbForget(plan) => (
                manager.mcp_approved_companion_usb_forget(&plan, authorization),
                "companions",
            ),
            TargetEvidence::CompanionUsbProvision(plan) => (
                manager.mcp_approved_companion_usb_provision(&plan, local_password, authorization),
                "companions",
            ),
            TargetEvidence::Discovery { actions, plan } => {
                request["command"] = json!("game_discovery_apply");
                request["scanId"] = json!(proposal.target);
                request["actions"] = (*actions).clone();
                request["expectedPlan"] = json!(plan);
                (
                    manager.mcp_approved_discovery_apply(request, authorization),
                    "games",
                )
            }
            TargetEvidence::TagDefinitions { arguments } => {
                request["command"] = json!("game_tag_definitions_save");
                request["tags"] = arguments["tags"].clone();
                request["expectedTags"] = arguments["expectedTags"].clone();
                (
                    manager.mcp_approved_tag_definitions(request, authorization),
                    "games",
                )
            }
            TargetEvidence::ActivityClear => (
                manager.mcp_approved_activity_clear(proposal.revision, authorization),
                "activityDeleted",
            ),
            TargetEvidence::DesktopOutputSettings(plan) => (
                manager.mcp_approved_desktop_settings(&plan, authorization),
                "localSettings",
            ),
            TargetEvidence::ProcessMonitor(plan) => (
                manager.mcp_approved_process_monitor(&plan, authorization),
                "gameProcessMonitor",
            ),
            TargetEvidence::ActivityRetention { days } => (
                manager.mcp_approved_activity_retention(days, proposal.revision, authorization),
                "activitySettings",
            ),
            TargetEvidence::Integration(change) => {
                return match execute_integration(
                    change,
                    &proposal.target,
                    proposal.revision,
                    proposal.expires,
                    local_password,
                ) {
                    Ok(data) => json!({"ok":true,"data":data}),
                    Err(error) => super::native_error(&error),
                };
            }
            TargetEvidence::Backup { action, epoch } => {
                request["command"] = json!(ApprovalAction::Backup(action).tool());
                request["id"] = json!(proposal.target);
                if matches!(action, BackupAction::Restore) {
                    request["confirmed"] = json!(true);
                }
                (
                    manager.mcp_approved_storage(request, json!(epoch), authorization),
                    "storage",
                )
            }
            TargetEvidence::StorageRestart(plan) => (
                manager.mcp_approved_storage_restart(plan, authorization),
                "storage",
            ),
            TargetEvidence::HidRecordingDiscard(plan) => (
                manager.mcp_approved_hid_recording_discard(plan, authorization),
                "controllers",
            ),
            TargetEvidence::DesignerDiscard => (
                manager.mcp_approved_designer_discard(&proposal.target, proposal.revision, authorization),
                "designerEditor",
            ),
            TargetEvidence::ProfileEditorDiscard => (
                manager.mcp_approved_profile_discard(&proposal.target, proposal.revision, authorization),
                "profileEditor",
            ),
            TargetEvidence::ControllerIdentity { plan, .. } => (
                manager.mcp_approved_controller_identity_edit(&plan, authorization),
                "controllers",
            ),
            TargetEvidence::StandaloneDeviceAction(plan) => (
                manager.mcp_approved_standalone_action(&plan, authorization), "deviceAction",
            ),
            TargetEvidence::GatewayControllerLifecycle { plan, .. } => (
                manager.mcp_approved_gateway_controller_lifecycle(&plan, authorization),
                "gatewayControllerLifecycle",
            ),
            TargetEvidence::GatewayModuleForget(plan) => (
                manager.mcp_approved_gateway_module_forget(&plan, authorization),
                "gatewayModuleForget",
            ),
            TargetEvidence::GatewayHistoryRemove { client } => (
                manager.mcp_approved_gateway_history_remove(&proposal.target, proposal.revision, &client, authorization),
                "deviceHistory",
            ),
            TargetEvidence::DeviceCleanup(batch) => {
                return self.execute_device_cleanup(manager, &batch, authorization, client, operation, &proposal.id);
            }
            TargetEvidence::DeviceHistoryRemove { client } => (
                manager.mcp_approved_device_history_remove(&proposal.target, proposal.revision, &client, authorization),
                "deviceHistory",
            ),
            TargetEvidence::UsbConfiguration { plan, owner } => (
                manager.mcp_approved_usb_configuration(&plan, &owner, authorization),
                "moduleUsb",
            ),
            TargetEvidence::CanConfiguration { gateway, plan, owner } => {
                let response = manager.mcp_approved_can_configuration(&gateway, &plan, &owner, authorization);
                return match native_result(response, None) {
                    Ok(state) => json!({"ok":true,"data":state}),
                    Err(error) => error,
                };
            }
        };
        match native_result(response, Some(section)) {
            Ok(_) if saved_tags.is_some() => json!({"ok":true,"data":{"tags":saved_tags}}),
            Ok(data) if discovery => json!({"ok":true,"data":{
                "scanId":proposal.target,"status":"applied","gameCount":data["catalogue"].as_array().map(Vec::len)
            }}),
            Ok(_) if section == "games" => json!({"ok":true,"data":{
                "gameId":proposal.target,"name":null,"tagIds":[],"selectedInstallationId":null,"removed":true
            }}),
            Ok(data) => json!({"ok":true,"data":data}),
            Err(error) => error,
        }
    }
}
