//! Desktop setup owns these capabilities; mutable preferences retain their own topics.
use crate::observations::Runtime;
use osg_streams::TopicSpec;
use serde_json::json;

const TOPIC: &str = "settings.desktop-behavior";

pub(super) fn register(
    runtime: &Runtime,
    tray_error: Option<String>,
    autostart_observed: bool,
) -> Result<(), String> {
    runtime.broker().register(
        TopicSpec {
            topic: TOPIC.into(), source: "desktop-runtime".into(),
            audiences: vec!["ui".into(), "mcp".into()],
        },
        json!({
            "trayAvailable": tray_error.is_none(),
            "trayError": tray_error,
            "autostartSupported": cfg!(any(windows, target_os = "linux", target_os = "macos")),
            // This records observer registration, not worker health. Worker errors
            // and recovery are published by settings.autostart.
            "autostartObserved": autostart_observed,
        }),
        runtime.captured_us(), "desktop-setup".into(),
    ).map(|_| ()).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_capabilities_are_retained_without_browser_authority_or_mutable_values() {
        for (tray_error, observed) in [(None, true), (Some("Tray could not start".into()), false)] {
            let runtime = Runtime::new();
            register(&runtime, tray_error.clone(), observed).unwrap();
            assert!(register(&runtime, None, true).is_err(), "A second owner cannot replace setup state");
            let broker = runtime.broker();
            assert!(broker.subscribe("browser-client", "browser", TOPIC).is_err());
            for audience in ["ui", "mcp"] {
                let mut reader = broker.subscribe("first-client", audience, TOPIC).unwrap();
                let frame = reader.try_recv().unwrap().unwrap();
                assert_eq!(frame.source, "desktop-runtime");
                assert_eq!(frame.payload, Some(json!({
                    "trayAvailable":tray_error.is_none(), "trayError":tray_error,
                    "autostartSupported":cfg!(any(windows, target_os = "linux", target_os = "macos")),
                    "autostartObserved":observed,
                })));
                assert!(reader.try_recv().unwrap().is_none());
                let reopened = broker.subscribe("reopened-client", audience, TOPIC).unwrap()
                    .try_recv().unwrap().unwrap();
                assert_eq!(reopened.payload, frame.payload);
                assert_eq!(reopened.revision, frame.revision);
            }
        }
    }
}
