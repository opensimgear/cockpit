//! Task-oriented MCP adapter for the running native manager. This boundary has
//! no general command, filesystem, shell or arbitrary action tool. Companion
//! firmware tools use only the approved native resolver and device guards.
use crate::gateways::GatewayManager;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

#[path = "mcp_tools/authoring.rs"]
mod authoring;
pub(crate) use authoring::{apply_profile_editor_change, profile_editor_diff};
mod prepared_drafts;
#[path = "mcp_tools/workspace.rs"]
mod workspace;
#[path="mcp_tools/host_settings.rs"]
mod host_settings;
#[path="mcp_tools/companion_controls.rs"]
mod companion_controls;
#[path="mcp_tools/integration_settings.rs"]
mod integration_settings;
#[path = "mcp_tools/game_library.rs"]
mod game_library;
#[path = "mcp_tools/game_launch_approval.rs"]
mod game_launch_approval;
#[path = "mcp_tools/debug_device.rs"]
mod debug_device;
#[cfg(test)]
#[path = "mcp_tools/debug_device_tests.rs"]
mod debug_device_tests;
#[path = "mcp_tools/catalogue.rs"]
mod definitions;
#[path = "mcp_tools/effects.rs"]
mod effects;
#[path = "mcp_tools/hid_read.rs"]
mod hid_read;
#[path = "mcp_tools/hid_query.rs"]
mod hid_query;
#[path = "mcp_tools/schema.rs"]
mod schema;
#[path = "mcp_tools/operation_ledger.rs"]
mod operation_ledger;
#[cfg(test)]
#[path = "mcp_tools/urgent_admission_tests.rs"]
mod urgent_admission_tests;
pub(crate) use operation_ledger::{OperationPhase, OperationReceipt};
#[path = "mcp_tools/approval_audit.rs"]
mod approval_audit;
#[path = "mcp_tools/approval.rs"]
mod approval;
mod approval_execution;
#[path = "mcp_tools/approval_journal.rs"]
mod approval_journal;
#[path = "mcp_tools/durable_approval.rs"]
mod durable_approval;
#[path = "mcp_tools/integration_approval.rs"]
mod integration_approval;
#[path = "mcp_tools/integration_removal.rs"]
mod integration_removal;
mod retired_recovery_approval;
mod companion_approvals;
mod hid_recording_approval;
#[path = "mcp_tools/controller_reassignment.rs"]
mod controller_reassignment;
#[path = "mcp_tools/gateway_module_forget.rs"]
mod gateway_module_forget;
#[path = "mcp_tools/controller_lifecycle.rs"]
mod controller_lifecycle;
#[path = "mcp_tools/standalone_actions.rs"]
mod standalone_actions;
#[path = "mcp_tools/gateway_history.rs"]
mod gateway_history;
#[path = "mcp_tools/device_cleanup.rs"]
mod device_cleanup;
#[path = "mcp_tools/device_cleanup_approval.rs"]
mod device_cleanup_approval;
#[path = "mcp_tools/profile_reset.rs"]
mod profile_reset;
#[path = "mcp_tools/driver_utility.rs"]
mod driver_utility;
mod driver_installer;
mod designer_compiler;
mod designer_editor;
mod profile_editor;
mod designer_try;
pub(crate) use designer_compiler::validate_input as validate_designer_compile_input;
#[path = "mcp_tools/cleanup_checkpoint.rs"]
mod cleanup_checkpoint;
#[path = "mcp_tools/device_cleanup_batch.rs"]
mod device_cleanup_batch;
#[cfg(test)]
#[path = "mcp_tools/device_cleanup_restart_tests.rs"]
mod device_cleanup_restart_tests;
#[path = "mcp_tools/cleanup_previews.rs"]
mod cleanup_previews;
mod usb_configuration_approval;
mod can_configuration_approval;
mod game_artwork_approval;
mod desktop_settings_approval;
mod process_monitor_approval;
pub(crate) use integration_approval::{IntegrationAction, IntegrationChange};
use operation_ledger::{Admission, Ledger};
pub(crate) use approval::{ApprovalAction, ApprovalPrompt, BackupAction};
pub use definitions::{catalogue, is_mutation, resources};

const MAX_REQUEST: usize = osg_profiles::MAX_EDITOR_REQUEST_BYTES;
const MAX_REPLY: usize = 1_900_000;
const MAX_CLIENTS: usize = 16;
const MAX_OPERATIONS: usize = 128;
const MAX_OPERATION_REPLY: usize = 48 * 1024;
const MAX_DRAFTS: usize = 16;
const MAX_DRAFT_BYTES: usize = 8 * 1024 * 1024;
const DRAFT_LIFETIME: Duration = Duration::from_secs(30 * 60);

trait Backend: Send + Sync {
    fn request(&self, request: Value) -> Value;
    fn guarded(&self, request: Value, expected_owner: Value) -> Value;
    fn record_approvals(&self, _: Vec<osg_persistence::NewActivityEvent>) {}
}
impl Backend for GatewayManager {
    fn request(&self, request: Value) -> Value {
        self.mcp_request(request)
    }
    fn guarded(&self, request: Value, expected_owner: Value) -> Value {
        self.mcp_guarded_request(request, expected_owner)
    }
    fn record_approvals(&self, events: Vec<osg_persistence::NewActivityEvent>) {
        self.record_mcp_approvals(events);
    }
}

struct Draft {
    id: String,
    client: String,
    document: Value,
    assignments: Value,
    expected_revision: Value,
    created: Instant,
    bytes: usize,
}

pub struct Tools {
    backend: Arc<dyn Backend>,
    ledger: Mutex<Ledger>,
    drafts: Mutex<Vec<Arc<Draft>>>,
    cleanup_previews: Mutex<cleanup_previews::Book>,
    workspace_uploads: Mutex<Vec<workspace::Upload>>,
    integration:OnceLock<std::sync::Weak<crate::mcp::Server>>,
    approval_journal: Option<Result<Mutex<approval_journal::Journal>, String>>,
}
impl Tools {
    pub(crate) fn start_assistant_run(&self, client: &str) {
        self.with_ledger(|ledger| ledger.start_assistant_run(client));
    }

    pub(crate) fn retire_assistant_run(&self, client: &str, cancelled: bool) {
        self.with_ledger(|ledger| ledger.retire_assistant_run(client, cancelled));
    }

    pub(crate) fn assistant_operation_receipt(&self, client: &str, operation: uuid::Uuid) -> Option<OperationReceipt> {
        self.with_ledger(|ledger| ledger.assistant_receipt(client, operation))
    }

    fn with_ledger<R>(&self, change: impl FnOnce(&mut Ledger) -> R) -> R {
        let mut ledger = self.ledger.lock().unwrap_or_else(|p| p.into_inner());
        let result = change(&mut ledger);
        let audit = ledger.take_audit();
        if !audit.is_empty() {
            self.backend.record_approvals(audit);
        }
        result
    }

