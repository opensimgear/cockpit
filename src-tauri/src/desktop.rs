use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Manager,
};

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod autostart_observation;
#[cfg(windows)]
mod autostart_registry;
#[cfg(any(test, target_os = "linux", target_os = "macos"))]
mod autostart_files;
#[cfg(windows)]
use autostart_registry as autostart_source;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use autostart_files as autostart_source;

mod autostart_registration;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase",deny_unknown_fields)]
pub struct TrayPreferences {
    close_to_tray: bool,
    minimize_to_tray: bool,
}

pub struct DesktopState {
    preferences: crate::persistence::ui::Preferences,
    tray_available: bool,
    tray_error: Option<String>,
    minimized_handled: AtomicBool,
    window_save: crate::window_persistence::SaveWorker,
    geometry: crate::persistence::ui::window_writer::WindowWriter,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    autostart: Option<autostart_observation::Observer>,
}

pub fn show_main(app: &tauri::AppHandle) {
    if let Some(state) = app.try_state::<DesktopState>() {
        state.minimized_handled.store(false, Ordering::Relaxed);
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn create_tray(app: &tauri::App) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open-cockpit", "Open Cockpit", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit-cockpit", "Quit", true, None::<&str>)?;
    let stop = MenuItem::with_id(app, "stop-desktop-output", "Stop keyboard and mouse output", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &stop, &quit])?;
    let mut tray = TrayIconBuilder::with_id("cockpit")
        .tooltip("OpenSimGear Cockpit")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open-cockpit" => show_main(app),
            "stop-desktop-output" => {
                if let Some(gateway) = app.try_state::<crate::NativeGateway>() {
                    let gateway = gateway.0.clone();
                    std::thread::spawn(move || { let _ = gateway.request(json!({"command":"profile_desktop_stop","clientId":"cockpit-native-tray"})); });
                }
            }
            "quit-cockpit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

pub fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(window) = app
        .get_webview_window("main")
        .filter(|_| crate::config_paths::is_portable())
    {
        window.set_title(&format!("{} - Portable", window.title()?))?;
    }

    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    {
        let builder = tauri_plugin_autostart::Builder::new()
            .app_name(autostart_registration_name(app.handle()));
        #[cfg(target_os = "macos")]
        let builder = builder.macos_launcher(tauri_plugin_autostart::MacosLauncher::LaunchAgent);
        app.handle().plugin(builder.build())?;
    }
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    let autostart = {
        let app_handle = app.handle().clone();
        let observations = app.state::<crate::NativeGateway>().0.observation_runtime();
        #[cfg(windows)]
        let source = Ok(autostart_source::Source);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let source = autostart_source::Source::registration(&autostart_registration_name(app.handle()));
        match source.and_then(|source| autostart_observation::Observer::register(observations, source)) {
            Ok(observer) => {
                observer.ensure(move || read_autostart(&app_handle));
                Some(observer)
            }
            Err(error) => { eprintln!("Cannot start auto-start observation: {error}"); None }
        }
    };
    let preferences=app.state::<crate::NativeGateway>().0.ui_preferences.clone();
    let _=preferences.read("tray");let _=preferences.read("progress");
    let tray_error = create_tray(app).err().map(|e|e.to_string());
    preferences.set_tray_available(tray_error.is_none());
    let window_error=crate::desktop_geometry::restore(app.handle()).err();
    let observations = app.state::<crate::NativeGateway>().0.observation_runtime();
    let geometry=crate::persistence::ui::window_writer::WindowWriter::observe(preferences.clone(), observations, window_error)?;
    let handle=app.handle().clone();
    let window_save=crate::window_persistence::SaveWorker::new(std::time::Duration::from_millis(300),move || {
        let save_handle=handle.clone();
        if let Err(error)=handle.run_on_main_thread(move || save_window_state(&save_handle)) {
            eprintln!("Could not schedule window state save: {error}");
        }
    });
    app.manage(DesktopState {
        preferences,
        tray_available: tray_error.is_none(),
        tray_error,
        minimized_handled: AtomicBool::new(false),
        window_save, geometry,
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        autostart,
    });
    Ok(())
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn autostart_registration_name(app: &tauri::AppHandle) -> String {
    #[cfg(all(windows, feature = "reactive-qualification"))]
    if let Some(id) = std::env::var("OSG_AUTOSTART_QUALIFICATION_ID").ok().and_then(|id| uuid::Uuid::parse_str(&id).ok()) {
        return format!("OpenSimGear-Autostart-Test-{id}");
    }
    app.package_info().name.clone()
}

