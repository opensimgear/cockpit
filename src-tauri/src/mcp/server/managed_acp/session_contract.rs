use super::super::NativeProvider;
use serde_json::{json, Value};
use std::collections::BTreeSet;

const RESTRICTED_MODE: &str =
    "The installed ACP adapter does not advertise the required restricted mode.";
const PI_BOUNDARY: &str =
    "The Pi ACP adapter must support delegated host tools and a verified workspace boundary.";

pub(super) fn capabilities(provider: Option<NativeProvider>) -> Value {
    if provider == Some(NativeProvider::Pi) {
        json!({"fs":{"readTextFile":true,"writeTextFile":true},"terminal":true})
    } else {
        json!({})
    }
}

pub(super) fn validate_initialize(
    provider: Option<NativeProvider>,
    initialized: &Value,
) -> Result<(), &'static str> {
    if provider != Some(NativeProvider::Pi) {
        return Ok(());
    }
    let capabilities = &initialized["agentCapabilities"];
    let delegation = &capabilities["_meta"]["pi"]["delegation"];
    if !capabilities["sessionCapabilities"]["additionalDirectories"].is_object()
        || !["readTextFile", "writeTextFile", "terminal"]
            .into_iter()
            .all(|key| delegation[key] == true)
    {
        return Err(PI_BOUNDARY);
    }
    Ok(())
}

pub(super) fn session_params(
    provider: Option<NativeProvider>,
    cwd: &str,
    mcp_servers: Value,
) -> Value {
    let mut params = json!({"cwd":cwd,"mcpServers":mcp_servers});
    if provider == Some(NativeProvider::Pi) {
        params["additionalDirectories"] = json!([]);
    }
    params
}

pub(super) fn validate_session(
    provider: Option<NativeProvider>,
    session: &Value,
) -> Result<(), &'static str> {
    if provider != Some(NativeProvider::Pi) {
        return Ok(());
    }
    let pi = &session["_meta"]["pi"];
    if pi["additionalDirectoriesEnforced"] != true
        || !pi["additionalDirectories"]
            .as_array()
            .is_some_and(Vec::is_empty)
    {
        return Err(PI_BOUNDARY);
    }
    Ok(())
}

pub(super) struct ModeChange {
    pub(super) method: &'static str,
    pub(super) params: Value,
    selector: Option<String>,
}

impl ModeChange {
    pub(super) fn confirmed(&self, reply: &Value, mode: &str) -> bool {
        self.selector.as_ref().is_none_or(|selector| {
            reply["configOptions"].as_array().is_some_and(|options| {
                options.iter().any(|option| {
                    option["id"] == selector.as_str() && option["currentValue"] == mode
                })
            })
        })
    }
}

pub(super) fn restricted_mode(
    session: &Value,
    session_id: &str,
    mode: &str,
) -> Result<ModeChange, &'static str> {
    if session["modes"]["availableModes"]
        .as_array()
        .is_some_and(|modes| modes.iter().any(|entry| entry["id"] == mode))
    {
        return Ok(ModeChange {
            method: "session/set_mode",
            params: json!({"sessionId":session_id,"modeId":mode}),
            selector: None,
        });
    }
    let config = session["configOptions"]
        .as_array()
        .and_then(|options| {
            options.iter().find(|option| {
                option["type"] == "select"
                    && (option["category"] == "mode" || option["id"] == "mode")
                    && option["options"]
                        .as_array()
                        .is_some_and(|values| values.iter().any(|entry| entry["value"] == mode))
            })
        })
        .ok_or(RESTRICTED_MODE)?;
    let selector = config["id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control))
        .ok_or(RESTRICTED_MODE)?;
    Ok(ModeChange {
        method: "session/set_config_option",
        params: json!({"sessionId":session_id,"configId":selector,"value":mode}),
        selector: Some(selector.into()),
    })
}

pub(super) fn elevated_mode(update: &Value, mode: &str) -> bool {
    if update["sessionUpdate"] == "current_mode_update" {
        return update["currentModeId"].as_str() != Some(mode);
    }
    update["sessionUpdate"] == "config_option_update"
        && update["configOptions"].as_array().is_some_and(|options| {
            options.iter().any(|option| {
                (option["category"] == "mode" || option["id"] == "mode")
                    && option["currentValue"].as_str() != Some(mode)
            })
        })
}

pub(super) fn permission_outcome(
    params: &Value,
    session: Option<&str>,
    server: Option<&str>,
) -> Value {
    let mcp = &params["toolCall"]["_meta"]["gemini-cli"]["mcp"];
    if session.is_some_and(|id| params["sessionId"].as_str() == Some(id))
        && server.is_some_and(|name| mcp["server_name"].as_str() == Some(name))
        && known_cockpit_tool(&mcp["tool_name"])
    {
        return allow_once(params);
    }
    json!({"outcome":"cancelled"})
}

fn known_cockpit_tool(name: &Value) -> bool {
    name.as_str().is_some_and(|name| {
        crate::mcp_tools::assistant_tool_denial(name).is_none()
            && crate::mcp_tools::catalogue()
                .iter()
                .any(|tool| tool["name"] == name)
    })
}

fn bounded_id(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control))
}

fn allow_once(params: &Value) -> Value {
    let option = params["options"].as_array().and_then(|options| {
        options.iter().find_map(|option| {
            (option["kind"] == "allow_once")
                .then(|| bounded_id(&option["optionId"]))
                .flatten()
        })
    });
    match option {
        Some(option) => json!({"outcome":"selected","optionId":option}),
        None => json!({"outcome":"cancelled"}),
    }
}

pub(super) struct BridgePermissions<'a> {
    provider: NativeProvider,
    pub(super) server: &'a str,
    pending: BTreeSet<String>,
}

impl<'a> BridgePermissions<'a> {
    pub(super) fn new(provider: Option<NativeProvider>, server: &'a str) -> Option<Self> {
        let provider = provider?;
        matches!(provider, NativeProvider::Gemini | NativeProvider::Codex).then(|| Self {
            provider,
            server,
            pending: BTreeSet::new(),
        })
    }

    pub(super) fn observe(&mut self, message: &Value, session: &str) {
        if self.provider != NativeProvider::Codex
            || message["method"] != "session/update"
            || message.get("id").is_some()
            || message["params"]["sessionId"] != session
        {
            return;
        }
        let update = &message["params"]["update"];
        let Some(id) = bounded_id(&update["toolCallId"]) else {
            return;
        };
        if update["sessionUpdate"] == "tool_call"
            && update["kind"] == "execute"
            && update["rawInput"]["server"] == self.server
            && known_cockpit_tool(&update["rawInput"]["tool"])
            && self.pending.len() < 64
        {
            self.pending.insert(id.into());
        } else if update["sessionUpdate"] == "tool_call_update"
            && matches!(update["status"].as_str(), Some("completed" | "failed"))
        {
            self.pending.remove(id);
        }
    }

    pub(super) fn outcome(&mut self, params: &Value, session: Option<&str>) -> Value {
        if self.provider == NativeProvider::Gemini {
            return permission_outcome(params, session, Some(self.server));
        }
        if session.is_some_and(|id| params["sessionId"] == id)
            && params["_meta"]["is_mcp_tool_approval"] == true
            && params["toolCall"]["kind"] == "execute"
            && bounded_id(&params["toolCall"]["toolCallId"])
                .is_some_and(|id| self.pending.remove(id))
        {
            return allow_once(params);
        }
        json!({"outcome":"cancelled"})
    }
}