    fn execute_admitted(
        &self,
        client: &str,
        operation: &str,
        execute: impl FnOnce() -> Value,
    ) -> Result<Value, Value> {
        catch_unwind(AssertUnwindSafe(execute))
            .map_err(|_| self.with_ledger(|ledger| ledger.interrupt(client, operation)))
    }

    pub fn new(manager: Arc<GatewayManager>) -> Self {
        Self {
            backend: manager,
            ledger: Mutex::new(Ledger::default()),
            drafts: Mutex::new(vec![]),
            cleanup_previews: Mutex::default(),
            workspace_uploads: Mutex::new(vec![]),
            integration:OnceLock::new(),
            approval_journal: None,
        }
    }
    pub(crate) fn bind_integration(&self,server:std::sync::Weak<crate::mcp::Server>){let _=self.integration.set(server);}
    /// The caller authenticates the connection and provides a stable, native
    /// client identity. Session IDs are deliberately not a mutation authority.
    pub fn call(&self, name: &str, args: Value, client: &str) -> Value {
        self.call_with_authority(name, args, client, || Err::<(), _>("The requester cannot change assistant settings.".into()))
    }
    pub(crate) fn call_with_authority<Guard>(&self, name: &str, args: Value, client: &str, authorize: impl FnOnce() -> Result<Guard, String>) -> Value {
        let effect = match Self::validate_call(name, &args, client) {
            Ok(effect) => effect,
            Err(error) => return error,
        };
        if ApprovalAction::for_call(name, &args).is_some_and(|action| !action.is_conditional()) {
            return failure("approval_required", "This operation requires a trusted desktop decision.", false);
        }
        if name == "operation_cancel" {
            let operation = args["operationId"].as_str().filter(|id| canonical_uuid(id));
            return match operation {
                Some(id) => self.cancel_operation(client, id),
                None => failure("invalid_arguments", "operationId must be a canonical lowercase UUID.", false),
            };
        }
        let requires_write_scope = is_mutation(name);
        if effect != effects::Effect::Read && !requires_write_scope {
            return failure("policy_unavailable", "The tool's effect requires write scope.", false);
        }
        self.run(name, args, client, requires_write_scope, authorize)
    }

    pub(crate) fn validate_turn_call(name: &str, args: &Value, client: &str) -> Result<(), Value> {
        Self::validate_call(name, args, client).map(|_| ())
    }

    fn validate_call(name: &str, args: &Value, client: &str) -> Result<effects::Effect, Value> {
        if client.is_empty() || client.len() > 256 {
            return Err(failure(
                "invalid_client",
                "A stable authenticated client identity is required.",
                false,
            ));
        }
        if matches!(name, "assistant_ollama_probe" | "assistant_ollama_settings_save") && client.starts_with(ASSISTANT_RUN_PREFIX) {
            return Err(failure(
                "access_denied",
                "Manage the Ollama connection from Cockpit settings or an authenticated MCP client.",
                false,
            ));
        }
        if matches!(name, "assistant_turn_start" | "assistant_turn_status" | "assistant_turn_stop" | "assistant_conversation_get" | "assistant_conversation_clear")
            && client.starts_with(ASSISTANT_RUN_PREFIX)
        {
            return Err(failure(
                "access_denied",
                "Embedded assistant identities cannot manage assistant turns or conversations.",
                false,
            ));
        }
        if matches!(name, "assistant_api_connection_get" | "assistant_api_connection_probe" | "assistant_api_connection_remove" | "assistant_api_connection_enroll" | "assistant_api_connection_probe_draft" | "assistant_provider_select")
            && client.starts_with(ASSISTANT_RUN_PREFIX)
        {
            return Err(failure(
                "access_denied",
                "Manage the API connection from Cockpit settings or an authenticated MCP client.",
                false,
            ));
        }
        let Some(schema) = catalogue().into_iter().find(|tool| tool["name"] == name) else {
            return Err(failure(
                "unknown_tool",
                "Unknown Cockpit task tool. Discover tools/list again.",
                false,
            ));
        };
        if args.to_string().len() > MAX_REQUEST {
            return Err(failure(
                "request_too_large",
                "The task exceeds the 2 MiB request budget.",
                false,
            ));
        }
        if let Err(error) = definitions::validate(&schema["inputSchema"], args, "arguments") {
            return Err(failure("invalid_arguments", &error, false));
        }
        if name == "companion_listener_save" {
            host_settings::validate_listener_arguments(args)?;
        }
        if name == "game_launch" && !args["expectedCandidatesHash"].as_str().is_some_and(crate::gateways::valid_game_launch_hash) {
            return Err(failure("invalid_arguments", "Use the SHA-256 fingerprint returned by game_profile_candidates.", false));
        }
        if name == "desktop_autostart_set" && !args["expectedRegistrationHash"].as_str().is_some_and(crate::desktop::valid_registration_hash) {
            return Err(failure("invalid_arguments", "Use the SHA-256 fingerprint returned by desktop_autostart_get.", false));
        }
        if matches!(name, "controller_reassign" | "controller_reassign_preview" | "controller_forget" | "controller_forget_preview") {
            controller_reassignment::validate_arguments(name, args)?;
        }
        if matches!(name, "gateway_history_preview" | "gateway_history_remove") {
            gateway_history::validate_arguments(args)?;
        }
        if matches!(name, "device_actions_list" | "device_actions_state" | "device_action_invoke") {
            standalone_actions::validate_arguments(name, args)?;
        }
        if matches!(name, "gateway_controller_preview" | "gateway_controller_change" | "gateway_layout_preview" | "gateway_layout_apply") {
            controller_lifecycle::validate_arguments(name, args)?;
        }
        if matches!(name, "gateway_module_forget" | "gateway_module_forget_preview") {
            gateway_module_forget::validate_arguments(name, args)?;
        }
        if matches!(ApprovalAction::for_call(name, args), Some(ApprovalAction::GameArtworkReset))
            && ["imageData", "crop", "positionX", "positionY"].iter().any(|key| args.get(key).is_some())
        {
            return Err(failure("invalid_arguments", "A game artwork reset accepts only the game ID and operation ID with path:null.", false));
        }
        if matches!(ApprovalAction::for_call(name, args), Some(ApprovalAction::UsbConfiguration { .. } | ApprovalAction::CanConfiguration { .. }))
            && args.get("config").is_some()
        {
            return Err(failure("invalid_arguments", "Only apply or apply_save accepts a module config.", false));
        }
        effects::policy(name).map(|policy| policy.resolve(args)).ok_or_else(|| {
            failure("policy_unavailable", "The tool has no native effect policy.", false)
        })
    }

