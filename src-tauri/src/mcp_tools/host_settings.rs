//! Typed listener setup uses the same acknowledged native boundary as the portal.
use super::*;
use super::{approval::TargetEvidence, operation_ledger::Proposal};
use crate::gateways::McpAuthorization;

pub(super) fn validate_listener_arguments(args: &Value) -> Result<(), Value> {
    if args["enabled"] == true
        && ["address", "port", "advertisedHost", "discovery"]
            .iter()
            .any(|key| args.get(*key).is_none())
    {
        return Err(failure(
            "invalid_arguments",
            "Enabling requires address, port, advertisedHost and discovery.",
            false,
        ));
    }
    Ok(())
}

impl Tools {
    pub(super) fn listener_tool(&self, client: &str) -> Result<Value, Value> {
        let state = self.native(
            "companion_inventory",
            json!({"companion":{"listenerOnly":true}}),
            client,
            Some("companions"),
        )?;
        Ok(state["listener"].clone())
    }

    pub(super) fn prepare_companion_listener(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::CompanionListener;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) =
            self.with_ledger(|ledger| ledger.replay(client, operation, &signature))?
        {
            return Ok((reply, None));
        }
        let (command, companion) = if args["enabled"] == true {
            (
                "companion_enable",
                select(
                    args,
                    &[
                        "expectedSettingsRevision",
                        "address",
                        "port",
                        "advertisedHost",
                        "discovery",
                    ],
                ),
            )
        } else {
            (
                "companion_disable",
                select(args, &["expectedSettingsRevision"]),
            )
        };
        let request =
            json!({"command":command,"clientId":native_client(client),"companion":companion});
        let plan = manager
            .mcp_companion_listener_preview(&request, authorization)
            .map_err(|error| native_error(&error))?;
        self.submit_approval(
            client,
            operation,
            signature,
            action,
            plan.summary(),
            Proposal {
                id: uuid::Uuid::new_v4().to_string(),
                target: "companion-listener".into(),
                revision: plan.revision(),
                expires: Instant::now() + Duration::from_secs(120),
                evidence: TargetEvidence::CompanionListener(plan),
            },
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn companion_listener_save_never_dispatches_without_desktop_approval() {
        struct BackendFixture;
        impl Backend for BackendFixture {
            fn request(&self, request: Value) -> Value {
                json!({"ok":true,"state":{"companions":{"listener":{"command":request["command"]}}}})
            }
            fn guarded(&self, _: Value, _: Value) -> Value {
                panic!("Listener approval must use the native proposal boundary")
            }
        }
        let tools = Tools {
            backend: Arc::new(BackendFixture),
            ledger: Mutex::new(Default::default()),
            drafts: Mutex::new(vec![]),
            cleanup_previews: Mutex::default(),
            workspace_uploads: Mutex::new(vec![]),
            integration: OnceLock::new(),
            approval_journal: None,
        };
        let result = tools.call(
            "companion_listener_save",
            json!({"operationId":uuid::Uuid::new_v4(),
            "enabled":false,"expectedSettingsRevision":7}),
            "listener-shape-test",
        );
        assert_eq!(result["error"]["code"], "approval_required", "{result}");
    }
    #[test]
    fn listener_task_shapes_are_typed_and_revisions_reach_the_native_boundary() {
        struct BackendFixture;
        impl Backend for BackendFixture {
            fn request(&self, request: Value) -> Value {
                assert_eq!(request["command"], "companion_inventory");
                json!({"ok":true,"state":{"companions":{"listener":{"settingsRevision":7,"enabled":false}}}})
            }
            fn guarded(&self, _: Value, _: Value) -> Value {
                panic!("Listener setup never enters output ownership")
            }
        }
        let tools = Tools {
            backend: Arc::new(BackendFixture),
            ledger: Mutex::new(Default::default()),
            drafts: Mutex::new(vec![]),
            cleanup_previews: Mutex::default(),
            workspace_uploads: Mutex::new(vec![]),
            integration: OnceLock::new(),
            approval_journal: None,
        };
        let client = "listener-shape-test";
        assert_eq!(
            tools.call("companion_listener_get", json!({}), client)["data"]["settingsRevision"],
            7
        );
        let incomplete=tools.call("companion_listener_save",json!({"operationId":uuid::Uuid::new_v4().to_string(),"enabled":true,"expectedSettingsRevision":7}),client);
        assert_eq!(incomplete["error"]["code"], "invalid_arguments");
        for enabled in [true, false] {
            let saved=tools.call("companion_listener_save",json!({"operationId":uuid::Uuid::new_v4().to_string(),"enabled":enabled,"expectedSettingsRevision":7,"address":"127.0.0.1","advertisedHost":"localhost","port":19443,"discovery":false}),client);
            assert_eq!(saved["error"]["code"], "approval_required", "{saved}");
        }
    }

    #[test]
    fn listener_approval_uses_native_preview_and_replays_the_same_proposal() {
        struct BackendFixture;
        impl Backend for BackendFixture {
            fn request(&self, _: Value) -> Value {
                panic!("Listener save must use its native approval preview")
            }
            fn guarded(&self, _: Value, _: Value) -> Value {
                panic!("Listener save never enters output ownership")
            }
        }
        let tools = Tools {
            backend: Arc::new(BackendFixture),
            ledger: Mutex::new(Default::default()),
            drafts: Mutex::new(vec![]),
            cleanup_previews: Mutex::default(),
            workspace_uploads: Mutex::new(vec![]),
            integration: OnceLock::new(),
            approval_journal: None,
        };
        let manager = GatewayManager::mcp_test_manager();
        let client = "listener-native-preview-test";
        let native_client = native_client(client);
        manager.mcp_authorize_client(&native_client, true);
        let authorization = manager.mcp_approval_authorization(&native_client).unwrap();
        let operation = uuid::Uuid::new_v4().to_string();
        let args = json!({
            "operationId": operation,
            "enabled": false,
            "expectedSettingsRevision": 0
        });
        let prepare = || tools.prepare_approval(
            &manager,
            &authorization,
            ApprovalAction::CompanionListener,
            &args,
            client,
        ).unwrap();

        let (first, prompt) = prepare();
        assert_eq!(first["data"]["state"], "awaiting-approval", "{first}");
        let proposal = first["data"]["proposalId"].as_str().unwrap();
        assert!(!proposal.is_empty());
        assert_eq!(prompt.unwrap().target, "companion-listener");
        let (replay, prompt) = prepare();
        assert!(prompt.is_none());
        assert_eq!(replay["data"]["state"], "awaiting-approval", "{replay}");
        assert_eq!(replay["data"]["proposalId"], proposal);
        manager.shutdown();
    }
}
