use super::*;

fn fixture() -> (Stm32Service, Context) {
    let (_, context) = automatic_harness();
    {
        let mut mock = context.lock().unwrap();
        mock.state["modules"][0]["boot"] = json!(100);
        mock.approval_config = Some(json!({"revision":7,"generation":2,"savedGeneration":2,
            "owner":crate::runtime::owner(CLIENT),"dirty":true,"pendingApply":false,"view":"draft","valid":true,
            "config":{"name":"Unsaved pedals","expanderMask":0,"buttons":[[0,0,0]],
            "axes":[],"hats":[],"encoders":[],"selectors":[]}}));
    }
    let mut timing = timing();
    timing.heartbeat = Duration::from_secs(60);
    let service = Stm32Service::with_factory(Box::new(MockFactory(context.clone())), timing);
    assert_eq!(
        service.request(json!({"command":"connect","port":PATH,"clientId":CLIENT}))["ok"],
        true
    );
    assert_eq!(
        service.request(json!({"command":"claim","moduleId":MODULE,"clientId":CLIENT}))["ok"],
        true
    );
    (service, context)
}
fn mutations(context: &Context) -> Vec<String> {
    context
        .lock()
        .unwrap()
        .writes
        .iter()
        .filter(|line| line.contains(" if_revision "))
        .cloned()
        .collect()
}
#[test]
fn approval_sends_one_revision_guarded_reset_and_returns_decorated_state() {
    let (service, context) = fixture();
    let plan = service
        .prepare_configuration_approval(MODULE, CLIENT, true)
        .unwrap();
    assert_eq!(plan.module_id(), MODULE);
    assert_eq!(plan.requester(), CLIENT);
    assert!(plan.reset());
    assert_eq!(plan.revision(), 7);
    let result = service
        .apply_configuration_approval(&plan, Arc::new(|| Ok(())))
        .unwrap();
    assert_eq!(result["connected"], true);
    assert!(result.get("ok").is_none());
    let sent = mutations(&context);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("if_revision 7 reset "));
    assert!(service
        .apply_configuration_approval(&plan, Arc::new(|| Ok(())))
        .is_err());
    assert_eq!(mutations(&context).len(), 1);
}
#[test]
fn approval_rejects_changed_route_draft_or_claim_without_mutating() {
    for change in ["route", "source", "draft", "claim", "revision", "active"] {
        let (service, context) = fixture();
        let plan = service
            .prepare_configuration_approval(MODULE, CLIENT, false)
            .unwrap();
        match change {
            "route" => context.lock().unwrap().state["modules"][0]["lease"] = json!(65538),
            "source" => context.lock().unwrap().state["modules"][0]["sourceNode"] = json!(9),
            "draft" => {
                context.lock().unwrap().approval_config.as_mut().unwrap()["config"]["name"] =
                    json!("Changed")
            }
            "active" => {
                context.lock().unwrap().approval_active_name = Some("Changed active".into())
            }
            "revision" => {
                context.lock().unwrap().approval_config.as_mut().unwrap()["revision"] = json!(8)
            }
            _ => {
                service.request(json!({"command":"release","moduleId":MODULE,"clientId":CLIENT}));
            }
        }
        assert!(
            service
                .apply_configuration_approval(&plan, Arc::new(|| Ok(())))
                .is_err(),
            "{change}"
        );
        assert!(mutations(&context).is_empty(), "{change}");
    }
}
#[test]
fn approval_admission_runs_after_fresh_reads_and_denial_prevents_send() {
    let (service, context) = fixture();
    let plan = service
        .prepare_configuration_approval(MODULE, CLIENT, false)
        .unwrap();
    let observed = context.clone();
    let before = context.lock().unwrap().writes.len();
    let result = service.apply_configuration_approval(
        &plan,
        Arc::new(move || {
            assert!(observed.lock().unwrap().writes.len() >= before + 3);
            Err("approval deadline expired".into())
        }),
    );
    assert_eq!(result.unwrap_err(), "approval deadline expired");
    assert!(mutations(&context).is_empty());
}
#[test]
fn approval_lost_reply_is_uncertain_without_retry_and_legacy_revision_is_rejected() {
    let (service, context) = fixture();
    let plan = service
        .prepare_configuration_approval(MODULE, CLIENT, false)
        .unwrap();
    context.lock().unwrap().drop_config_ack = true;
    let error = service
        .apply_configuration_approval(&plan, Arc::new(|| Ok(())))
        .unwrap_err();
    assert!(
        error.starts_with(CAN_CONFIGURATION_OUTCOME_UNCERTAIN),
        "{error}"
    );
    assert_eq!(mutations(&context).len(), 1);
    let (service, context) = fixture();
    context
        .lock()
        .unwrap()
        .approval_config
        .as_mut()
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("revision");
    assert!(service
        .prepare_configuration_approval(MODULE, CLIENT, true)
        .unwrap_err()
        .contains("revision"));
    assert!(mutations(&context).is_empty());
}
#[test]
fn approval_is_bound_to_service_and_rejects_missing_or_foreign_claims() {
    let (service, context) = fixture();
    let plan = service
        .prepare_configuration_approval(MODULE, CLIENT, false)
        .unwrap();
    let (other, other_context) = fixture();
    assert!(other
        .apply_configuration_approval(&plan, Arc::new(|| Ok(())))
        .is_err());
    assert!(mutations(&other_context).is_empty());
    assert!(service
        .prepare_configuration_approval(MODULE, "different-client", true)
        .is_err());
    context.lock().unwrap().approval_config.as_mut().unwrap()["owner"] = json!(42);
    assert!(service
        .apply_configuration_approval(&plan, Arc::new(|| Ok(())))
        .is_err());
    assert!(mutations(&context).is_empty());
}
#[test]
fn approval_tracks_claim_incarnation_without_confusing_read_refreshes() {
    let (service, context) = fixture();
    let plan = service
        .prepare_configuration_approval(MODULE, CLIENT, false)
        .unwrap();
    assert_eq!(
        service.request(json!({"command":"status","clientId":CLIENT}))["ok"],
        true
    );
    service
        .apply_configuration_approval(&plan, Arc::new(|| Ok(())))
        .unwrap();
    assert_eq!(mutations(&context).len(), 1);
    let (service, context) = fixture();
    let plan = service
        .prepare_configuration_approval(MODULE, CLIENT, false)
        .unwrap();
    assert_eq!(
        service.request(json!({"command":"release","moduleId":MODULE,"clientId":CLIENT}))["ok"],
        true
    );
    context.lock().unwrap().approval_config.as_mut().unwrap()["owner"] =
        json!(crate::runtime::owner(CLIENT));
    assert_eq!(
        service.request(json!({"command":"claim","moduleId":MODULE,"clientId":CLIENT}))["ok"],
        true
    );
    assert!(service
        .apply_configuration_approval(&plan, Arc::new(|| Ok(())))
        .is_err());
    assert!(mutations(&context).is_empty());
}
#[test]
fn approval_firmware_guard_rejects_a_change_after_the_final_host_read() {
    let (service, context) = fixture();
    let plan = service
        .prepare_configuration_approval(MODULE, CLIENT, true)
        .unwrap();
    let racing = context.clone();
    let error = service
        .apply_configuration_approval(
            &plan,
            Arc::new(move || {
                racing.lock().unwrap().approval_config.as_mut().unwrap()["revision"] = json!(8);
                Ok(())
            }),
        )
        .unwrap_err();
    assert!(error.contains("revision_changed"), "{error}");
    assert!(!error.starts_with(CAN_CONFIGURATION_OUTCOME_UNCERTAIN));
    assert_eq!(mutations(&context).len(), 1);
    assert_eq!(
        context.lock().unwrap().approval_config.as_ref().unwrap()["dirty"],
        true
    );
}

#[test]
fn approval_malformed_device_acknowledgement_is_uncertain_without_retry() {
    for token in ["invalid_module_response", "response_overflow"] {
        let (service, context) = fixture();
        let plan = service
            .prepare_configuration_approval(MODULE, CLIENT, true)
            .unwrap();
        context.lock().unwrap().approval_outer_error = Some(token);
        let error = service
            .apply_configuration_approval(&plan, Arc::new(|| Ok(())))
            .unwrap_err();
        assert!(
            error.starts_with(CAN_CONFIGURATION_OUTCOME_UNCERTAIN),
            "{error}"
        );
        assert!(error.contains(token), "{error}");
        assert_eq!(mutations(&context).len(), 1);
        assert_eq!(
            context.lock().unwrap().approval_config.as_ref().unwrap()["revision"],
            8,
            "the malformed acknowledgement can follow a successful device mutation"
        );
        assert_eq!(
            service.cached_state()["connected"],
            true,
            "the real gateway keeps CDC open after a malformed device acknowledgement"
        );
    }
}
