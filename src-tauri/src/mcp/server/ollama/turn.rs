use super::*;
use crate::mcp::{chat_completions, provider_http};
use std::time::Duration;

#[derive(Clone)]
pub(in crate::mcp) enum Transport {
    Ollama(u16),
    ChatCompletions(Arc<chat_completions::Connection>),
}

struct Message {
    content: String,
    tool_calls: Vec<Call>,
    assistant: Value,
}

struct Call {
    id: Option<String>,
    name: String,
    arguments: Map<String, Value>,
}

impl Transport {
    async fn open(&self, body: Value) -> Result<reqwest::Response, String> {
        match self {
            Self::Ollama(port) => {
                let (url, body) = stream::chat_request(*port, body)?;
                let response = provider_http::client(Duration::from_secs(30))?
                    .post(url)
                    .header("Accept", stream::NDJSON_MEDIA_TYPE)
                    .json(&body)
                    .send()
                    .await
                    .map_err(|_| "The local Ollama chat request failed.")?;
                if response.status() != 200 {
                    return Err("The local Ollama chat request failed.".into());
                }
                let media_type = response
                    .headers()
                    .get("Content-Type")
                    .and_then(|value| value.to_str().ok());
                stream::require_stream_type(media_type)?;
                Ok(response)
            }
            Self::ChatCompletions(connection) => connection.open(body).await,
        }
    }

    async fn exchange(
        &self,
        run: &AssistantRun,
        body: Value,
        observer: impl FnMut(&str, bool) -> Result<(), String> + Send + 'static,
    ) -> Result<Message, String> {
        let response = tokio::select! {
            biased;
            _ = run.cancelled() => return Err(STOPPED.into()),
            response = self.open(body) => response?,
        };
        let ollama = matches!(self, Self::Ollama(_));
        provider_http::decode(run, response, move |reader| {
            if ollama {
                let reply = stream::read_stream_observed(reader, observer)?;
                let assistant = json!(&reply);
                Ok(Message {
                    content: reply.content,
                    tool_calls: reply
                        .tool_calls
                        .into_iter()
                        .map(|call| Call {
                            id: None,
                            name: call.function.name,
                            arguments: call.function.arguments,
                        })
                        .collect(),
                    assistant,
                })
            } else {
                let reply = chat_completions::read_exchange(reader, observer)?;
                let assistant = json!({
                    "role":"assistant",
                    "content":reply.content,
                    "tool_calls":reply.tool_calls.iter().map(|call| json!({
                        "id":call.id,
                        "type":"function",
                        "function":{"name":call.name,"arguments":Value::Object(call.arguments.clone()).to_string()}
                    })).collect::<Vec<_>>(),
                });
                Ok(Message {
                    content: reply.content,
                    tool_calls: reply
                        .tool_calls
                        .into_iter()
                        .map(|call| Call {
                            id: Some(call.id),
                            name: call.name,
                            arguments: call.arguments,
                        })
                        .collect(),
                    assistant,
                })
            }
        }).await
    }

    fn tool_result(&self, id: Option<&str>, name: &str, content: String) -> Value {
        match self {
            Self::Ollama(_) => json!({"role":"tool","tool_name":name,"content":content}),
            Self::ChatCompletions(_) => json!({"role":"tool","tool_call_id":id,"content":content}),
        }
    }
}

impl Server {
    pub(super) async fn run_assistant(
        self: &Arc<Self>,
        run: &AssistantRun,
        transport: Transport,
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
            let mut body = json!({
                "model":model, "stream":true, "messages":messages,
                "tools":tools.values().collect::<Vec<_>>(),
            });
            if matches!(transport, Transport::ChatCompletions(_)) {
                body["store"] = json!(false);
            }
            if serde_json::to_vec(&body).map_or(true, |bytes| bytes.len() > MAX_HISTORY_BYTES) {
                return Err("The local assistant reached its conversation size limit.".into());
            }
            progress.round_started()?;
            let mut observer = progress.clone();
            let permit = self
                .provider_exchanges
                .clone()
                .try_acquire_owned()
                .map_err(|_| {
                    "Provider connections from earlier turns are still closing. Try again shortly."
                })?;
            let reply = transport
                .exchange(run, body, move |text, done| observer.text(text, done))
                .await;
            drop(permit);
            let reply = match reply {
                Ok(reply) => reply,
                Err(error) => {
                    progress.flush_text()?;
                    return Err(error);
                }
            };
            self.check_provider_run(run).map_err(|_| STOPPED)?;
            if reply.tool_calls.is_empty() {
                answer.text = reply.content;
                return Ok(());
            }
            messages.push(reply.assistant);
            let offered: Vec<_> = tools.keys().cloned().collect();
            for (index, call) in reply.tool_calls.into_iter().enumerate() {
                self.check_provider_run(run).map_err(|_| STOPPED)?;
                let name = call.name;
                let arguments = call.arguments;
                let call_id = call.id;
                let selected = offered.contains(&name);
                let mut finished_operation = None;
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
                                call_id: call_id
                                    .clone()
                                    .unwrap_or_else(|| format!("ollama-{round}-{index}")),
                                name: name.clone(),
                                arguments,
                            },
                        )
                        .await;
                    if crate::mcp_tools::is_mutation(&name) {
                        finished_operation = self.record_ollama_operation(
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
                    progress.tool_finished(&name, operation_state(&result), finished_operation.as_deref())?;
                }
                let mut content = result.to_string();
                if content.len() > MAX_TOOL_RESULT_BYTES {
                    content = json!({"ok":false,"operationId":result["operationId"],
                        "error":"This result is too large for the local assistant. Use a smaller inspection page or check the original operation."}).to_string();
                }
                messages.push(transport.tool_result(call_id.as_deref(), &name, content));
            }
        }
        Err("The local assistant reached its tool round limit.".into())
    }
}

#[cfg(test)]
#[path = "turn_tests.rs"]
mod tests;
