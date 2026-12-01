use super::*;

const GATEWAY: &str = "stm32:1234567890abcdefabcdef12";
const MODULE: &str = "1234567890abcdef1234567890abcdef";

#[test]
fn gateway_controller_approval_binds_automatic_and_pending_layout_actions() {
    for automatic in [true, false] {
        let (manager, state, writes) = GatewayManager::mcp_test_manager_with_controller_lifecycle(automatic);
        let server = Server::open(Arc::new(manager), None);
        let credential = server.create_credential("Gateway lifecycle fixture".into(), "write".into(), 0).unwrap();
        let token = credential["token"].as_str().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        server.configure(SettingsUpdate { enabled:true, port, expected_settings_revision:1 }).unwrap();
        let endpoint = format!("http://127.0.0.1:{port}/mcp");
        let call = |name, arguments| -> Value {
            tests::request(&endpoint, Some(token), json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name":name,"arguments":arguments}})).unwrap().into_json::<Value>().unwrap()
                ["result"]["structuredContent"].clone()
        };
        let generation = server.state.lock().unwrap().generation;
        let principal = server.authenticate(token, generation).unwrap();
        let client = mcp_tools::native_client(&format!("mcp-{}", principal.id));
        let authority = server.manager.mcp_approval_authorization(&client).unwrap();
        let decide = |args: &Value, proposal: &Value, approved| server.resolve_approval(
            principal.clone(), authority.clone(), args["operationId"].as_str().unwrap(),
            proposal["data"]["proposalId"].as_str().unwrap(), approved,
        );
        let status = |args: &Value| call("operation_status", json!({"operationId":args["operationId"]}));
        let actions: &[&str] = if automatic { &["disable", "enable", "update-profile"] } else { &["unregister", "register"] };
        for action in actions {
            let target = json!({"gatewayId":GATEWAY,"moduleId":MODULE,"action":action});
            let preview = call("gateway_controller_preview", target.clone());
            assert_eq!(preview["ok"], true, "{preview}");
            assert_eq!(preview["data"]["automatic"], automatic);
            assert_eq!(preview["data"]["action"], *action);
            let request = || json!({"gatewayId":GATEWAY,"moduleId":MODULE,"action":action,
                "expectedStateHash":preview["data"]["expectedStateHash"],"expectedActiveOwner":null,
                "operationId":uuid::Uuid::new_v4()});
            let count = writes.lock().unwrap().len();
            let denied = request();
            let pending = call("gateway_controller_change", denied.clone());
            assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
            assert_eq!(call("gateway_controller_change", denied.clone()), pending);
            decide(&denied, &pending, false);
            assert_eq!(status(&denied)["data"]["state"], "rejected");
            assert_eq!(writes.lock().unwrap().len(), count);

            let stale = request();
            let pending = call("gateway_controller_change", stale.clone());
            assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
            {
                let mut changed = state.lock().unwrap();
                let revision = changed["revision"].as_u64().unwrap() + 1;
                changed["revision"] = json!(revision);
            }
            decide(&stale, &pending, true);
            let stale_result = status(&stale);
            assert_eq!(stale_result["data"]["state"], "stale", "{stale_result}");
            assert_eq!(writes.lock().unwrap().len(), count);

            let current = call("gateway_controller_preview", target);
            let mut approved = request();
            approved["expectedStateHash"] = current["data"]["expectedStateHash"].clone();
            let pending = call("gateway_controller_change", approved.clone());
            assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
            decide(&approved, &pending, true);
            let completed = status(&approved);
            assert_eq!(completed["data"]["state"], "completed", "{completed}");
            let result = &completed["data"]["result"]["data"];
            assert_eq!(result["gatewayId"], GATEWAY);
            assert_eq!(result["action"], *action);
            assert_eq!(result["modules"][0]["moduleId"], MODULE);
            assert_eq!(result["modules"][0]["online"], true);
            assert_eq!(result["layoutError"], Value::Null);
            assert_eq!(writes.lock().unwrap()[count], json!({"action":action,"moduleId":MODULE}));
            assert_eq!(writes.lock().unwrap().len(), count + 1);
            assert_eq!(call("gateway_controller_change", approved), completed["data"]["result"]);
            assert_eq!(writes.lock().unwrap().len(), count + 1);
            match *action {
                "disable" => { assert_eq!(result["modules"][0]["enabled"], false); assert_eq!(result["modules"][0]["published"], false); }
                "enable" => { assert_eq!(result["modules"][0]["enabled"], true); assert_eq!(result["modules"][0]["published"], true); }
                "update-profile" => assert_eq!(result["modules"][0]["profileMatch"], true),
                "unregister" => {
                    assert_eq!(result["modules"][0]["pendingSlot"], -1);
                    assert_eq!(result["modules"][0]["activeSlot"], 0);
                    assert_eq!(result["modules"][0]["published"], true);
                }
                "register" => assert_eq!(result["modules"][0]["pendingSlot"], 0),
                _ => unreachable!(),
            }
            assert_eq!(result["needsApply"], !automatic);
            assert_eq!(result["layoutPending"], !automatic);
        }

        if !automatic {
            let preview = || call("gateway_layout_preview", json!({"gatewayId":GATEWAY}));
            let initial = preview();
            assert_eq!(initial["ok"], true, "{initial}");
            assert_eq!(initial["data"]["action"], "apply");
            assert!(initial["data"].get("expectedStateHash").is_none());
            let request = |evidence: &Value| json!({"gatewayId":GATEWAY,
                "expectedLayoutHash":evidence["data"]["expectedLayoutHash"],"expectedActiveOwner":null,
                "operationId":uuid::Uuid::new_v4()});
            let count = writes.lock().unwrap().len();
            let denied = request(&initial);
            let pending = call("gateway_layout_apply", denied.clone());
            assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
            decide(&denied, &pending, false);
            assert_eq!(status(&denied)["data"]["state"], "rejected");
            assert_eq!(writes.lock().unwrap().len(), count);
            let stale = request(&initial);
            let pending = call("gateway_layout_apply", stale.clone());
            state.lock().unwrap()["revision"] = json!(200);
            decide(&stale, &pending, true);
            assert_eq!(status(&stale)["data"]["state"], "stale");
            assert_eq!(writes.lock().unwrap().len(), count);
            let approved = request(&preview());
            let pending = call("gateway_layout_apply", approved.clone());
            assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
            decide(&approved, &pending, true);
            let completed = status(&approved);
            assert_eq!(completed["data"]["state"], "completed", "{completed}");
            let result = &completed["data"]["result"]["data"];
            assert_eq!(result["gatewayId"], GATEWAY);
            assert_eq!(result["action"], "apply");
            assert_eq!(result["needsApply"], false);
            assert_eq!(result["layoutPending"], false);
            assert_eq!(result["modules"][0]["activeSlot"], 0);
            assert_eq!(result["modules"][0]["published"], true);
            assert_eq!(result["modules"][0]["profileMatch"], true);
            assert_eq!(writes.lock().unwrap()[count], json!({"action":"apply","moduleId":null}));
            assert_eq!(call("gateway_layout_apply", approved), completed["data"]["result"]);
            assert_eq!(writes.lock().unwrap().len(), count + 1);
        } else {
            assert_eq!(call("gateway_layout_preview", json!({"gatewayId":GATEWAY}))["ok"], false);
        }
        server.shutdown();
    }
}
