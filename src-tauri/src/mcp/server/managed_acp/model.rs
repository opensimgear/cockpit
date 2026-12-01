use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;

use super::NativeProvider;

pub(super) const UNAVAILABLE: &str =
    "The ACP adapter did not offer a lightweight validation model.";

const MAX_MODEL_ID: usize = 160;
const MAX_MODEL_LABEL: usize = 160;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelCatalogue {
    pub current_model: Option<String>,
    pub options: Vec<ModelOption>,
    pub can_switch: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelOption {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Copy)]
pub(crate) enum Selection<'a> {
    Default,
    Lightweight,
    Exact(&'a str),
}

fn bounded_text(value: Option<&str>, max: usize) -> Option<&str> {
    value.filter(|text| {
        !text.trim().is_empty() && text.len() <= max && !text.chars().any(char::is_control)
    })
}

fn model_config(session: &Value) -> Option<&Value> {
    session["configOptions"].as_array()?.iter().find(|option| {
        option["type"] == "select" && (option["category"] == "model" || option["id"] == "model")
    })
}

fn config_options(config: &Value) -> impl Iterator<Item = &Value> {
    config["options"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|entry| {
            entry["options"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(std::slice::from_ref(entry))
                .iter()
        })
}

fn config_model_id(option: &Value) -> Option<&str> {
    bounded_text(option["value"].as_str(), MAX_MODEL_ID)
}

fn legacy_options(session: &Value) -> impl Iterator<Item = &Value> {
    session["models"]["availableModels"]
        .as_array()
        .into_iter()
        .flatten()
}

fn legacy_model_id(option: &Value) -> Option<&str> {
    bounded_text(option["modelId"].as_str(), MAX_MODEL_ID)
}

fn model_label(option: &Value, id: &str, legacy: bool) -> String {
    let label = if legacy {
        option["name"]
            .as_str()
            .or_else(|| option["displayName"].as_str())
    } else {
        option["name"].as_str().or_else(|| option["label"].as_str())
    };
    bounded_text(label, MAX_MODEL_LABEL)
        .unwrap_or(id)
        .to_owned()
}

fn lightweight(provider: NativeProvider, id: &str) -> bool {
    if id.is_empty() || id.len() > MAX_MODEL_ID || id.chars().any(char::is_control) {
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

pub(super) fn catalogue(session: &Value, provider: NativeProvider) -> ModelCatalogue {
    let (current_model, mut options, has_selector) = if let Some(config) = model_config(session) {
        let current =
            bounded_text(config["currentValue"].as_str(), MAX_MODEL_ID).map(str::to_owned);
        let options = config_options(config)
            .filter_map(|option| {
                let id = config_model_id(option)?;
                let label = model_label(option, id, false);
                Some(ModelOption {
                    id: id.to_owned(),
                    label,
                })
            })
            .collect::<Vec<_>>();
        let has_selector = bounded_text(config["id"].as_str(), 128).is_some();
        (current, options, has_selector)
    } else {
        let current = bounded_text(session["models"]["currentModelId"].as_str(), MAX_MODEL_ID)
            .map(str::to_owned);
        let options = legacy_options(session)
            .filter_map(|option| {
                let id = legacy_model_id(option)?;
                let label = model_label(option, id, true);
                Some(ModelOption {
                    id: id.to_owned(),
                    label,
                })
            })
            .collect::<Vec<_>>();
        (current, options, true)
    };

    let mut ids = HashSet::new();
    options.retain(|option| ids.insert(option.id.clone()));
    let can_switch = provider != NativeProvider::Pi
        && has_selector
        && options
            .iter()
            .any(|option| Some(option.id.as_str()) != current_model.as_deref());
    ModelCatalogue {
        current_model,
        can_switch,
        options,
    }
}

pub(super) struct Change<'a> {
    pub(super) params: Value,
    pub(super) method: &'static str,
    selector: Option<&'a str>,
    model: &'a str,
}

impl Change<'_> {
    pub(super) fn confirmed(&self, reply: &Value) -> bool {
        if let Some(selector) = self.selector {
            return reply["configOptions"].as_array().is_some_and(|options| {
                options
                    .iter()
                    .any(|option| option["id"] == selector && option["currentValue"] == self.model)
            });
        }
        // ACP v1 adapters may acknowledge the deprecated model setter with an empty result.
        let reported = reply["models"]["currentModelId"]
            .as_str()
            .or_else(|| reply["currentModelId"].as_str())
            .or_else(|| reply["modelId"].as_str());
        reported.map_or_else(
            || {
                reply
                    .as_object()
                    .is_some_and(|fields| fields.keys().all(|key| key == "_meta"))
            },
            |model| model == self.model,
        )
    }
}

pub(super) fn select_model<'a>(
    session: &'a Value,
    session_id: &str,
    provider: NativeProvider,
    selection: Selection<'_>,
) -> Result<Option<Change<'a>>, &'static str> {
    if matches!(selection, Selection::Default) {
        return Ok(None);
    }
    let unavailable = if matches!(selection, Selection::Exact(_)) {
        "The ACP adapter no longer offers the selected model. Choose another model in Assistant settings."
    } else {
        UNAVAILABLE
    };
    let matches = |id: &str| match selection {
        Selection::Exact(wanted) => id == wanted,
        Selection::Lightweight => lightweight(provider, id),
        Selection::Default => false,
    };
    if let Some(config) = model_config(session) {
        let current = bounded_text(config["currentValue"].as_str(), MAX_MODEL_ID);
        if current.is_some_and(matches) {
            return Ok(None);
        }
        if provider == NativeProvider::Pi {
            return Err(unavailable);
        }
        let desired = config_options(config)
            .filter_map(config_model_id)
            .find(|id| matches(id))
            .ok_or(unavailable)?;
        let selector = bounded_text(config["id"].as_str(), 128).ok_or(unavailable)?;
        return Ok(Some(Change {
            params: json!({"sessionId":session_id,"configId":selector,"value":desired}),
            method: "session/set_config_option",
            selector: Some(selector),
            model: desired,
        }));
    }

    let models = &session["models"];
    let current = bounded_text(models["currentModelId"].as_str(), MAX_MODEL_ID);
    if current.is_some_and(matches) {
        return Ok(None);
    }
    if provider == NativeProvider::Pi {
        return Err(unavailable);
    }
    let desired = legacy_options(session)
        .filter_map(legacy_model_id)
        .find(|id| matches(id))
        .ok_or(unavailable)?;
    Ok(Some(Change {
        params: json!({"sessionId":session_id,"modelId":desired}),
        method: "session/set_model",
        selector: None,
        model: desired,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modern_grouped_catalogue_and_selection() {
        let session = json!({"configOptions":[{
            "id":"model","category":"model","type":"select","currentValue":"gpt-5.4",
            "options":[{"group":"Models","options":[
                {"value":"gpt-5.4","name":"GPT 5.4"},
                {"value":"gpt-5.4-mini","name":"GPT 5.4 mini"}
            ]}]
        }]});
        let catalogue = catalogue(&session, NativeProvider::Codex);
        assert_eq!(catalogue.current_model.as_deref(), Some("gpt-5.4"));
        assert_eq!(catalogue.options[1].label, "GPT 5.4 mini");
        assert!(catalogue.can_switch);
        let change = select_model(
            &session,
            "session",
            NativeProvider::Codex,
            Selection::Lightweight,
        )
        .unwrap()
        .unwrap();
        assert_eq!(change.method, "session/set_config_option");
        assert_eq!(change.params["value"], "gpt-5.4-mini");
        assert!(change.confirmed(&json!({"configOptions":[{
            "id":"model","currentValue":"gpt-5.4-mini"
        }]})));
        assert!(!change.confirmed(&session));
    }

    #[test]
    fn legacy_catalogue_uses_display_names_and_confirms_model_change() {
        let session = json!({"models":{
            "currentModelId":"sonnet",
            "availableModels":[{"modelId":"claude-haiku-4","name":"Haiku"}]
        }});
        let catalogue = catalogue(&session, NativeProvider::Claude);
        assert_eq!(catalogue.options[0].label, "Haiku");
        assert!(catalogue.can_switch);
        let change = select_model(
            &session,
            "session",
            NativeProvider::Claude,
            Selection::Lightweight,
        )
        .unwrap()
        .unwrap();
        assert_eq!(change.method, "session/set_model");
        assert!(change.confirmed(&json!({"models":{"currentModelId":"claude-haiku-4"}})));
        assert!(change.confirmed(&json!({})));
        assert!(!change.confirmed(&json!({"modelId":"sonnet"})));
    }

    #[test]
    fn explicit_model_must_be_advertised() {
        let session = json!({"models":{
            "currentModelId":"sonnet",
            "availableModels":[{"modelId":"haiku"}]
        }});
        assert!(select_model(
            &session,
            "session",
            NativeProvider::Claude,
            Selection::Exact("unlisted")
        )
        .is_err());
        assert!(select_model(
            &session,
            "session",
            NativeProvider::Codex,
            Selection::Lightweight
        )
        .is_err());
        assert!(select_model(
            &session,
            "session",
            NativeProvider::Codex,
            Selection::Default
        )
        .unwrap()
        .is_none());
    }

    #[test]
    fn pi_catalogue_is_read_only_and_selection_never_changes_defaults() {
        let session = json!({"configOptions":[{
            "id":"model","category":"model","type":"select","currentValue":"gpt-5.4",
            "options":[{"value":"gpt-5.4"},{"value":"gpt-5.4-mini"}]
        }]});
        let catalogue = catalogue(&session, NativeProvider::Pi);
        assert!(!catalogue.can_switch);
        assert!(select_model(
            &session,
            "session",
            NativeProvider::Pi,
            Selection::Exact("gpt-5.4-mini")
        )
        .is_err());
        assert!(select_model(
            &session,
            "session",
            NativeProvider::Pi,
            Selection::Exact("gpt-5.4")
        )
        .unwrap()
        .is_none());
    }
}
