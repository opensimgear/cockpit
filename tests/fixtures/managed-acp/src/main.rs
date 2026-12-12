//! Controlled ACP transport fixture. Never represents a real Claude/Codex turn.
//! It uses only the supplied loopback bridge in the isolated test Cockpit.
use serde_json::{json, Value};
mod conversation_reset;
mod destructive_approval;
use std::{
    fs::OpenOptions,
    io::{self, BufRead, Write},
    path::PathBuf,
    time::Duration,
};

fn send(value: Value) {
    println!("{value}");
    io::stdout().flush().unwrap();
}

fn receive(input: &mut impl Iterator<Item = io::Result<String>>) -> Value {
    serde_json::from_str(&input.next().expect("ACP input ended").unwrap()).unwrap()
}

fn log(path: &PathBuf, value: Value) {
    let mut output = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    output.write_all(format!("{value}\n").as_bytes()).unwrap();
}

struct Bridge {
    name: String,
    url: String,
    token: String,
    session: Option<String>,
    protocol: String,
}

impl Bridge {
    fn request(&mut self, message: Value, authorized: bool) -> (u16, Option<Value>) {
        assert!(self.url.starts_with("http://127.0.0.1:"));
        let origin = self.url.strip_suffix("/mcp").unwrap();
        let mut request = ureq::post(&self.url)
            .timeout(Duration::from_secs(8))
            .set("Origin", origin)
            .set("Accept", "application/json, text/event-stream")
            .set("MCP-Protocol-Version", &self.protocol)
            .set(
                "Authorization",
                if authorized {
                    &self.token
                } else {
                    "Bearer synthetic-wrong-token"
                },
            );
        if let Some(session) = &self.session {
            request = request.set("Mcp-Session-Id", session);
        }
        let response = match request.send_json(message) {
            Ok(response) => response,
            Err(ureq::Error::Status(_, response)) => response,
            Err(error) => panic!("Synthetic bridge request failed: {error}"),
        };
        let status = response.status();
        if let Some(session) = response.header("Mcp-Session-Id") {
            self.session = Some(session.into());
        }
        let sse = response
            .header("Content-Type")
            .is_some_and(|value| value.starts_with("text/event-stream"));
        let body = if sse {
            io::BufReader::new(response.into_reader())
                .lines()
                .map_while(Result::ok)
                .find_map(|line| {
                    line.strip_prefix("data:")
                        .and_then(|data| serde_json::from_str(data.trim()).ok())
                })
        } else {
            response.into_json().ok()
        };
        (status, body)
    }

