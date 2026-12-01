use super::*;

impl Server {
    pub(super) async fn run_ollama(
        self: &Arc<Self>,
        run: &AssistantRun,
        port: u16,
        model: &str,
        prompt: &str,
        history: &[HistoryTurn],
        answer: &mut Answer,
        mut progress: progress::Reporter,
    ) -> Result<(), String> {
        let mut tools = BTreeMap::new();
        for name in ["profile_status", "profiles_list"] {
            self.offer_tool(run, &mut tools, name)?;
        }
        tools.insert(DISCOVER.into(), json!({
            "type":"function","function":{
                "name":DISCOVER,
                "description":"List Cockpit tools by name prefix, or request an exact tool name to add its definition to the next round.",
                "parameters":{"type":"object","additionalProperties":false,"properties":{
                    "prefix":{"type":"string"},"offset":{"type":"integer","minimum":0},
                    "name":{"type":"string"}
                }}
            }
        }));
        let mut messages = vec![
            json!({"role":"system","content":"You help configure OpenSimGear Cockpit. Discover tools with cockpit_tools. Generate a fresh lowercase UUID for new operations when required. Report pending approvals and uncertain receipts as such. Read native state to verify a change."}),
        ];
        for turn in history {
            messages.push(json!({"role":"user","content":turn.prompt}));
            messages.push(json!({"role":"assistant","content":turn.text}));
        }
        messages.push(json!({"role":"user","content":prompt}));
        for round in 0..MAX_ROUNDS {
            self.check_provider_run(run).map_err(|_| STOPPED)?;
            let body = json!({
                "model":model, "stream":true, "messages":messages,
                "tools":tools.values().collect::<Vec<_>>(),
            });
            if serde_json::to_vec(&body).map_or(true, |bytes| bytes.len() > MAX_HISTORY_BYTES) {
                return Err("The local assistant reached its conversation size limit.".into());
            }
            progress.round_started()?;
            let mut observer = progress.clone();
            let reply = tauri::async_runtime::spawn_blocking(move || {
                stream::exchange_observed(port, body, |text, done| observer.text(text, done))
            })
            .await
            .map_err(|_| "The local assistant worker stopped.")??;
            self.check_provider_run(run).map_err(|_| STOPPED)?;
            if reply.tool_calls.is_empty() {
                answer.text = reply.content;
                return Ok(());
            }
            messages.push(json!(&reply));
            let offered: Vec<_> = tools.keys().cloned().collect();
            for (index, call) in reply.tool_calls.into_iter().enumerate() {
                self.check_provider_run(run).map_err(|_| STOPPED)?;
                let name = call.function.name;
                let arguments = call.function.arguments;
                let selected = offered.contains(&name);
                if selected {
                    progress.tool_started(&name, None)?;
                }
                let result = if !selected {
                    json!({"ok":false,"error":"Add the exact tool name with cockpit_tools before calling it."})
                } else if name == DISCOVER {
                    self.discover_ollama_tool(run, &mut tools, &arguments)
                } else {
                    let operation_id = arguments
                        .get("operationId")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let reply = self
                        .call_assistant_provider(
                            run,
                            ProviderToolCall {
                                call_id: format!("ollama-{round}-{index}"),
                                name: name.clone(),
                                arguments,
                            },
                        )
                        .await;
                    if crate::mcp_tools::is_mutation(&name) {
                        self.record_ollama_operation(
                            run,
                            &mut answer.operations,
                            &name,
                            operation_id,
                            &reply,
                        );
                    }
                    if reply
                        .as_ref()
                        .is_err_and(|error| !matches!(error, ProviderToolError::Retired))
                    {
                        progress.tool_finished(&name, "failed", None)?;
                    }
                    reply
                        .map_err(|error| match error {
                            ProviderToolError::Retired => STOPPED,
                            ProviderToolError::Capacity => {
                                "The local assistant reached its tool call limit."
                            }
                            _ => "Cockpit rejected the local assistant tool request.",
                        })?
                        .result
                };
                if selected {
                    progress.tool_finished(&name, operation_state(&result), None)?;
                }
                let mut content = result.to_string();
                if content.len() > MAX_TOOL_RESULT_BYTES {
                    content = json!({"ok":false,"operationId":result["operationId"],
                        "error":"This result is too large for the local assistant. Use a smaller inspection page or check the original operation."}).to_string();
                }
                messages.push(json!({"role":"tool","tool_name":name,"content":content}));
            }
        }
        Err("The local assistant reached its tool round limit.".into())
    }
}
