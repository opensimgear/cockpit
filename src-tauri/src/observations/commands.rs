use super::*;
use tauri::Manager;

fn principal<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>) -> Result<String, String> {
    if !["main", "profile-activation"].contains(&window.label())
        || !crate::local_document(
            &window.url().map_err(|error| error.to_string())?,
            window.app_handle().config().build.dev_url.as_ref(),
        )
    {
        return Err("This window cannot observe Cockpit state.".into());
    }
    Ok(format!("window:{}", window.label()))
}

#[tauri::command]
pub(crate) fn observation_subscribe<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    state: tauri::State<'_, crate::NativeGateway>,
    topic: String,
    channel: tauri::ipc::Channel<Delivery>,
) -> Result<String, String> {
    let client = principal(&window)?;
    if window.label() == "profile-activation"
        && !matches!(topic.as_str(), "preferences.theme" | "preferences.text-size" | "preferences.progress" | crate::profile_activation_window::TOPIC)
    {
        return Err("The activation window cannot observe this topic.".into());
    }
    if topic == "settings.mcp" {
        // Only the trusted main UI reaches this preparation. Browser controls
        // use their separate audience-restricted route and never refresh here.
        window.try_state::<std::sync::Arc<crate::mcp::Server>>()
            .ok_or("MCP settings are unavailable.")?
            .prepare_settings_observation();
    }
    let controller = topic.starts_with("controllers.input.")
        .then(|| Mutex::new(super::controller_channel::ControllerChannel::default()));
    state.0.with_observation_topic(&topic, || state.0.observations
        .subscribe(&client, "ui", &topic, move |delivery| {
            let delivery = match &controller {
                Some(encoder) => encoder.lock().unwrap_or_else(|error| error.into_inner()).encode(delivery),
                None => delivery,
            };
            channel.send(delivery).map_err(|error| error.to_string())
        }))
}

#[tauri::command]
pub(crate) fn observation_acknowledge<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    state: tauri::State<'_, crate::NativeGateway>,
    subscription_id: String,
    delivery: String,
) -> Result<(), String> {
    state
        .0
        .observations
        .acknowledge(&principal(&window)?, &subscription_id, &delivery)
}