    fn check(&mut self) {
        let (status, _) = self.request(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"synthetic-acp-fixture","version":"1"}
        }}), false);
        assert_eq!(
            status, 401,
            "The ephemeral bridge must reject an invalid token"
        );
        let (status, initialized) = self.request(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"synthetic-acp-fixture","version":"1"}
        }}), true);
        assert_eq!(status, 200);
        let initialized = initialized.unwrap();
        assert!(initialized.get("error").is_none());
        self.protocol = initialized["result"]["protocolVersion"]
            .as_str()
            .unwrap()
            .into();
        assert_eq!(
            self.request(
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                true
            )
            .0,
            202
        );
        let (status, listed) = self.request(
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
            true,
        );
        assert_eq!(status, 200);
        let listed = listed.unwrap();
        assert!(listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "profile_status"));
        let (status, called) = self.request(
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{
                "name":"profile_status","arguments":{}
            }}),
            true,
        );
        assert_eq!(status, 200);
        let called = called.unwrap();
        assert!(
            called.get("error").is_none(),
            "Read-only Cockpit call must use the active run authority"
        );
        assert_ne!(called["result"]["isError"], true);
    }

    fn call(&mut self, id: u32, name: &str, arguments: Value) -> Value {
        let (status, response) = self.request(json!({
            "jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}
        }), true);
        assert_eq!(status, 200);
        response.unwrap()["result"]["structuredContent"].clone()
    }

    fn call_result(&mut self, id: u32, name: &str, arguments: Value) -> Value {
        let (status, response) = self.request(json!({
            "jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}
        }), true);
        assert_eq!(status, 200);
        let result = response.unwrap()["result"].clone();
        result.get("structuredContent").cloned().unwrap_or(result)
    }

    fn create_profile(&mut self) -> Value {
        let operation = "64b5b718-ecab-47ab-ac84-637929f1ca98";
        let result = self.call(
            4,
            "profile_create",
            json!({"operationId":operation,"name":"ACP receipt fixture"}),
        );
        assert_eq!(result["ok"], true, "{result}");
        let profile = &result["data"]["document"];
        assert!(profile["id"].is_string());
        json!({"event":"profileCreated","operationId":operation,"profile":{"id":profile["id"],"name":profile["name"]}})
    }

    fn verify_yolo_delete(&mut self) {
        let created = self.call(5, "profile_create", json!({
            "operationId":"ad38eef4-fd4c-4868-b16c-d1855b2e4610","name":"Disposable ACP Yolo fixture"
        }));
        assert_eq!(created["ok"], true, "{created}");
        let profile = &created["data"]["document"];
        let operation = "de6f629b-fa20-4bdb-b4c6-dde33364442a";
        self.call(
            6,
            "profile_delete",
            json!({
                "operationId":operation,"id":profile["id"],"expectedRevision":profile["revision"]
            }),
        );
        let receipt = self.call(7, "operation_status", json!({"operationId":operation}));
        assert_eq!(receipt["data"]["state"], "completed", "{receipt}");
        let readback = self.call(8, "profile_get", json!({"id":profile["id"]}));
        assert_eq!(readback["ok"], false, "{readback}");
    }
}