    fn run<Guard>(&self, name: &str, args: Value, client: &str, requires_write_scope: bool, authorize: impl FnOnce() -> Result<Guard, String>) -> Value {
        let mutation = requires_write_scope && !definitions::is_streaming(name);
        let operation = args["operationId"].as_str().unwrap_or("");
        if mutation {
            if self.approval_journal.as_ref().is_some_and(Result::is_err)
                && !matches!(name, "profile_stop" | "activation_cancel" | "profile_recover")
            {
                return durable_approval::store_unavailable();
            }
            if !canonical_uuid(operation) {
                return failure(
                    "invalid_arguments",
                    "operationId must be a canonical lowercase UUID.",
                    false,
                );
            }
            let signature = digest(&json!([name, args]));
            match self.with_ledger(|ledger| {
                if is_urgent(name) {
                    ledger.begin_urgent(client, operation, signature)
                } else {
                    ledger.begin(client, operation, signature)
                }
            }) {
                Ok(Admission::Fresh) => {}
                Ok(Admission::Reply(result)) | Err(result) => return result,
            }
        }
        let execute = || {
            let result = match self.dispatch(name, &args, client, authorize) {
                Ok(data) => json!({"ok":true,"data":data}),
                Err(error) => error,
            };
            let max_reply = if name.starts_with("controller_hid_") || name.starts_with("controller_vjoy_debug_") { hid_read::MAX_DATA_BYTES } else { MAX_REPLY };
            if result.to_string().len() <= max_reply {
                return result;
            }
            // Large mutation receipts still retain their known outcome.
            if mutation {
                return compact_operation_result(&result, operation);
            }
            failure("reply_too_large", "The reply exceeds its budget. Request a smaller page or a specific section.", false)
        };
        if !mutation {
            return execute();
        }
        let mut result = match self.execute_admitted(client, operation, execute) {
            Ok(result) => result,
            Err(uncertain) => return uncertain,
        };
        result["operationId"] = json!(operation);
        self.with_ledger(|ledger| ledger.finish(client, operation, &result));
        result
    }
    pub fn read_resource(&self, uri: &str, client: &str) -> Value {
        let data = match uri {
            "cockpit://guide/configuration" => definitions::workflow(),
            "cockpit://schemas/profile" => definitions::profile_schema(),
            "cockpit://schemas/local-assignment" => definitions::assignment_schema(),
            "cockpit://schemas/task-results" => definitions::result_schema(),
            "cockpit://guide/widgets" => crate::widget_library::guide(),
            "cockpit://status" => return self.call("profile_status", json!({}), client),
            _ => return failure("resource_not_found", "Unknown Cockpit context resource. Use resources/list for the bounded context catalogue.", false),
        };
        json!({"ok":true,"data":data})
    }
    fn native(
        &self,
        command: &str,
        fields: Value,
        client: &str,
        section: Option<&str>,
    ) -> Result<Value, Value> {
        let mut request = fields;
        request["command"] = json!(command);
        request["clientId"] = json!(native_client(client));
        native_result(self.backend.request(request), section)
    }
    fn guarded(
        &self,
        command: &str,
        fields: Value,
        client: &str,
        owner: &Value,
        section: Option<&str>,
    ) -> Result<Value, Value> {
        let mut request = fields;
        request["command"] = json!(command);
        request["clientId"] = json!(native_client(client));
        native_result(self.backend.guarded(request, owner.clone()), section)
    }
    fn dispatch<Guard>(&self, name: &str, args: &Value, client: &str, authorize: impl FnOnce() -> Result<Guard, String>) -> Result<Value, Value> {
        if name.starts_with("controller_hid_") { hid_read::validate_args(args)?; }
        let selected = |keys: &[&str]| select(args, keys);
        let forward = |command: &str, keys: &[&str], section: Option<&str>| {
            self.native(command, selected(keys), client, section)
        };
        match name {
            "designer_compile_upload_begin" => forward(name, &["byteLength","expectedHash"], Some("designerCompiler")),
            "designer_compile_upload_chunk" => forward(name, &["uploadId","offset","base64"], Some("designerCompiler")),
            "designer_compile_start" => forward(name, &["input","target"], Some("designerCompiler")),
            "designer_compile_status" | "designer_compile_cancel" => forward(name, &["compileId"], Some("designerCompiler")),
            "designer_compiled_read" => forward(name, &["artifactId","expectedHash","offset"], Some("designerCompiler")),
            "designer_try_begin" => forward(name, &["artifactId","expectedHash","pageId"], Some("designerSimulator")),
            "designer_try_step" => forward(name, &["tryId","expectedSequence","events","advanceMs"], Some("designerSimulator")),
            "designer_try_end" => forward(name, &["tryId"], Some("designerSimulator")),
            "designer_editor_status" => forward(name, &[], Some("designerEditor")),
            "designer_editor_open" => forward(name, &["kind","source","expectedWorkspaceRevision","expectedLibraryRevision","expectedEditor"], Some("designerEditor")),
            "designer_editor_attach" => forward(name, &["editorId","expectedEditorRevision"], Some("designerEditor")),
            "designer_editor_inspect" => forward(name, &["sessionId","expectedEditorRevision","offset"], Some("designerEditor")),
            "designer_editor_release" => forward(name, &["sessionId"], Some("designerEditor")),
            "designer_editor_edit" => forward(name, &["sessionId","expectedEditorRevision","edit"], Some("designerEditor")),
            "designer_editor_discard" => forward(name, &["sessionId","expectedEditorRevision"], Some("designerEditor")),
            "designer_editor_prepare_save" => forward(name, &["sessionId","expectedEditorRevision","expectedWorkspaceRevision","expectedLibraryRevision"], Some("designerEditor")),
            "designer_editor_save" => forward(name, &["sessionId","expectedEditorRevision","expectedWorkspaceRevision","expectedLibraryRevision","expectedBuild"], Some("designerEditor")),
            "designer_editor_upload_begin" => forward(name, &["byteLength","expectedHash"], Some("designerEditor")),
            "designer_editor_upload_chunk" => forward(name, &["uploadId","offset","base64"], Some("designerEditor")),
            "profile_editor_status" => forward(name, &[], Some("profileEditor")),
            "profile_editor_begin" => forward(name, &["binding","source","expectedEditor"], Some("profileEditor")),
            "profile_editor_attach" => forward(name, &["editorId","expectedEditorRevision"], Some("profileEditor")),
            "profile_editor_read" => forward(name, &["sessionId","offset","expectedEditorRevision","expectedDraftHash"], Some("profileEditor")),
            "profile_editor_release" => forward(name, &["sessionId"], Some("profileEditor")),
            "profile_editor_change" => forward(name, &["sessionId","expectedEditorRevision","edits","document","assignments"], Some("profileEditor")),
            "profile_editor_history" => forward(name, &["sessionId","expectedEditorRevision","action"], Some("profileEditor")),
            "profile_editor_discard" => forward(name, &["sessionId","expectedEditorRevision"], Some("profileEditor")),
            "profile_editor_save" => forward("profile_mounted_save", &["sessionId","editorId","expectedEditorRevision","expectedSavedRevision","expectedActiveOwner","apply"], Some("profileEditor")),
            "controller_vjoy_debug_inspect" | "controller_vjoy_debug_open" | "controller_vjoy_debug_close"
            | "controller_vjoy_debug_read" | "controller_vjoy_debug_record_start" | "controller_vjoy_debug_record_stop"
            | "controller_vjoy_debug_export" | "controller_vjoy_debug_replay" =>
                forward(name, &["slot","generation","after","limit","recording"], Some("controllers")),
            name if hid_query::handles(name) => self.hid_query_tool(name, args, client),
            "controller_hid_list" | "controller_hid_catalog" | "controller_hid_state"
            | "controller_hid_inspect" | "controller_hid_snapshot" | "controller_hid_replay_read" =>
                self.hid_read(name, args, client),
            "controller_hid_capture_status" | "controller_hid_report_slice" | "controller_hid_inspection_slice" =>
                forward(name, &["source","interfaceId","generation","sequence","offset","limit","contentFingerprint","contractFingerprint","snapshotId","replayId","part","after","elapsedUs","seek"], Some("controllers")),
            "controller_hid_reports" =>
                forward(name, &["interfaceId","generation","after","limit"], Some("controllers")),
            "controller_hid_get" => {
                let mut fields=selected(&["interfaceId","generation","requestId","kind","reportId","maxBytes","deadlineMs"]);
                fields["bounded"]=json!(true);
                self.native(name,fields,client,Some("controllers"))
            }
            "controller_hid_get_slice" =>
                forward(name,&["interfaceId","generation","requestId","offset","limit"],Some("controllers")),
            "controller_hid_record_list" | "controller_hid_record_start" | "controller_hid_record_status" | "controller_hid_record_stop"
            | "controller_hid_record_export" =>
                forward(name, &["interfaceId","generation","maxBytes","maxRecords","offset","limit"], Some("controllers")),
            "controller_hid_replay_upload_start" | "controller_hid_replay_upload_chunk"
            | "controller_hid_replay_upload_finish" | "controller_hid_replay_upload_cancel"
            | "controller_hid_replay_close" =>
                forward(name, &["totalBytes","uploadId","offset","chunk","replayId","after","limit","elapsedUs","seek","part","byteOffset","maxBytes"], Some("controllers")),
            "controller_hid_open" | "controller_hid_close" =>
                forward(name, &["interfaceId","generation","contractFingerprint","after","requestId","kind","reportId","maxBytes","deadlineMs"], Some("controllers")),
            "controller_update" => {
                let updated = forward(name, &["sourceId", "name", "role"], Some("controllers"))?;
                let source = &updated["source"];
                Ok(json!({"source":{"id":source["id"],"name":source["name"],"role":source["role"]}}))
            }
            "controller_reassign_preview" => forward(name, &["sourceId", "observedId"], Some("controllers")),
            "controller_forget_preview" => forward(name, &["sourceId"], Some("controllers")),
            "device_actions_list" | "device_actions_state" => {
                let result = forward(name, &["target", "expectedRouteHash", "expectedCatalogueRevision"], Some("deviceActions"))?;
                standalone_actions::page(result, name, args)
            }
            "gateway_controller_preview" => forward(name, &["gatewayId", "moduleId", "action"], Some("gatewayControllerLifecycle")),
            "gateway_layout_preview" => forward(name, &["gatewayId"], Some("gatewayControllerLifecycle")),
            "gateway_module_forget_preview" => forward(name, &["gatewayId", "moduleId"], Some("gatewayModuleForget")),
            "devices_cleanup_preview" => self.devices_cleanup_preview(args, client),
            "gateway_history_preview" => forward(name, &["id"], Some("deviceHistory")),
            "device_history_preview" => forward(name, &["id"], Some("deviceHistory")),
            "activity_list" => {
                let mut fields = selected(&["committedOnly"]);
                fields["activityFilter"] = selected(&["search","categories","levels","eventTypes","entityId","since","until","throughId","offset","limit"]);
                self.native("activity_query",fields,client,Some("activity"))
            },
            "activity_settings_get" => forward("activity_settings_get",&[],Some("activitySettings")),
            "activity_settings_save" => forward("activity_settings_save",&["retentionDays"],Some("activitySettings")),
            "storage_status" | "storage_create" | "storage_cancel_create"=>forward(name,&["expectedRevision","createId"],Some("storage")),
            "ui_preferences_get"=>forward("ui_preferences_get",&["key"],Some("uiPreferences")),
            "ui_preferences_save"=>forward("ui_preferences_save",&["key","expectedRevision","value"],Some("uiPreferences")),
            name if companion_controls::handles(name)=>self.companion_tool(name,args,client),
            "mcp_settings_get" => self.integration_status(),
            "desktop_autostart_get" => self.desktop_autostart_status(),
            "desktop_autostart_set" => self.desktop_autostart_set(args, authorize),
            "assistant_ollama_models" | "assistant_ollama_probe" => self.ollama_diagnostic(name, args),
            "assistant_ollama_settings_get" | "assistant_ollama_settings_save" => self.ollama_configuration(name, args, authorize),
            "assistant_api_connection_get" | "assistant_api_connection_probe" => self.api_connection(name, args, authorize),
            "assistant_provider_get" | "assistant_provider_select" => self.assistant_provider_selection(name, args, authorize),
            "companion_listener_get" => self.listener_tool(client),
            "designer_workspace_read" | "designer_workspace_begin" | "designer_workspace_chunk" | "designer_workspace_commit" | "designer_workspace_abort" => self.workspace_tool(name,args,client),
            "widgets_list" => forward("widgets_list", &["offset","limit"], Some("widgetLibrary")),
            "widget_get" => forward("widget_get", &["id"], Some("widgetLibrary")),
            "widget_save" => forward("widget_save", &["bundle","expectedRevision"], Some("widgetSaved")),
            "operation_status" => {
                let id = text(args, "operationId")?;
                let data = self.with_ledger(|ledger| ledger.status(client, id))["data"].clone();
                if data.is_null() {
                    Err(failure(
                        "operation_unknown",
                        "Operation not retained. Reconcile native state before retrying.",
                        false,
                    ))
                } else {
                    Ok(data)
                }
            }
            "profiles_list" => {
                let mut state = forward("profile_list", &[], Some("profiles"))?;
                page_array(&mut state, "profiles", args)?;
                Ok(state)
            }
            "profile_get" => forward("profile_assignments_get", &["id"], Some("profiles")),
            "profile_virtual_slots_get" => {
                if !canonical_uuid(text(args, "id")?) {
                    return Err(failure("invalid_arguments", "id must be a canonical lowercase UUID.", false));
                }
                forward("profile_virtual_slots_get", &["id"], Some("profiles"))
            }
            "profile_virtual_slot_set" => {
                if !canonical_uuid(text(args, "id")?) {
                    return Err(failure("invalid_arguments", "id must be a canonical lowercase UUID.", false));
                }
                let node_id = text(args, "nodeId")?;
                if node_id.len() > 80
                    || !node_id.bytes().next().is_some_and(|byte| byte.is_ascii_alphabetic())
                    || !node_id.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
                {
                    return Err(failure("invalid_arguments", "nodeId must be a portable profile identifier.", false));
                }
                forward("profile_virtual_slot_set", &["id", "expectedRevision", "nodeId", "slot"], Some("profiles"))
            }
            "profile_export" => forward("profile_export", &["id"], Some("profiles")),
            "profile_status" => forward("profile_status", &[], Some("profiles")),
            "profile_reset_preview" => forward("profile_reset_preview", &[], Some("profileLibraryReset")),
            "optional_driver_utility_preview" => forward("optional_driver_utility_preview", &["id"], Some("driverUtility")),
            "optional_dependencies_list" => forward("optional_dependencies_list", &[], Some("optionalDependencies")),
            "optional_dependency_job" => {
                if !canonical_uuid(text(args, "jobId")?) {
                    return Err(failure("invalid_arguments", "Use a canonical lowercase UUID for jobId.", false));
                }
                forward("optional_dependency_job", &["jobId"], Some("optionalDependencyJob"))
            }
            "profile_select" => self.guarded("profile_select",
                json!({"id":args["id"],"expectedRevision":args["expectedRevision"],"selectionSource":"manual"}),
                client, &args["expectedActiveOwner"], Some("profiles")),
            "profile_read_model_page" => forward("profile_read_model_page", &["id", "offset"], Some("profileReadModelPage")),
            "game_read_model_page" => forward("game_read_model_page", &["id", "offset"], Some("gameReadModelPage")),
            "can_input_inspect" => forward("can_input_inspect", &["topic"], Some("canInput")),
            "workspace_read_model_page" => forward("workspace_read_model_page", &["id", "offset"], Some("workspaceReadModelPage")),
            "workspace_client_renew" => forward("workspace_client_renew", &["gatewayId"], Some("workspaceRenewal")),
            "profile_create" => forward("profile_create", &["name"], Some("profiles")),
            "profile_duplicate" => forward(
                "profile_duplicate",
                &["id", "name", "expectedRevision"],
                Some("profiles"),
            ),
            "profile_rename" => forward(
                "profile_rename",
                &["id", "name", "expectedRevision"],
                Some("profiles"),
            ),
            "profile_import" => {
                osg_profiles::ProfileDocument::parse(
                    &serde_json::to_vec(&args["document"]).unwrap(),
                )
                .map_err(|e| failure("invalid_document", &e, false))?;
                forward("profile_import", &["document", "name"], Some("profiles"))
            }
            "resources_list" => forward(
                "profile_resources_list",
                &["offset", "limit"],
                Some("profileResources"),
            )
            .map(|mut data| {
                next_offset(&mut data, "resources");
                data
            }),
            "resource_inspect" => forward(
                "profile_resources_inspect",
                &["resourceId", "offset", "limit"],
                Some("profileResources"),
            )
            .map(|mut data| {
                next_offset(&mut data, "ports");
                data
            }),
            "resource_search_ports" => self.search_ports(args, client),
            "processing_operations_list" => Ok(schema::operation_catalogue(args)),
            "game_discovery_start" => self.game_discovery_start(args, client),
            "game_discovery_status" => self.game_discovery_status(args, client),
            "game_discovery_apply" => self.game_discovery_apply(args, client),
            "game_artwork_list" => forward("game_artwork_list", &["gameId", "offset", "limit"], Some("gameArtwork")),
            "game_metadata_get" => forward("game_metadata_get", &["gameId"], Some("gameMetadata")),
            "game_artwork_preview" => forward("game_artwork_preview", &["gameId", "artworkId"], Some("gameArtwork")),
            "game_background_save" => self.game_background_save(args, client),
            "game_tags_list" => self.game_tags_list(client),
            "game_tag_definitions_save" => self.game_tag_definitions_save(args, client),
            "game_tags_save" => self.game_tags_save(args, client),
            "game_save" => self.game_save(args, client),
            "game_rescan" => self.game_rescan(args, client),
            "game_add" => self.game_add(args, client),
            "game_installation_select" => self.game_installation_select(args, client),
            "games_list" => {
                let mut data = forward("game_get_state", &[], Some("games"))?;
                if let Some(discovery) = data.get_mut("discovery").and_then(Value::as_object_mut) {
                    for (key, count) in [("entries", "entryCount"), ("observations", "observationCount")] {
                        if let Some(items) = discovery.remove(key).and_then(|value| value.as_array().map(Vec::len)) {
                            discovery.insert(count.into(), json!(items));
                        }
                    }
                }
                if let Some(games) = data["catalogue"].as_array_mut() {
                    for game in games {
                        if let Some(vehicles) = game["vehicleSupport"]
                            .as_object_mut()
                            .and_then(|support| support.remove("vehicles"))
                            .and_then(|value| value.as_array().map(Vec::len))
                        {
                            game["vehicleSupport"]["vehicleCount"] = json!(vehicles);
                            game["vehicleSupport"]["lookupTool"] = json!("game_vehicles_list");
                        }
                    }
                }
                page_array(&mut data, "catalogue", args)?;
                Ok(data)
            }
            "game_vehicles_list" => self.game_vehicles(args, client),
            "game_profile_candidates" => self.game_profile_candidates(args, client),
            "game_process_monitor_cancel" => forward(name, &["gameId"], Some("games")),
            "game_integration_check" | "game_integration_setup"
            | "game_integration_cancel" | "game_integration_recover" => {
                let fields: &[&str] = match name {
                    "game_integration_check" => &["gameId", "userFolder"],
                    "game_integration_setup" => &["gameId", "userFolder", "connection"],
                    "game_integration_cancel" => &["gameId", "jobId"],
                    _ => &["gameId"],
                };
                let data = forward(name, fields, Some("games"))?;
                let game_id = text(args, "gameId")?;
                let game = data["catalogue"].as_array().into_iter().flatten()
                    .find(|game| game["id"] == game_id);
                let setup = game.and_then(|game| game.get("integrationSetup"))
                    .map(|setup| select(setup, &["state", "message", "installed", "verified",
                        "progress", "percent", "connection", "recoveryNeeded", "removable",
                        "removalMessage"]));
                Ok(json!({"gameId":game_id,"jobId":args.get("jobId"),"integrationSetup":setup}))
            }
            "game_telemetry_inspect" => forward(
                "game_telemetry_inspect",
                &["gameId", "search", "group", "offset", "limit"],
                Some("gameTelemetry"),
            ),
            "game_aircraft_resource" => forward(
                "profile_dcs_vehicle_resource",
                &["vehicleId"],
                Some("profileResources"),
            ),
            "companions_list" => self.companions(args, client),
            "companion_panels_list" => {
                let mut data = forward(
                    "profile_companion_catalogue",
                    &[],
                    Some("profileCompanionAuthoring"),
                )?;
                page_array(&mut data, "panels", args)?;
                Ok(data)
            }
            "companion_inspect" => forward(
                "profile_companion_inspect",
                &["resourceId", "publicationHash", "offset", "limit"],
                Some("profileCompanionAuthoring"),
            ),
            "profile_prepare_changes" => self.prepare(args, client),
            "profile_save_prepared" => self.save_prepared(args, client),
            "profile_prepared_discard" => self.discard_prepared(args, client, authorize),
            "compilation_inspect" => forward(
                "profile_compilation_inspect",
                &["compilationId", "section", "offset", "limit"],
                Some("profileCompilation"),
            ),
            "profile_apply" => {
                let mut fields =
                    selected(&["id", "expectedRevision", "expectedActiveOwner", "gameId"]);
                fields["activationId"] = args["operationId"].clone();
                self.native("profile_apply", fields, client, Some("profiles"))
            }
            "activation_status" => forward(
                "profile_activation_status",
                &["activationId"],
                Some("profileActivation"),
            ),
            "activation_current" => {
                forward("profile_activation_current", &[], Some("profileActivation"))
            }
            "activation_cancel" => forward(
                "profile_activation_cancel",
                &["activationId"],
                Some("profileActivation"),
            ),
            "profile_stop" | "profile_recover" => self.native(
                name,
                json!({"activationId":args["operationId"]}),
                client,
                Some("profiles"),
            ),
            "profile_input_learn_start" => forward(name, &["resourceId","generation","capabilityRevision"], Some("profileLearning")),
            "profile_input_learn_status" | "profile_input_learn_cancel" => forward(name, &["learnId"], Some("profileLearning")),
            "profile_retired_recovery_status" => forward(name, &[], Some("retiredRecovery")),
            "profile_retired_recovery_recover" | "profile_retired_recovery_provision_recover" =>
                forward(name, &["reference"], Some("retiredRecovery")),
            "profile_retired_recovery_provision_cancel" => forward(name, &["jobId"], Some("retiredRecovery")),
            "controller_visibility_status" | "controller_visibility_inspect" | "controller_visibility_processes" | "controller_visibility_save" =>
                Ok(forward(name, &["sourceId","offset","intent"], Some("controllers"))?["visibility"].clone()),
            "controller_visibility_restore" => {
                if args["jobId"].is_null() && args["sessionId"].is_null() {
                    return Err(failure("invalid_arguments", "Choose the observed visibility job or recovery session.", false));
                }
                Ok(self.guarded(name, selected(&["sourceId","jobId","sessionId"]), client, &args["expectedActiveOwner"], Some("controllers"))?["visibility"].clone())
            }
            "profile_desktop_status" => {
                let status = forward(name, &[], Some("desktop"))?;
                let mut summary = select(&status, &["enabled", "qualified", "state", "reason", "scope", "error"]);
                summary["runtime"] = if status["runtime"].is_object() {
                    select(&status["runtime"], &["state", "error", "scopeError", "waitingNeutral",
                        "dispatchPending", "scopeNotifications", "serviceIntervalMs"])
                } else {
                    Value::Null
                };
                Ok(summary)
            }
            "profile_desktop_preview" => forward(
                name, &["compilationId", "frames", "advances"], Some("profileDesktopPreview"),
            ),
            "profile_debug_controller_status" => forward("profile_debug_controller_status", &["owner","nodeId"],Some("debugController")),
            "profile_debug_controller_input" => forward("profile_debug_controller_input", &["owner","nodeId","streamId","sequence","changes"],Some("debugController")),
            "applied_ports_inspect" => forward(
                "profile_runtime_inspect",
                &["owner", "nodeId", "offset", "limit"],
                Some("profileInspection"),
            ),
            "applied_topology_inspect" => forward(
                "profile_runtime_topology",
                &["owner", "section", "offset", "limit"],
                Some("profileTopology"),
            ),
            "system_inventory" => forward(
                "system_inventory",
                &["offset", "limit", "observedAt", "refresh"],
                Some("systemInventory"),
            ),
            "gateways_list" => {
                let mut state = forward("ports", &[], None)?;
                if state["ports"].is_array() {
                    page_array(&mut state, "ports", args)?;
                }
                Ok(state)
            }
            "gateway_inspect" => forward("status", &["gatewayId"], None),
            "debug_devices_get" => self.debug_devices_get(args, client),
            "debug_device_change" => self.debug_device_change(args, client),
            "gateway_session" => self.guarded(
                text(args, "action")?,
                selected(&["gatewayId"]),
                client,
                &args["expectedActiveOwner"],
                None,
            ),
            "gateway_config_read" => forward("config_read", &["gatewayId", "moduleId"], None),
            "gateway_config_change" => {
                let command = match text(args, "action")? {
                    "claim" => "claim",
                    "release" => "release",
                    "apply" => "config_apply",
                    "apply_save" => "config_apply_save",
                    "save" => "config_save",
                    "discard" | "reset" => return Err(failure(
                        "approval_required", "CAN configuration reset and discard require a trusted desktop decision.", false,
                    )),
                    _ => unreachable!(),
                };
                if matches!(command, "config_apply" | "config_apply_save")
                    && !args["config"].is_object()
                {
                    return Err(failure(
                        "invalid_arguments",
                        "Apply requires the complete typed module config from gateway_config_read.",
                        false,
                    ));
                }
                if !matches!(command, "config_apply" | "config_apply_save")
                    && args.get("config").is_some()
                {
                    return Err(failure(
                        "invalid_arguments",
                        "Only apply or apply_save accepts a module config.",
                        false,
                    ));
                }
                self.guarded(
                    command,
                    selected(&["gatewayId", "moduleId", "config"]),
                    client,
                    &args["expectedActiveOwner"],
                    None,
                )
            }
            "usb_modules_list" => {
                forward("module_usb_list", &["offset", "limit"], Some("moduleUsb"))
            }
            "usb_module_inspect" => forward("module_usb_status", &["key"], Some("moduleUsb")),
            "usb_module_session" => {
                let command = if args["action"] == "connect" {
                    "module_usb_connect"
                } else {
                    "module_usb_disconnect"
                };
                if command == "module_usb_connect" && !args["port"].is_string() {
                    return Err(failure(
                        "invalid_arguments",
                        "Connecting requires the currently discovered USB port.",
                        false,
                    ));
                }
                if command == "module_usb_disconnect" && args.get("port").is_some() {
                    return Err(failure(
                        "invalid_arguments",
                        "Disconnect accepts the exact module key, without a port selector.",
                        false,
                    ));
                }
                self.guarded(
                    command,
                    selected(&["key", "port"]),
                    client,
                    &args["expectedActiveOwner"],
                    Some("moduleUsb"),
                )
            }
            "usb_module_config_read" => forward(
                "module_usb_config_read",
                &["key", "route"],
                Some("moduleUsb"),
            ),
            "device_config_prepare" => self.device_prepare(args, client),
            "usb_module_config_change" => {
                let command = match text(args, "action")? {
                    "claim" => "module_usb_claim",
                    "release" => "module_usb_release",
                    "apply" | "apply_save" => "module_usb_config_apply",
                    "save" => "module_usb_config_save",
                    "discard" | "reset" => return Err(failure(
                        "approval_required", "USB configuration reset and discard require a trusted desktop decision.", false,
                    )),
                    _ => unreachable!(),
                };
                let mut fields = selected(&["key", "route", "config"]);
                if command == "module_usb_config_apply" {
                    if !args["config"].is_object() {
                        return Err(failure(
                            "invalid_arguments",
                            "Apply requires the complete typed module configuration.",
                            false,
                        ));
                    }
                    fields["save"] = json!(args["action"] == "apply_save");
                } else if args.get("config").is_some() {
                    return Err(failure(
                        "invalid_arguments",
                        "Only apply or apply_save accepts a module config.",
                        false,
                    ));
                }
                self.guarded(
                    command,
                    fields,
                    client,
                    &args["expectedActiveOwner"],
                    Some("moduleUsb"),
                )
            }
            "local_settings_get" => forward(
                "profile_local_settings_get",
                &["scope", "gameId"],
                Some("localSettings"),
            ),
            "local_settings_save" => forward(
                "profile_local_settings_save",
                &[
                    "scope",
                    "gameId",
                    "expectedSettingsRevision",
                    "expectedActiveOwner",
                    "settings",
                ],
                Some("localSettings"),
            ),
            _ => Err(failure("unknown_tool", "Unknown Cockpit task tool.", false)),
        }
    }
    fn search_ports(&self, args: &Value, client: &str) -> Result<Value, Value> {
        let search = text(args, "search")?.trim().to_lowercase();
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let limit = args["limit"].as_u64().unwrap_or(32) as usize;
        // Native resource descriptors are bounded to 262144 ports. Scan one
        // exact resource only, avoiding whole-catalogue cloning for AI search.
        let mut items = vec![];
        let mut matched = 0;
        let mut native_offset = 0;
        let mut revision = Value::Null;
        let mut resource = Value::Null;
        loop {
            let page = self.native(
                "profile_resources_inspect",
                json!({"resourceId":args["resourceId"],"offset":native_offset,"limit":128}),
                client,
                Some("profileResources"),
            )?;
            let stamp = json!([page["session"], page["revision"], page["resource"]]);
            if revision.is_null() {
                revision = stamp;
                resource = page["resource"].clone();
            } else if revision != stamp {
                return Err(failure(
                    "resource_changed",
                    "Resource capabilities changed while searching. Repeat the query.",
                    true,
                ));
            }
            let ports = page["ports"].as_array().ok_or_else(|| {
                failure(
                    "invalid_native_result",
                    "The native resource has no port page.",
                    false,
                )
            })?;
            for port in ports {
                if port.to_string().to_lowercase().contains(&search) {
                    if matched >= offset && items.len() < limit {
                        items.push(port.clone());
                    }
                    matched += 1;
                }
            }
            native_offset += ports.len();
            let total = page["total"]
                .as_u64()
                .or_else(|| page["totalPorts"].as_u64())
                .unwrap_or(native_offset as u64) as usize;
            if ports.is_empty() || native_offset >= total {
                break;
            }
            if native_offset >= 262_144 {
                return Err(failure(
                    "capacity",
                    "Resource search exceeds the native port budget.",
                    false,
                ));
            }
        }
        let total = matched;
        let next = offset + items.len();
        Ok(
            json!({"resource":resource,"search":search,"offset":offset,"total":total,"ports":items,"nextOffset":if next<total{Some(next)}else{None},"capabilityStamp":revision}),
        )
    }
    fn companions(&self, args: &Value, client: &str) -> Result<Value, Value> {
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let limit = args["limit"].as_u64().unwrap_or(32) as usize;
        let mut native_offset = 0;
        let mut total = 0;
        let mut items = vec![];
        let mut stamp = Value::Null;
        loop {
            let page = self.native(
                "profile_resources_list",
                json!({"offset":native_offset,"limit":128}),
                client,
                Some("profileResources"),
            )?;
            let observed = json!([page["session"], page["revision"]]);
            if stamp.is_null() {
                stamp = observed;
            } else if stamp != observed {
                return Err(failure(
                    "resource_changed",
                    "The native resource inventory changed while listing companions.",
                    true,
                ));
            }
            let resources = page["resources"].as_array().ok_or_else(|| {
                failure(
                    "invalid_native_result",
                    "Native inventory has no resource page.",
                    false,
                )
            })?;
            for resource in resources {
                if resource["resourceType"] == "companion" {
                    if total >= offset && items.len() < limit {
                        items.push(resource.clone());
                    }
                    total += 1;
                }
            }
            native_offset += resources.len();
            if resources.is_empty() || native_offset >= page["total"].as_u64().unwrap_or(0) as usize
            {
                break;
            }
            if native_offset >= 262_144 {
                return Err(failure(
                    "capacity",
                    "Native resource inventory exceeds its bounded scan.",
                    false,
                ));
            }
        }
        let next = offset + items.len();
        Ok(
            json!({"companions":items,"total":total,"offset":offset,"nextOffset":if next<total{Some(next)}else{None},"inventoryStamp":stamp}),
        )
    }
    fn game_vehicles(&self, args: &Value, client: &str) -> Result<Value, Value> {
        let games = self.native("game_get_state", json!({}), client, Some("games"))?;
        let id = text(args, "gameId")?;
        let game = games["catalogue"]
            .as_array()
            .and_then(|games| games.iter().find(|game| game["id"] == id))
            .ok_or_else(|| {
                failure(
                    "not_found",
                    "Choose a supported native game ID from games_list.",
                    false,
                )
            })?;
        let search = args["search"].as_str().unwrap_or("").trim().to_lowercase();
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let limit = args["limit"].as_u64().unwrap_or(32) as usize;
        let vehicles = game["vehicleSupport"]["vehicles"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let filtered = vehicles
            .iter()
            .filter(|vehicle| {
                search.is_empty() || vehicle.to_string().to_lowercase().contains(&search)
            })
            .collect::<Vec<_>>();
        let total = filtered.len();
        let items = filtered
            .into_iter()
            .skip(offset)
            .take(limit)
            .cloned()
            .collect::<Vec<_>>();
        let next = offset + items.len();
        Ok(
            json!({"game":select(game,&["id","name","installed","provider"]),"support":select(&game["vehicleSupport"],&["supported","kind","message"]),"setup":game["integrationSetup"],"currentVehicle":game["currentVehicle"],"vehicleStatus":game["vehicleStatus"],"catalogueStamp":digest(&json!([game["id"],game["installed"],game["executable"],game["integrationSetup"],game["vehicleSupport"]])),"offset":offset,"total":total,"vehicles":items,"nextOffset":if next<total{Some(next)}else{None}}),
        )
    }
}

fn select(value: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|key| {
                value
                    .get(*key)
                    .map(|value| ((*key).to_owned(), value.clone()))
            })
            .collect(),
    )
}
fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, Value> {
    value[key].as_str().ok_or_else(|| {
        failure(
            "invalid_arguments",
            &format!("{key} must be a string."),
            false,
        )
    })
}
fn digest(value: &Value) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(value).expect("JSON value"))
    )
}
pub(crate) const ASSISTANT_RUN_PREFIX: &str = "assistant-run-";
pub(crate) const NATIVE_ASSISTANT_CLIENT_PREFIX: &str = "cockpit-mcp-run-";

