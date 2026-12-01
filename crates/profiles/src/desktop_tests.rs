use crate::{compiler::*, *};

fn document() -> ProfileDocument {
    ProfileDocument::parse(include_bytes!("../../../tests/fixtures/profiles/desktop-only.json")).unwrap()
}
fn snapshot() -> CompileSnapshot {
    CompileSnapshot { inventory_session:"desktop-preview".into(),inventory_revision:"1".into(),assignments:vec![],resources:vec![],game_context:None,backend:BackendCapabilities::default(),inventory_diagnostics:vec![],read_only:false }
}
#[test]
fn desktop_only_roundtrips_without_controllers_or_machine_settings() {
    let source = document();
    let exported = source.export().unwrap();
    assert_eq!(ProfileDocument::parse(&exported).unwrap(), source);
    assert!(source.virtual_outputs.is_empty());
    let hash=source.semantic_hash().unwrap();
    let mut reordered=source.clone();
    reordered.desktop_outputs[0].ports.reverse();
    reordered.desktop_outputs[0].actions.reverse();
    assert_eq!(reordered.semantic_hash().unwrap(),hash);
    let json=serde_json::to_value(source).unwrap();
    assert!(json.get("enabled").is_none());
    assert!(json.get("scope").is_none());
}
#[test]
fn desktop_scope_is_saved_semantics_without_native_process_identity() {
    let mut source = document();
    assert!(source.desktop_outputs[0].scope.is_none());
    let legacy = source.semantic_hash().unwrap();
    for scope in [DesktopScope::SelectedGame, DesktopScope::DesktopWide,
        DesktopScope::Application { application_reference: Some("01234567-89ab-4cde-8fab-0123456789ab".into()) }] {
        source.desktop_outputs[0].scope = Some(scope.clone());
        let restored = ProfileDocument::parse(&source.export().unwrap()).unwrap();
        assert_eq!(restored.desktop_outputs[0].scope, Some(scope));
        assert_ne!(restored.semantic_hash().unwrap(), legacy);
    }
    source.desktop_outputs[0].scope = Some(DesktopScope::Application { application_reference: Some("forged.exe".into()) });
    assert!(validate_document(&source).is_err());
    let mut value = serde_json::to_value(document()).unwrap();
    value["desktopOutputs"][0]["scope"] = serde_json::json!({"kind":"application","pid":42,"path":"forged.exe"});
    assert!(ProfileDocument::parse(&serde_json::to_vec(&value).unwrap()).is_err());
    for scope in [serde_json::Value::Null, serde_json::json!({"kind":"application","applicationReference":null})] {
        value["desktopOutputs"][0]["scope"] = scope;
        assert!(ProfileDocument::parse(&serde_json::to_vec(&value).unwrap()).is_err());
    }
}
#[test]
fn desktop_readiness_and_requirements_are_independent_of_controller_drivers() {
    let document=document();
    let mut capture=snapshot();
    let report=compile(&document,&capture);
    assert_eq!(report.readiness,PlanReadiness::Blocked,"{:?}",report.diagnostics);
    let plan=report.plan.unwrap();
    assert!(plan.requirements.desktop_input);
    assert!(!plan.requirements.virtual_devices);
    assert!(!plan.requirements.visibility);
    assert!(plan.controllers.is_empty());
    assert_eq!(plan.sinks.len(),2);
    assert!(plan.sinks.iter().all(|sink|sink.adapter==SinkAdapter::DesktopInput));
    for available in [false,true] { for enabled in [false,true] { for qualified in [false,true] {
        capture.backend.desktop_available=available;
        capture.backend.desktop_enabled=enabled;
        capture.backend.desktop_qualified=qualified;
        assert_eq!(compile(&document,&capture).readiness,if available&&enabled&&qualified {PlanReadiness::Ready}else{PlanReadiness::Blocked});
    }}}
}
#[test]
fn desktop_exact_actions_reject_wrong_contracts_duplicates_unsupported_keys_and_second_endpoint() {
    let source=document();
    let mut wrong = source.clone();
    let output = &mut wrong.desktop_outputs[0];
    output.ports[0].contract = output.ports[1].contract.clone();
    let expected = serde_json::to_string(&output.actions[0].action.contract()).unwrap();
    let message = format!("Desktop output {} port {} needs direction \"input\" and contract {expected} for its action.", output.id, output.ports[0].id);
    assert_eq!(validate_document(&wrong).unwrap_err(), message);
    let mut duplicate=source.clone();duplicate.desktop_outputs[0].actions[1].port_id="hold".into();assert!(validate_document(&duplicate).is_err());
    let mut key=source.clone();key.desktop_outputs[0].actions[0].action=osg_mapping::desktop::Action::KeyHold{key:osg_mapping::desktop::Key(0xffff)};assert!(validate_document(&key).is_err());
    let mut second=source.clone();let mut output=second.desktop_outputs[0].clone();output.id="second-desktop".into();second.desktop_outputs.push(output);assert!(validate_document(&second).is_err());
    assert!(ProfileDocument::parse(&serde_json::to_vec(&second).unwrap()).is_err());
    assert_eq!(compile(&second,&snapshot()).readiness,PlanReadiness::Invalid);
}
#[test]
fn keyboard_and_mouse_blocks_compile_separately_with_a_shared_scope() {
    use osg_mapping::desktop::{Action, MouseButton};
    let mut source = document();
    let mut mouse = source.desktop_outputs[0].clone();
    mouse.id = "mouse".into(); mouse.name = "Mouse".into();
    mouse.actions[0].action = Action::MouseHold { button: MouseButton::Left };
    mouse.actions[1].action = Action::MouseClick { button: MouseButton::Right, down_ms: 30, up_ms: 30 };
    source.desktop_outputs.push(mouse);
    let mut route = source.bindings[0].clone();
    route.id = "mouse-route".into(); route.to.node_id = "mouse".into();
    source.bindings.push(route);
    assert!(validate_document(&source).is_ok());
    assert_eq!(ProfileDocument::parse(&source.export().unwrap()).unwrap(), source);
    let mut capture = snapshot();
    capture.backend.desktop_available = true; capture.backend.desktop_enabled = true; capture.backend.desktop_qualified = true;
    let report = compile(&source, &capture);
    assert_eq!(report.readiness, PlanReadiness::Ready, "{:?}", report.diagnostics);
    let sinks = report.plan.unwrap().sinks;
    assert_eq!(sinks.len(), 3);
    assert!(sinks.iter().any(|sink| sink.endpoint.node_id == "mouse"));
    assert!(sinks.iter().any(|sink| sink.endpoint.node_id == "desktop"));
    source.desktop_outputs[1].scope = Some(DesktopScope::DesktopWide);
    assert!(validate_document(&source).is_err(), "One native adapter must never silently choose between conflicting scopes");
    source.desktop_outputs[0].scope = Some(DesktopScope::DesktopWide);
    assert!(validate_document(&source).is_ok());
    let mut third = source.desktop_outputs[1].clone(); third.id = "third".into();
    source.desktop_outputs.push(third);
    assert!(validate_document(&source).is_err());
}
#[test]
fn blank_editor_remains_valid_while_desktop_definition_budget_is_shared() {
    assert!(validate_document(&default_document()).is_ok());
    assert_eq!(compile(&default_document(),&snapshot()).readiness,PlanReadiness::Ready);
    let mut disconnected=document();disconnected.bindings.clear();disconnected.processing_nodes.clear();
    let preview=compile(&disconnected,&snapshot());
    assert_eq!(preview.readiness,PlanReadiness::Ready);
    assert!(preview.diagnostics.iter().any(|diagnostic|diagnostic.code=="noExecutableOutput"
        &&diagnostic.severity==DiagnosticSeverity::Warning&&diagnostic.message=="Unconnected keyboard and mouse bindings are inactive."));
    let plan=preview.plan.unwrap();
    assert!(plan.sinks.is_empty()&&plan.program.sinks.is_empty(),"Unused bindings must not create executable effects");
    assert!(!plan.requirements.desktop_input&&!plan.requirements.virtual_devices&&!plan.requirements.visibility,"Unused definitions must not acquire output backends");
    let mut source=document();
    let base=source.processing_nodes[0].clone();
    for index in 0..253 {let mut node=base.clone();node.id=format!("extra-{index}");source.processing_nodes.push(node);}
    assert!(validate_document(&source).is_err(),"255 processing nodes plus two actions exceed shared budget");
}
#[test]
fn desktop_scripts_are_blocked_transitively_even_when_native_desktop_is_qualified() {
    let mut source=document();
    let mut script=source.processing_nodes[1].clone();
    script.id="script".into();script.operation=Operation::Script {source:"fn on_start(ctx) { transaction(ctx.state, #{}, []) }\nfn on_event(ctx) { transaction(ctx.state, #{out: scalar(true)}, []) }".into(),parameters:Default::default()};
    script.outputs[0].contract=source.processing_nodes[0].outputs[0].contract.clone();
    source.processing_nodes.push(script);
    source.bindings.iter_mut().find(|binding| binding.id=="hold-route").unwrap().from.node_id="script".into();
    source.bindings.push(Binding{id:"script-input".into(),from:Endpoint{node_id:"trigger".into(),port_id:"out".into()},to:Endpoint{node_id:"script".into(),port_id:"in".into()}});
    assert!(validate_document(&source).is_ok());
    let mut capture=snapshot();capture.backend.desktop_available=true;capture.backend.desktop_enabled=true;capture.backend.desktop_qualified=true;
    let report=compile(&source,&capture);
    assert_eq!(report.readiness,PlanReadiness::Blocked,"{:?}",report.diagnostics);
    let diagnostic=report.diagnostics.iter().find(|diagnostic|diagnostic.code=="desktopScriptUnqualified").expect("traceable script qualification diagnostic");
    assert!(diagnostic.location.edge_ids.contains(&"script-input".into()));
    assert!(diagnostic.location.edge_ids.contains(&"hold-route".into()));
}
