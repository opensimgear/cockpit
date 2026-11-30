use super::super::{tests as transport_tests, SettingsUpdate};
use super::*;
use crate::{gateways::GatewayManager, mcp::RunProvider};
use serde_json::json;

struct ParityFixture {
    server: Arc<Server>,
    run: AssistantRun,
    endpoint: String,
    token: String,
    provider: bool,
}

impl ParityFixture {
    fn new(document: &Value, provider: bool) -> Self {
        let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
        let seeded = server.manager.request(json!({
            "command":"profile_editor_save", "clientId":"parity-desktop-seed",
            "document":document, "expectedRevision":null, "assignments":[]
        }));
        assert_eq!(seeded["ok"], true, "{seeded}");
        let credential = server
            .create_credential("Parity peer".into(), "write".into(), 0)
            .unwrap();
        let token = credential["token"].as_str().unwrap().to_owned();
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        drop(socket);
        server
            .configure(SettingsUpdate {
                expected_settings_revision: 1,
                enabled: true,
                port,
            })
            .unwrap();
        let run = server
            .start_assistant_run(RunProvider::ManagedAcp, 170)
            .unwrap();
        Self {
            server,
            run,
            endpoint: format!("http://127.0.0.1:{port}/mcp"),
            token,
            provider,
        }
    }

    async fn call_route(&self, provider: bool, name: &str, args: Value) -> Value {
        if provider {
            let call_id = uuid::Uuid::new_v4().to_string();
            let result = self
                .server
                .call_assistant_provider(
                    &self.run,
                    ProviderToolCall {
                        call_id: call_id.clone(),
                        name: name.into(),
                        arguments: args.as_object().unwrap().clone(),
                    },
                )
                .await
                .unwrap();
            assert_eq!(result.call_id, call_id);
            assert_eq!(result.run, self.run.identity());
            result.result
        } else {
            let result = transport_tests::request(
                &self.endpoint,
                Some(&self.token),
                json!({
                    "jsonrpc":"2.0", "id":1, "method":"tools/call",
                    "params":{"name":name,"arguments":args}
                }),
            )
            .unwrap()
            .into_json::<Value>()
            .unwrap();
            assert!(
                result["result"]["structuredContent"].is_object(),
                "{result}"
            );
            result["result"]["structuredContent"].clone()
        }
    }

    async fn call(&self, name: &str, args: Value) -> Value {
        self.call_route(self.provider, name, args).await
    }

    fn caller(&self, provider: bool) -> Caller {
        if provider {
            self.run.clone().into()
        } else {
            let generation = self.server.state.lock().unwrap().generation;
            self.server
                .authenticate(&self.token, generation)
                .unwrap()
                .into()
        }
    }

    fn decide(&self, provider: bool, args: &Value, proposal: &Value, approved: bool) {
        let caller = self.caller(provider);
        let authority = self
            .server
            .manager
            .mcp_approval_authorization(&mcp_tools::native_client(&caller.client_key()))
            .unwrap();
        self.server.resolve_approval(
            caller,
            authority,
            args["operationId"].as_str().unwrap(),
            proposal["data"]["proposalId"].as_str().unwrap(),
            approved,
        );
    }

    fn native_get(&self, id: &Value) -> Value {
        self.server.manager.request(json!({
            "command":"profile_assignments_get", "clientId":"parity-desktop-readback", "id":id
        }))
    }

    async fn assert_unchanged(&self, id: &Value, baseline: &Value) {
        let native = self.native_get(id);
        assert_eq!(native["ok"], true, "{native}");
        assert_eq!(
            native["state"]["profiles"]["document"],
            baseline["state"]["profiles"]["document"]
        );
        let read = self.call("profile_get", json!({"id":id})).await;
        assert_eq!(read["ok"], true, "{read}");
        assert_eq!(read["data"], native["state"]["profiles"]);
    }
}