#[tauri::command]
pub(crate) fn observation_unsubscribe<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    state: tauri::State<'_, crate::NativeGateway>,
    subscription_id: String,
) -> Result<(), String> {
    state
        .0
        .observations
        .unsubscribe(&principal(&window)?, &subscription_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::{
        sync::{mpsc, Arc},
        time::Duration,
    };
    use tauri::test::{mock_builder, mock_context, noop_assets};

    #[test]
    fn owned_windows_receive_and_ack_passive_channels_with_exact_scope() {
        let manager = Arc::new(crate::gateways::GatewayManager::mcp_test_manager());
        manager
            .observation_runtime()
            .broker()
            .register(
                osg_streams::TopicSpec {
                    topic: "test.private".into(),
                    source: "test".into(),
                    audiences: vec!["ui".into()],
                },
                json!(0),
                1,
                "test-clock".into(),
            )
            .unwrap();
        let app = mock_builder()
            .manage(crate::NativeGateway(manager.clone()))
            .build(mock_context(noop_assets()))
            .unwrap();
        let main = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let progress =
            tauri::WebviewWindowBuilder::new(&app, "profile-activation", Default::default())
                .build()
                .unwrap();
        let unexpected = tauri::WebviewWindowBuilder::new(&app, "unexpected", Default::default())
            .build()
            .unwrap();
        let (send, receive) = mpsc::channel();
        let channel = tauri::ipc::Channel::new(move |body| {
            let value: Value = body.deserialize()?;
            send.send(value).unwrap();
            Ok(())
        });
        let token = observation_subscribe(
            main.clone(),
            main.state(),
            "preferences.theme".into(),
            channel,
        )
        .unwrap();
        let frame = receive.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(frame["subscriptionId"], token);
        assert_eq!(frame["frame"]["kind"], "snapshot");
        observation_acknowledge(main.clone(), main.state(), token.clone(), "1".into()).unwrap();
        assert!(observation_acknowledge(
            progress.clone(),
            progress.state(),
            token.clone(),
            "1".into()
        )
        .is_err());
        observation_unsubscribe(main.clone(), main.state(), token.clone()).unwrap();
        assert!(observation_acknowledge(main.clone(), main.state(), token, "1".into()).is_err());
        assert!(observation_subscribe(
            progress.clone(),
            progress.state(),
            "test.private".into(),
            tauri::ipc::Channel::new(|_| Ok(()))
        )
        .is_err());
        assert!(observation_subscribe(
            unexpected.clone(),
            unexpected.state(),
            "preferences.theme".into(),
            tauri::ipc::Channel::new(|_| Ok(()))
        )
        .is_err());
        for topic in ["preferences.theme", "preferences.text-size", "preferences.progress"] {
            let token = observation_subscribe(
                progress.clone(),
                progress.state(),
                topic.into(),
                tauri::ipc::Channel::new(|_| Ok(())),
            )
            .unwrap();
            observation_unsubscribe(progress.clone(), progress.state(), token).unwrap();
        }
        manager.shutdown();
    }

    #[test]
    fn a_remote_document_never_gains_native_observation() {
        let manager = Arc::new(crate::gateways::GatewayManager::mcp_test_manager());
        let app = mock_builder()
            .manage(crate::NativeGateway(manager.clone()))
            .build(mock_context(noop_assets()))
            .unwrap();
        let window = tauri::WebviewWindowBuilder::new(
            &app,
            "main",
            tauri::WebviewUrl::External("https://example.com/".parse().unwrap()),
        )
        .build()
        .unwrap();
        assert!(observation_subscribe(
            window.clone(),
            window.state(),
            "preferences.theme".into(),
            tauri::ipc::Channel::new(|_| Ok(()))
        )
        .is_err());
        manager.shutdown();
    }

    #[test]
    fn only_a_trusted_main_settings_attach_reconciles_storage_before_its_baseline() {
        let root = crate::test_directory();
        let path = root.path().join("mcp.json");
        let manager = Arc::new(crate::gateways::GatewayManager::mcp_test_manager());
        let server = crate::mcp::Server::open(manager.clone(), Some(path.clone()));
        let mut existing = manager.observation_runtime().broker().subscribe("existing", "ui", "settings.mcp").unwrap();
        existing.try_recv().unwrap().unwrap();
        let app = mock_builder().manage(crate::NativeGateway(manager.clone())).manage(server.clone())
            .build(mock_context(noop_assets())).unwrap();
        let mut external = crate::mcp_credentials::Store::open(Some(path));
        let mut changed = external.settings.clone();
        changed.port += 1;
        external.save(changed).unwrap();
        for label in ["profile-activation", "unexpected"] {
            let window = tauri::WebviewWindowBuilder::new(&app, label, Default::default()).build().unwrap();
            assert!(observation_subscribe(window.clone(), window.state(), "settings.mcp".into(),
                tauri::ipc::Channel::new(|_| Ok(()))).is_err());
        }
        let remote_app = mock_builder().manage(crate::NativeGateway(manager.clone())).manage(server.clone())
            .build(mock_context(noop_assets())).unwrap();
        let remote = tauri::WebviewWindowBuilder::new(&remote_app, "main",
            tauri::WebviewUrl::External("https://example.com/".parse().unwrap())).build().unwrap();
        assert!(observation_subscribe(remote.clone(), remote.state(), "settings.mcp".into(),
            tauri::ipc::Channel::new(|_| Ok(()))).is_err());
        let denied = manager.browser_observation_request(&json!({"operation":"subscribe","clientId":"browser-dev","topic":"settings.mcp"}), |_| Ok(()));
        assert_eq!(denied["ok"], false);
        assert!(existing.try_recv().unwrap().is_none(), "denied audiences must not prepare the source");
        let main = tauri::WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
        let (send, receive) = mpsc::channel();
        let channel = tauri::ipc::Channel::new(move |body| {
            send.send(body.deserialize::<Value>()?).unwrap();
            Ok(())
        });
        let token = observation_subscribe(main.clone(), main.state(), "settings.mcp".into(), channel).unwrap();
        let delivered = receive.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(delivered["frame"]["kind"], "snapshot");
        assert_eq!(delivered["frame"]["payload"]["settingsRevision"], 1);
        assert_eq!(delivered["frame"]["payload"]["port"], external.settings.port);
        assert_eq!(existing.try_recv().unwrap().unwrap().payload, Some(delivered["frame"]["payload"].clone()));
        assert!(existing.try_recv().unwrap().is_none());
        observation_unsubscribe(main.clone(), main.state(), token).unwrap();
        server.shutdown();
        manager.shutdown();
    }
}