pub(crate) fn native_client(client: &str) -> String {
    let prefix = if client.starts_with(ASSISTANT_RUN_PREFIX) {
        NATIVE_ASSISTANT_CLIENT_PREFIX
    } else {
        "cockpit-mcp-"
    };
    format!("{prefix}{}", &digest(&json!(client))[..48])
}
fn canonical_uuid(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|id| id.to_string() == value)
}
pub fn failure(code: &str, message: &str, retryable: bool) -> Value {
    json!({"ok":false,"error":{"code":code,"message":message.chars().take(2048).collect::<String>(),"retryable":retryable,"guidance":match code {
        "revision_conflict"=>"Reload the saved profile/settings and prepare the changes again.",
        "ownership_conflict"=>"Inspect profile_status and current device ownership; do not reuse an expired owner or route.",
        "resource_changed"=>"Refresh the resource descriptor and compile the current draft again.",
        "registration_conflict"=>"Call desktop_autostart_get to review the current OS registration before sending a new operation.",
        _=>"Inspect the error and current native state before changing the request.",
    }}})
}

pub(crate) fn runtime_stopped() -> Value {
    failure("runtime_stopped", "Cockpit is stopped for restore. Restart before starting new work.", false)
}

pub(crate) fn is_urgent(name: &str) -> bool {
    matches!(
        name,
        "profile_stop"
            | "activation_cancel"
            | "profile_recover"
            | "operation_cancel"
            | "assistant_turn_stop"
            | "assistant_conversation_clear"
            | "companion_usb_flash_cancel"
            | "companion_pair_cancel"
            | "game_process_monitor_cancel"
            | "designer_compile_cancel"
            | "designer_try_end"
    )
}
fn native_error(message: &str) -> Value {
    let lower = message.to_lowercase();
    let code = if message.starts_with(crate::module_usb::USB_CONFIGURATION_OUTCOME_UNCERTAIN)
        || message.starts_with(crate::stm32::CAN_CONFIGURATION_OUTCOME_UNCERTAIN)
        || message.starts_with(crate::stm32::DEBUG_OUTCOME_UNCERTAIN)
        || message.starts_with(osg_controller_input::CONTROLLER_FORGET_OUTCOME_UNCERTAIN)
        || message.starts_with(crate::stm32::MODULE_FORGET_OUTCOME_UNCERTAIN)
        || message.starts_with(crate::stm32::CONTROLLER_LIFECYCLE_OUTCOME_UNCERTAIN)
        || message.starts_with(crate::actions::STANDALONE_OUTCOME_UNCERTAIN)
        || message.starts_with(osg_companion_serial::USB_FORGET_OUTCOME_UNCERTAIN) {
        "outcome_uncertain"
    } else if message.starts_with(crate::actions::INVALID_STANDALONE_ARGUMENTS) {
        "invalid_arguments"
    } else if lower.contains("authorization") {
        "access_denied"
    } else if lower.contains("companion panel references") || lower.contains("saved profiles still reference this can module") {
        "resource_changed"
    } else if lower.contains("revision") || lower.contains("changed") {
        "revision_conflict"
    } else if lower.contains("owner") || lower.contains("owns") || lower.contains("claimed") {
        "ownership_conflict"
    } else if lower.contains("expired") || lower.contains("no longer") {
        "expired"
    } else if lower.contains("read-only") {
        "read_only"
    } else if lower.contains("cancel") {
        "cancelled"
    } else if lower.contains("not found") {
        "not_found"
    } else {
        "native_rejected"
    };
    failure(code, message, false)
}
fn native_result(response: Value, section: Option<&str>) -> Result<Value, Value> {
    if response["ok"] != true {
        let message = response["error"]
            .as_str()
            .unwrap_or("Native operation failed.");
        return Err(native_error(message));
    }
    let state = response.get("state").unwrap_or(&response);
    Ok(section
        .and_then(|section| state.get(section))
        .unwrap_or(state)
        .clone())
}
fn page_array(data: &mut Value, key: &str, args: &Value) -> Result<(), Value> {
    let offset = args["offset"].as_u64().unwrap_or(0) as usize;
    let limit = args["limit"].as_u64().unwrap_or(32) as usize;
    let items = data[key].as_array().ok_or_else(|| {
        failure(
            "invalid_native_result",
            "The native result has no requested collection.",
            false,
        )
    })?;
    let total = items.len();
    let page = items
        .iter()
        .skip(offset)
        .take(limit)
        .cloned()
        .collect::<Vec<_>>();
    let next = offset + page.len();
    data[key] = json!(page);
    data["offset"] = json!(offset);
    data["total"] = json!(total);
    data["nextOffset"] = json!(if next < total { Some(next) } else { None });
    Ok(())
}
fn next_offset(data: &mut Value, key: &str) {
    let offset = data["offset"].as_u64().unwrap_or(0);
    let count = data[key].as_array().map_or(0, |items| items.len() as u64);
    let next = offset + count;
    data["nextOffset"] = json!(if count > 0 && next < data["total"].as_u64().unwrap_or(0) {
        Some(next)
    } else {
        None
    });
}
fn compact_operation_result(result: &Value, id: &str) -> Value {
    if result.to_string().len() <= MAX_OPERATION_REPLY {
        return result.clone();
    }
    if result["ok"] != true {
        return result.clone();
    }
    let data = &result["data"];
    if data["slot"].is_u64() && data["generation"].is_string() && data["capabilities"].is_object() {
        let mut receipt=select(data,&["slot","generation"]);
        receipt["inspectionTool"]=json!("controller_vjoy_debug_inspect");
        return json!({"ok":true,"operationId":id,"data":receipt});
    }
    if data["requestId"].is_string() && data["generation"].is_string() && data["interfaceId"].is_string() {
        let mut receipt=select(data,&["requestId","generation","interfaceId","contractFingerprint"]);
        receipt["state"]=json!("completed");
        receipt["result"]=select(&data["result"],&["kind","status","getSlice"]);
        receipt["reconciliation"]=json!("Read controller_hid_get_slice with this requestId and generation before issuing another GET.");
        return json!({"ok":true,"operationId":id,"data":receipt});
    }
    json!({"ok":true,"operationId":id,"data":{"state":"completed","document":select(&data["document"],&["id","name","revision"]),"session":data["session"],"profileSession":data["profileSession"],"saveApplication":data["saveApplication"],"activationId":data["activationId"],"revision":data["revision"],"reconciliation":"Operation completed. Read profile_get/profile_status or the device/settings inspection tool for the full current state."}})
}

#[cfg(test)]
#[path = "mcp_tools/tests.rs"]
mod tests;

#[cfg(test)]
#[path="mcp_tools/workspace_tests.rs"]
mod workspace_tests;
#[cfg(test)]
#[path="mcp_tools/ui_preferences_tests.rs"]
mod ui_preferences_tests;
#[cfg(test)]
#[path = "mcp_tools/process_monitor_tests.rs"]
mod process_monitor_tests;

#[cfg(test)]
#[path = "mcp_tools/desktop_status_tests.rs"]
mod desktop_status_tests;

#[cfg(test)]
#[path = "mcp_tools/hid_tests.rs"]
mod hid_tests;

#[cfg(test)]
#[path = "mcp_tools/uncertain_tests.rs"]
mod uncertain_tests;