#[tokio::test]
async fn provider_and_external_http_share_profile_approval_and_native_readback_contract() {
    // Both independent native stores start with the exact same target, revision,
    // and document, so neither route benefits from the other's deletion.
    let document =
        serde_json::to_value(osg_profiles::new_document("Parity approval target").unwrap())
            .unwrap();
    let id = document["id"].clone();
    let http = ParityFixture::new(&document, false);
    let provider = ParityFixture::new(&document, true);
    let fixtures = [&http, &provider];
    let baseline = http.native_get(&id);
    assert_eq!(baseline["ok"], true, "{baseline}");
    assert!(baseline["state"]["profiles"]["document"]["revision"].is_u64());
    assert_eq!(
        provider.native_get(&id)["state"]["profiles"]["document"],
        baseline["state"]["profiles"]["document"]
    );

    let denied_args = json!({
        "id":id, "expectedRevision":baseline["state"]["profiles"]["document"]["revision"],
        "operationId":uuid::Uuid::new_v4()
    });
    for fixture in fixtures {
        fixture.assert_unchanged(&id, &baseline).await;
        let pending = fixture.call("profile_delete", denied_args.clone()).await;
        assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
        assert_eq!(
            fixture.call("profile_delete", denied_args.clone()).await,
            pending
        );
        fixture.assert_unchanged(&id, &baseline).await;

        // The other authenticated route cannot inspect or approve this receipt.
        let hidden = fixture
            .call_route(
                !fixture.provider,
                "operation_status",
                json!({"operationId":denied_args["operationId"]}),
            )
            .await;
        assert_eq!(hidden["error"]["code"], "operation_unknown", "{hidden}");
        fixture.decide(!fixture.provider, &denied_args, &pending, true);
        fixture.assert_unchanged(&id, &baseline).await;
        assert_eq!(
            fixture.call("profile_delete", denied_args.clone()).await,
            pending
        );

        fixture.decide(fixture.provider, &denied_args, &pending, false);
        let denied = fixture.call("profile_delete", denied_args.clone()).await;
        assert_eq!(denied["error"]["code"], "approval_rejected", "{denied}");
        fixture.assert_unchanged(&id, &baseline).await;
        // A late approval cannot revive the denied operation.
        fixture.decide(fixture.provider, &denied_args, &pending, true);
        assert_eq!(
            fixture.call("profile_delete", denied_args.clone()).await,
            denied
        );
        fixture.assert_unchanged(&id, &baseline).await;
    }

    let mut approved_args = denied_args;
    approved_args["operationId"] = json!(uuid::Uuid::new_v4());
    let http_pending = http.call("profile_delete", approved_args.clone()).await;
    let provider_pending = provider.call("profile_delete", approved_args.clone()).await;
    assert_eq!(http_pending["data"]["state"], "awaiting-approval");
    assert_eq!(provider_pending["data"]["state"], "awaiting-approval");
    assert_ne!(
        http_pending["data"]["proposalId"],
        provider_pending["data"]["proposalId"]
    );

    // Even the correct caller must approve its exact proposal, not a peer's.
    http.decide(http.provider, &approved_args, &provider_pending, true);
    provider.decide(provider.provider, &approved_args, &http_pending, true);
    for fixture in fixtures {
        fixture.assert_unchanged(&id, &baseline).await;
    }
    http.decide(http.provider, &approved_args, &http_pending, true);
    provider.decide(provider.provider, &approved_args, &provider_pending, true);
    let http_result = http.call("profile_delete", approved_args.clone()).await;
    let provider_result = provider.call("profile_delete", approved_args.clone()).await;
    assert_eq!(http_result["ok"], true, "{http_result}");
    assert_eq!(provider_result["ok"], true, "{provider_result}");
    assert_eq!(http_result["operationId"], provider_result["operationId"]);
    for fixture in fixtures {
        assert_eq!(fixture.native_get(&id)["ok"], false);
        assert_eq!(
            fixture.call("profile_get", json!({"id":id})).await["ok"],
            false
        );
        let replay = fixture.call("profile_delete", approved_args.clone()).await;
        assert_eq!(
            replay,
            if fixture.provider {
                provider_result.clone()
            } else {
                http_result.clone()
            }
        );
    }
    let http_profiles = http.call("profiles_list", json!({})).await;
    let provider_profiles = provider.call("profiles_list", json!({})).await;
    assert_eq!(http_profiles["ok"], true, "{http_profiles}");
    assert_eq!(
        http_profiles["data"]["profiles"],
        provider_profiles["data"]["profiles"]
    );
    for fixture in fixtures {
        fixture.server.shutdown();
    }
}
