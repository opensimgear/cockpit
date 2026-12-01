use serde_json::{json, Value};

use super::NativeProvider;

pub(super) const UNAVAILABLE: &str =
    "The ACP adapter did not offer a lightweight validation model.";

fn lightweight(provider: NativeProvider, id: &str) -> bool {
    if id.is_empty() || id.len() > 160 || id.chars().any(char::is_control) {
        return false;
    }
    let id = id.to_ascii_lowercase();
    let id = id.rsplit_once('/').map_or(id.as_str(), |(_, model)| model);
    let words = id.split(|character: char| !character.is_ascii_alphanumeric());
    match provider {
        NativeProvider::Claude => words.into_iter().any(|word| word == "haiku"),
        NativeProvider::Codex => {
            id.starts_with("gpt-")
                && words
                    .into_iter()
                    .any(|word| matches!(word, "mini" | "nano"))
        }
        NativeProvider::Gemini => {
            id.starts_with("gemini-") && words.into_iter().any(|word| word == "flash")
        }
        NativeProvider::OpenCode | NativeProvider::Pi => words
            .into_iter()
            .any(|word| matches!(word, "haiku" | "flash" | "mini" | "nano")),
    }
}

fn model_config(session: &Value) -> Option<&Value> {
    session["configOptions"].as_array()?.iter().find(|option| {
        option["type"] == "select" && (option["category"] == "model" || option["id"] == "model")
    })
}

pub(super) struct Change<'a> {
    pub(super) params: Value,
    pub(super) method: &'static str,
    selector: Option<&'a str>,
    model: &'a str,
}

impl Change<'_> {
    pub(super) fn confirmed(&self, reply: &Value) -> bool {
        self.selector.is_none_or(|selector| {
            reply["configOptions"].as_array().is_some_and(|options| {
                options
                    .iter()
                    .any(|option| option["id"] == selector && option["currentValue"] == self.model)
            })
        })
    }
}

pub(super) fn select<'a>(
    session: &'a Value,
    session_id: &str,
    provider: NativeProvider,
) -> Result<Option<Change<'a>>, &'static str> {
    let acceptable = |id: &str| lightweight(provider, id);
    if let Some(config) = model_config(session) {
        if config["currentValue"].as_str().is_some_and(acceptable) {
            return Ok(None);
        }
        // The Pi adapter saves model selection as the user's default.
        if provider == NativeProvider::Pi {
            return Err(UNAVAILABLE);
        }
        let selector = config["id"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control))
            .ok_or(UNAVAILABLE)?;
        let available = config["options"].as_array().ok_or(UNAVAILABLE)?;
        let model = available
            .iter()
            .flat_map(|entry| {
                entry["options"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or(std::slice::from_ref(entry))
            })
            .filter_map(|option| option["value"].as_str())
            .find(|id| acceptable(id))
            .ok_or(UNAVAILABLE)?;
        return Ok(Some(Change {
            params: json!({"sessionId":session_id,"configId":selector,"value":model}),
            method: "session/set_config_option",
            selector: Some(selector),
            model,
        }));
    }
    let models = &session["models"];
    if models["currentModelId"].as_str().is_some_and(acceptable) {
        return Ok(None);
    }
    if provider == NativeProvider::Pi {
        return Err(UNAVAILABLE);
    }
    let model = models["availableModels"]
        .as_array()
        .ok_or(UNAVAILABLE)?
        .iter()
        .filter_map(|model| model["modelId"].as_str())
        .find(|id| acceptable(id))
        .ok_or(UNAVAILABLE)?;
    Ok(Some(Change {
        params: json!({"sessionId":session_id,"modelId":model}),
        method: "session/set_model",
        selector: None,
        model,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_only_advertised_lightweight_models() {
        let config = json!({"configOptions":[{
            "id":"model","category":"model","type":"select","currentValue":"gpt-5.4",
            "options":[{"group":"models","options":[{"value":"gpt-5.4"},{"value":"gpt-5.4-mini"}]}]
        }]});
        let change = select(&config, "session", NativeProvider::Codex)
            .unwrap()
            .unwrap();
        assert_eq!(change.method, "session/set_config_option");
        assert_eq!(change.params["value"], "gpt-5.4-mini");
        assert!(change
            .confirmed(&json!({"configOptions":[{"id":"model","currentValue":"gpt-5.4-mini"}]})));
        assert!(!change.confirmed(&config));
        let legacy =
            json!({"models":{"currentModelId":"sonnet","availableModels":[{"modelId":"haiku"}]}});
        let change = select(&legacy, "session", NativeProvider::Claude)
            .unwrap()
            .unwrap();
        assert_eq!(change.method, "session/set_model");
        assert!(change.confirmed(&json!({})));
        assert!(select(
            &json!({"models":{"currentModelId":"haiku"}}),
            "session",
            NativeProvider::Claude
        )
        .unwrap()
        .is_none());
        assert!(select(&legacy, "session", NativeProvider::Codex).is_err());
    }
}
