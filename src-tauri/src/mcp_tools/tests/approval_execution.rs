use super::*;
use crate::mcp_tools::{approval::TargetEvidence, operation_ledger::Proposal};

#[test]
fn protected_dispatch_rejects_retired_authority_and_stale_library_revisions() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let tools = Tools::new(manager.clone());
    let native = native_client(CLIENT);
    manager.mcp_authorize_client(&native, true);
    let captured = manager.mcp_approval_authorization(&native).unwrap();
    manager.mcp_authorize_client(&native, false);
    manager.mcp_authorize_client(&native, true);
    let current = manager.mcp_approval_authorization(&native).unwrap();
    for (name, authority, expected, evidence) in [
        ("profile", &captured, "access_denied", TargetEvidence::Profile {owner:Value::Null}),
        ("utility", &captured, "access_denied", TargetEvidence::DriverUtility {hash:"1".repeat(64), owner:Value::Null}),
        ("activity", &captured, "access_denied", TargetEvidence::ActivityClear),
        ("retention", &captured, "access_denied", TargetEvidence::ActivityRetention {days:7}),
        ("game", &current, "revision_conflict", TargetEvidence::Game),
        ("artwork", &current, "revision_conflict", TargetEvidence::GameArtworkReset),
        ("scan", &current, "revision_conflict", TargetEvidence::Discovery {actions:Arc::new(json!([])),plan:"1".repeat(64)}),
        ("tags", &current, "revision_conflict", TargetEvidence::TagDefinitions {arguments:Arc::new(json!({"tags":{},"expectedTags":{}}))}),
    ] {
        let proposal = Proposal {
            id: operation(), target: operation(), revision: 3, evidence,
            expires: Instant::now() + Duration::from_secs(60),
        };
        let outcome = tools.execute_native_approval(&manager, authority.clone(), CLIENT, &operation(),
            proposal, None, |_, _, _, _, _| panic!("Unexpected integration callback for {name}"));
        assert_eq!(outcome["error"]["code"], expected, "{name}: {outcome}");
    }
}

impl Tools {
    // Seed only the dirty preview. Review, execution, journal and replay all
    // use the ordinary server path, with no editor mounted during execution.
    pub(crate) fn missing_editor_review(&self, client: &str, action: ApprovalAction) -> (ApprovalPrompt, Value) {
        let evidence = match action {
            ApprovalAction::DesignerDiscard => TargetEvidence::DesignerDiscard,
            ApprovalAction::ProfileEditorDiscard => TargetEvidence::ProfileEditorDiscard,
            _ => panic!("Expected an editor discard"),
        };
        let id = operation();
        let target = operation();
        let args = json!({"operationId":id,"sessionId":target,"expectedEditorRevision":3});
        let proposal = Proposal {id:operation(),target,revision:3,evidence,
            expires:Instant::now() + Duration::from_secs(60)};
        let (_, prompt) = self.submit_approval(client, &id, digest(&json!([action.tool(), args])),
            action, "Unsaved editor".into(), proposal).unwrap();
        (prompt.unwrap(), args)
    }
}

#[test]
fn credential_approval_dispatch_preserves_the_original_review_and_maps_listener_failures() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let tools = Tools::new(manager.clone());
    let native = native_client(CLIENT);
    manager.mcp_authorize_client(&native, true);
    let authority = manager.mcp_approval_authorization(&native).unwrap();
    let target = operation();
    let expires = Instant::now() + Duration::from_secs(60);
    let proposal = || Proposal {
        id: operation(), target: target.clone(), revision: 42, expires,
        evidence: TargetEvidence::Integration(IntegrationChange::Revoke),
    };
    let outcome = tools.execute_native_approval(&manager, authority.clone(), CLIENT, &operation(),
        proposal(), None, |change, identity, revision, deadline, password| {
            assert!(matches!(change, IntegrationChange::Revoke));
            assert_eq!(identity, target);
            assert_eq!(revision, 42);
            assert_eq!(deadline, expires);
            assert!(password.is_none());
            Ok(json!({"revoked":identity}))
        });
    assert_eq!(outcome, json!({"ok":true,"data":{"revoked":target}}));
    let stale = tools.execute_native_approval(&manager, authority, CLIENT, &operation(),
        proposal(), None, |_, _, _, _, _| Err("MCP listener settings revision changed.".into()));
    assert_eq!(stale["error"]["code"], "revision_conflict");
}