pub(crate) fn autostart_status(_app: Option<&tauri::AppHandle>) -> Value {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    let registration = _app
        .filter(|app| app.try_state::<DesktopState>().is_some())
        .and_then(|app| current_registration(app).ok());
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    let registration = None;
    autostart_registration::status(registration)
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn current_registration(app: &tauri::AppHandle) -> Result<(bool, String), String> {
    let name = autostart_registration_name(app);
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    #[cfg(target_os = "linux")]
    let executable = app.env().appimage.filter(|path| path.to_str().is_some()).unwrap_or(executable);
    #[cfg(target_os = "macos")]
    let executable = executable.canonicalize().map_err(|error| error.to_string())?;

    #[cfg(windows)]
    let records = || autostart_source::registration_values(&name).map_err(|error| error.to_string());
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let source = autostart_source::Source::registration(&name)?;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let records = || source.registration_bytes().map_err(|error| error.to_string());
    autostart_registration::stable_registration(&name, executable.as_os_str().as_encoded_bytes(), records, || read_autostart(app))
}

#[tauri::command]
pub async fn desktop_preferences(
    app: tauri::AppHandle,
    state: tauri::State<'_, DesktopState>,
) -> Result<Value, String> {
    let service=state.preferences.clone();
    let loaded=tauri::async_runtime::spawn_blocking(move||service.read("tray")).await.map_err(|_|"The tray settings worker failed.")?;
    let settings_error=loaded.as_ref().err().cloned();
    let settings_revision=loaded.as_ref().map(|row|row.revision).unwrap_or(0);
    let preferences:TrayPreferences=loaded.ok().and_then(|row|serde_json::from_value(row.value).ok()).unwrap_or_default();
    let autostart = read_autostart(&app);
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    if let Some(observer) = &state.autostart {
        let app_handle = app.clone();
        observer.ensure(move || read_autostart(&app_handle));
    }
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    let autostart_observed = state.autostart.is_some();
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    let autostart_observed = false;
    Ok(json!({
        "closeToTray": preferences.close_to_tray,
        "minimizeToTray": preferences.minimize_to_tray,
        "trayAvailable": state.tray_available,
        "trayError": state.tray_error,
        "settingsError": settings_error,
        "settingsRevision":settings_revision,
        "windowStateError":state.geometry.error(),
        "autostartSupported": cfg!(any(target_os = "windows", target_os = "macos", target_os = "linux")),
        "autostartObserved": autostart_observed,
        "autostartEnabled": autostart.as_ref().copied().unwrap_or(false),
        "autostartError": autostart.err(),
    }))
}

fn read_autostart(_app: &tauri::AppHandle) -> Result<bool, String> {
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    {
        use tauri_plugin_autostart::ManagerExt;
        _app.autolaunch().is_enabled().map_err(|error| error.to_string())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    Ok(false)
}

#[tauri::command]
pub async fn set_tray_preferences(
    preferences: TrayPreferences, expected_revision:u64,
    state: tauri::State<'_, DesktopState>,
    gateway: tauri::State<'_, crate::NativeGateway>,
) -> Result<Value, String> {
    let service=state.preferences.clone();
    let value=serde_json::to_value(preferences).map_err(|_|"Invalid tray preferences.")?;
    let activity=gateway.0.clone();
    let entry=tauri::async_runtime::spawn_blocking(move||{
        let _activity_guard=activity.activity_mutation();
        let before=match service.read("tray") {
            Ok(entry)=>entry.value,
            Err(error)=>{
                activity.record_external_change("set_tray_preferences",None,None,&Value::Null,&Value::Null,Some(&error),"cockpit");
                return Err(error);
            }
        };
        let result=service.write("tray",expected_revision,value);
        let after=result.as_ref().map(|entry|entry.value.clone()).unwrap_or_else(|_|before.clone());
        activity.record_external_change("set_tray_preferences",None,None,&before,&after,result.as_ref().err().map(String::as_str),"cockpit");
        result
    }).await.map_err(|_|"The tray settings worker failed.")??;
    state.minimized_handled.store(false,Ordering::Relaxed);
    serde_json::to_value(entry).map_err(|_|"Cannot encode tray settings.".into())
}

#[tauri::command]
pub fn set_autostart(app: tauri::AppHandle, enabled: bool) -> Result<bool, String> {
    let gateway=app.try_state::<crate::NativeGateway>();
    let _activity_guard=gateway.as_ref().map(|gateway|gateway.0.activity_mutation());
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    let before={use tauri_plugin_autostart::ManagerExt;app.autolaunch().is_enabled().ok().map(|value|json!({"enabled":value})).unwrap_or(Value::Null)};
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    let before=Value::Null;
    let result=set_autostart_inner(&app,enabled);
    let after=result.as_ref().ok().map(|value|json!({"enabled":value})).unwrap_or_else(||before.clone());
    if let Some(gateway)=gateway.as_ref() { gateway.0.record_external_change("set_autostart",None,None,&before,&after,result.as_ref().err().map(String::as_str),"cockpit"); }
    result
}
fn set_autostart_inner(app: &tauri::AppHandle, enabled: bool) -> Result<bool, String> {
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    {
        use tauri_plugin_autostart::ManagerExt;
        let manager = app.autolaunch();
        if enabled {
            manager.enable()
        } else {
            manager.disable()
        }
        .map_err(|e| e.to_string())?;
        manager.is_enabled().map_err(|e| e.to_string())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    Err("Auto-start is not supported on this platform.".into())
}

pub fn window_event(window: &tauri::Window, event: &tauri::WindowEvent) {
    if window.label() != "main" {
        return;
    }
    let Some(state) = window.try_state::<DesktopState>() else {
        return;
    };
    match event {
        tauri::WindowEvent::Resized(_) | tauri::WindowEvent::Moved(_) => state.window_save.changed(),
        // Flush before destruction (or hiding to tray), while the live window
        // can still provide its final size and maximized state to the plugin.
        tauri::WindowEvent::CloseRequested { .. } => { save_window_state(window.app_handle()); if let Err(error)=state.geometry.flush(){eprintln!("Could not flush window geometry: {error}");} },
        _ => {},
    }
    if !state.tray_available {
        return;
    }
    let preferences:TrayPreferences=serde_json::from_value(state.preferences.cached("tray")).unwrap_or_default();
    match event {
        tauri::WindowEvent::CloseRequested { api, .. } if preferences.close_to_tray => {
            if window.hide().is_ok() {
                api.prevent_close();
            }
        }
        _ => {}
    }
}

fn save_window_state(app:&tauri::AppHandle){
    let Some(state)=app.try_state::<DesktopState>()else{return};
    let result=crate::desktop_geometry::capture(app).and_then(|value|if value.is_null(){Ok(())}else{state.geometry.queue(value)});
    if let Err(error)=&result{eprintln!("Could not save window geometry: {error}");}
    state.geometry.capture_result(result.err());
}
pub(crate) fn shutdown(app:&tauri::AppHandle){
    if let Some(state)=app.try_state::<DesktopState>(){
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if let Some(autostart) = &state.autostart { autostart.stop(); }
        state.window_save.stop();save_window_state(app);
        if let Err(error)=state.geometry.flush(){eprintln!("Could not flush window geometry: {error}");}
        state.geometry.stop();
    }
}

// Some platforms do not emit a resize event when minimizing. Check after native
// events have been processed so the window's minimized state is up to date.
pub fn hide_if_minimized(app: &tauri::AppHandle) {
    let Some(state) = app.try_state::<DesktopState>() else {
        return;
    };
    if !state.tray_available {
        return;
    }
    let enabled=state.preferences.cached("tray")["minimizeToTray"]==true;
    if !enabled {
        return;
    }
    if let Some(window) = app.get_webview_window("main") {
        if window.is_minimized().unwrap_or(false) {
            if !state.minimized_handled.swap(true, Ordering::Relaxed) {
                let _ = window.hide();
            }
        } else {
            state.minimized_handled.store(false, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_default_to_normal_window_behavior() {
        let preferences: TrayPreferences = serde_json::from_str("{}").unwrap();
        assert_eq!(preferences, TrayPreferences::default());
        assert!(!preferences.close_to_tray && !preferences.minimize_to_tray);
        let partial: TrayPreferences = serde_json::from_str(r#"{"closeToTray":true}"#).unwrap();
        assert!(partial.close_to_tray && !partial.minimize_to_tray);
    }

}