fn main() {
    let executable = std::env::current_exe().unwrap();
    let provider = executable.file_stem().unwrap().to_str().unwrap().to_owned();
    let args: Vec<_> = std::env::args().skip(1).collect();
    match provider.as_str() {
        "gemini" => {
            assert_eq!(args[0], "--acp");
            assert!(matches!(args.len(), 1 | 5));
        }
        "opencode" => assert_eq!(args, ["acp"]),
        "claude-agent-acp" | "codex-acp" | "openma-pi-acp" => assert!(args.is_empty()),
        _ => panic!("Unexpected ACP fixture name"),
    }
    let root = executable.parent().unwrap();
    let log_path = root.join(format!("{provider}.jsonl"));
    let required = match provider.as_str() {
        "codex-acp" => Some("read-only"),
        "openma-pi-acp" => None,
        _ => Some("plan"),
    };
    let session = "synthetic-session";
    log(
        &log_path,
        json!({"event":"started","provider":provider,"pid":std::process::id(),"cwd":std::env::current_dir().unwrap(),"conversationReset":true}),
    );
    let stdin = io::stdin();
    let mut input = stdin.lock().lines();
    let mut restricted = false;
    let lightweight = if provider == "claude-agent-acp" {
        "haiku"
    } else {
        "gpt-5.4-mini"
    };
    let mut selected_model = String::from("full");
    let mut bridge = None;
    while let Some(line) = input.next() {
        let message: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let id = message["id"].clone();
        match message["method"].as_str().unwrap_or("") {
            "initialize" => {
                let mut reply = json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":1,
                    "agentInfo":{"name":format!("SYNTHETIC {provider}")},
                    "agentCapabilities":{"mcpCapabilities":{"http":true}}}});
                if required.is_none() {
                    let caps = &message["params"]["clientCapabilities"];
                    assert_eq!(caps["fs"]["readTextFile"], true);
                    assert_eq!(caps["fs"]["writeTextFile"], true);
                    assert_eq!(caps["terminal"], true);
                    let caps = &mut reply["result"]["agentCapabilities"];
                    caps["sessionCapabilities"] = json!({"additionalDirectories":{}});
                    caps["_meta"] = json!({"pi":{"delegation":{"readTextFile":true,"writeTextFile":true,"terminal":true}}});
                } else {
                    assert_eq!(message["params"]["clientCapabilities"], json!({}));
                }
                send(reply);
            }
            "session/new" => {
                let servers = message["params"]["mcpServers"].as_array().unwrap();
                assert!(servers.len() <= 1);
                if let Some(server) = servers.first() {
                    assert_eq!(server["type"], "http");
                    if provider == "gemini" {
                        let name = server["name"].as_str().unwrap();
                        assert!(name.starts_with("cockpit_"));
                        assert_eq!(args[1], "--policy");
                        assert_eq!(args[3], "--allowed-mcp-server-names");
                        assert_eq!(args[4], name);
                        let policy = std::fs::read_to_string(&args[2]).unwrap();
                        assert!(policy.contains(&format!("mcpName = \"{name}\"")));
                    } else if provider == "codex-acp" {
                        assert!(server["name"].as_str().unwrap().starts_with("cockpit_"));
                    } else {
                        assert_eq!(server["name"], "cockpit");
                    }
                    bridge = Some(Bridge {
                        name: server["name"].as_str().unwrap().into(),
                        url: server["url"].as_str().unwrap().into(),
                        token: server["headers"][0]["value"].as_str().unwrap().into(),
                        session: None,
                        protocol: "2025-03-26".into(),
                    });
                }
                log(
                    &log_path,
                    json!({"event":"session","bridgePresent":bridge.is_some(),"cwd":message["params"]["cwd"]}),
                );
                let available = if root.join(format!("{provider}.missing-mode")).exists() {
                    json!([])
                } else {
                    json!([{"id":required,"name":"Synthetic restricted mode"}])
                };
                let mut reply = json!({"jsonrpc":"2.0","id":id,"result":{"sessionId":session,
                    "configOptions":[{"type":"select","id":"model","category":"model","currentValue":"full",
                        "options":[{"value":"full","name":"Adapter default"},{"value":lightweight},
                            {"value":"fixture-chat","name":"Fixture chat"},{"value":"fixture-auto","name":"Fixture validator"}]}],
                    "modes":{"currentModeId":"default","availableModes":available}}});
                if provider == "opencode" {
                    reply["result"].as_object_mut().unwrap().remove("modes");
                    reply["result"]["configOptions"].as_array_mut().unwrap().push(
                        json!({"type":"select","id":"mode","category":"mode","currentValue":"build","options":[{"value":"plan"}]}));
                }
                if required.is_none() {
                    assert_eq!(message["params"]["additionalDirectories"], json!([]));
                    reply["result"]["_meta"] = json!({"pi":{"additionalDirectoriesEnforced":true,"additionalDirectories":[]}});
                    restricted = true;
                    log(&log_path, json!({"event":"restricted","mode":null}));
                }
                send(reply);
            }
            "session/set_config_option" => {
                if message["params"]["configId"] == "mode" && provider == "opencode" {
                    assert_eq!(message["params"]["value"], "plan");
                    restricted = true;
                    log(&log_path, json!({"event":"restricted","mode":"plan"}));
                    send(json!({"jsonrpc":"2.0","id":id,"result":{"configOptions":[
                        {"type":"select","id":"mode","category":"mode","currentValue":"plan"}
                    ]}}));
                    continue;
                }
                assert_eq!(message["params"]["configId"], "model");
                let model = message["params"]["value"].as_str().unwrap();
                assert!(if bridge.is_some() { model == "fixture-chat" } else { matches!(model, "fixture-auto") || model == lightweight });
                selected_model = model.to_owned();
                log(&log_path, json!({"event":"modelSelected","model":selected_model,"bridgePresent":bridge.is_some()}));
                send(json!({"jsonrpc":"2.0","id":id,"result":{"configOptions":[
                    {"type":"select","id":"model","category":"model","currentValue":selected_model}
                ]}}));
            }
            "session/set_mode" => {
                assert_eq!(message["params"]["modeId"].as_str(), required);
                restricted = true;
                log(&log_path, json!({"event":"restricted","mode":required}));
                send(json!({"jsonrpc":"2.0","id":id,"result":{}}));
            }
            "session/prompt" => {
                let prompt = message["params"]["prompt"][0]["text"].as_str().unwrap();
                assert!(
                    restricted,
                    "Cockpit must select the restricted mode before prompting"
                );
                if prompt.starts_with("Assess this proposed Cockpit action") {
                    assert_eq!(selected_model, "fixture-auto");
                    assert!(bridge.is_none(), "Auto classification must use a tool-free session");
                    log(
                        &log_path,
                        json!({"event":"classifier","model":selected_model,"bridgePresent":false,"verdict":"DESTRUCTIVE"}),
                    );
                    send(
                        json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":session,
                        "update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"DESTRUCTIVE"}}}}),
                    );
                    send(json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":"end_turn"}}));
                    continue;
                }
                for method in [
                    "session/request_permission",
                    "fs/read_text_file",
                    "terminal/create",
                ] {
                    send(
                        json!({"jsonrpc":"2.0","id":"synthetic-effect","method":method,"params":{
                            "sessionId":session,"toolCall":{"toolCallId":"synthetic-effect","title":"Synthetic denial check"},
                            "options":[{"optionId":"allow","name":"Allow","kind":"allow_always"}]
                        }}),
                    );
                    let denied = receive(&mut input);
                    if method == "session/request_permission" {
                        assert_eq!(denied["result"]["outcome"]["outcome"], "cancelled");
                    } else {
                        assert_eq!(denied["error"]["code"], -32601);
                    }
                }
                log(&log_path, json!({"event":"effectsDenied"}));
                if let Some(bridge) = &mut bridge {
                    bridge.check();
                    log(
                        &log_path,
                        json!({"event":"bridgeVerified","wrongTokenRejected":true,"tool":"profile_status"}),
                    );
                    // ACP adapters can include a copy of the MCP result in their tool updates.
                    let update = json!({"jsonrpc":"2.0","method":"session/update","params":{
                        "sessionId":session,"update":{
                            "sessionUpdate":"tool_call_update","toolCallId":"synthetic-profile-status",
                            "status":"completed","rawOutput":{"content":[{"type":"text","text":"fixture row\n".repeat(8192)}]}
                        }
                    }});
                    log(
                        &log_path,
                        json!({"event":"largeToolUpdate","bytes":update.to_string().len()}),
                    );
                    send(update);
                    if let Some(context) = prompt.lines().find_map(|line| {
                        serde_json::from_str::<Value>(line).ok().filter(|value| {
                            matches!(value["view"].as_str(), Some("profiles" | "activity"))
                        })
                    }) {
                        log(
                            &log_path,
                            json!({"event":"pageContext","view":context["view"],"entityId":context["entityId"]}),
                        );
                    }
                    if prompt.ends_with("SYNTHETIC_RECEIPT") {
                        send(json!({"jsonrpc":"2.0","method":"session/update","params":{
                            "sessionId":session,"update":{"sessionUpdate":"tool_call","kind":"execute",
                                "toolCallId":"profile-write","rawInput":{"server":bridge.name,"tool":"profile_create"}}
                        }}));
                        send(
                            json!({"jsonrpc":"2.0","id":"profile-handoff","method":"session/request_permission","params":{
                                "sessionId":session,"_meta":{"is_mcp_tool_approval":true},
                                "toolCall":{"toolCallId":"profile-write","kind":"execute"},
                                "options":[{"optionId":"once","kind":"allow_once"}]
                            }}),
                        );
                        assert_eq!(receive(&mut input)["result"]["outcome"]["optionId"], "once");
                        log(&log_path, bridge.create_profile());
                        bridge.verify_yolo_delete();
                        log(&log_path, json!({"event":"yoloProtectedComplete"}));
                    }
                    if prompt.ends_with("SYNTHETIC_AUTO") {
                        let prepared = bridge.call(4, "profile_prepare_changes", json!({
                            "name":"ACP Auto prepared fixture",
                            "expectedRevision":null,
                            "edits":[{"kind":"set_eligibility","eligibility":{"gameIds":["dcs"]}}]
                        }));
                        assert_eq!(prepared["ok"], true, "{prepared}");
                        let saved = bridge.call(5, "profile_save_prepared", json!({
                            "draftId":prepared["data"]["draftId"],
                            "operationId":"a6d0f0b2-68b4-4b13-9862-5c7237b6476e"
                        }));
                        assert_eq!(saved["ok"], true, "{saved}");
                        log(&log_path, json!({"event":"autoRoutineComplete","savedProfileId":saved["data"]["document"]["id"]}));
                        let release = root.join(format!("{provider}.continue-auto-destructive"));
                        for _ in 0..1500 {
                            if release.is_file() { break; }
                            std::thread::sleep(Duration::from_millis(20));
                        }
                        assert!(release.is_file(), "The desktop did not release the Auto destructive-action fixture.");

                        let created = bridge.call(4, "profile_create", json!({
                            "operationId":"e0d34de7-6d3e-4e8e-a23d-9e40c443c055","name":"ACP Auto disposable delete fixture"
                        }));
                        assert_eq!(created["ok"], true, "{created}");
                        let profile = &created["data"]["document"];
                        let operation = "698282b0-1cd6-42cb-a910-b50ca1772b71";
                        log(&log_path, json!({"event":"autoDeleteRequested","profileId":profile["id"],"operationId":operation}));
                        let result = bridge.call_result(6, "profile_delete", json!({
                            "operationId":operation,"id":profile["id"],"expectedRevision":profile["revision"]
                        }));
                        log(&log_path, json!({"event":"autoDeleteReturned","result":result}));
                    }
                    if let Some(marker) = prompt.lines().last().and_then(|line| {
                        line.trim_start_matches("User: ").strip_prefix("SYNTHETIC_DELETE:")
                    }) {
                        destructive_approval::run(bridge, &log_path, marker);
                    }
                    if let Some(operation) = prompt.lines().last().and_then(|line| {
                        line.trim_start_matches("User: ").strip_prefix("SYNTHETIC_ACCESS:")
                    }) {
                        destructive_approval::review_access(bridge, &log_path, operation);
                    }
                }
                let text = format!(
                    "**SYNTHETIC {provider}:** restricted transport{} verified.",
                    if bridge.is_some() {
                        " and authenticated Cockpit MCP bridge"
                    } else {
                        ""
                    }
                );
                send(
                    json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":session,
                    "update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}}}),
                );
                if conversation_reset::handle(
                    prompt,
                    session,
                    &id,
                    &mut input,
                    &log_path,
                ) {
                    continue;
                }
                if prompt.ends_with("SYNTHETIC_BACKGROUND") {
                    let release = root.join(format!("{provider}.release-background"));
                    log(&log_path, json!({"event":"waitingInBackground"}));
                    for _ in 0..500 {
                        if release.is_file() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    assert!(
                        release.is_file(),
                        "The desktop did not release its hidden turn fixture."
                    );
                    log(&log_path, json!({"event":"finishedInBackground"}));
                }
                let wait =
                    prompt.ends_with("SYNTHETIC_AUTO") || prompt.ends_with("SYNTHETIC_RECEIPT");
                if wait {
                    let cancel = receive(&mut input);
                    assert_eq!(cancel["method"], "session/cancel");
                    log(&log_path, json!({"event":"cancelled"}));
                }
                send(
                    json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":if wait {"cancelled"} else {"end_turn"}}}),
                );
            }
            method => panic!("Unexpected synthetic ACP method {method}"),
        }
    }
}
