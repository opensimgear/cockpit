#[path="src/local_firmware.rs"]
mod local_firmware;
fn main() {
    // Rust libraries can pull in Swift runtime symbols through Apple SDK
    // dependencies. Their install name is @rpath/libswiftCore.dylib, and
    // Xcode keeps the runtime in /usr/lib/swift rather than the generic
    // /usr/lib search location used by dyld's default paths.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }

    // Tauri embeds this dependency in application binaries. Library IPC tests
    // also link its native dialogs and need the v6 Common Controls exports.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'");
        // Application binaries already receive Tauri's embedded resource.lib.
        // Keep that manifest and avoid generating a second resource with ID 1.
        println!("cargo:rustc-link-arg-bins=/MANIFEST:NO");
    }
    let root = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let files = ["bootloader.bin", "partition-table.bin", "application.bin"];
    let mut generated=String::new();
    let mut versions=Vec::new();
    for (profile,symbol,boot) in [("waveshare-lcd7-s3","WAVESHARE_FIRMWARE",0),("sunton-3248s035r","SUNTON_FIRMWARE",0x1000)] {
        let board=root.join("resources/firmware").join(profile);
        println!("cargo:rerun-if-changed={}",board.display());
        let bytes=files.iter().map(|file|std::fs::read(board.join(file))).collect::<Result<Vec<_>,_>>();
        let verified=bytes.ok().and_then(|bytes|{
            let manifest=std::fs::read(board.join("manifest.json")).ok()?;
            let segments=bytes.iter().zip([boot,0x8000,0x10000]).map(|(bytes,offset)|(offset,bytes.as_slice())).collect::<Vec<_>>();
            match local_firmware::bundle_version(&manifest,profile,&segments){Ok(version)=>Some(version),Err(error)=>{println!("cargo:warning={profile}: {error}");None}}
        });
        let entries=if verified.is_some() {
            files.iter().zip([boot,0x8000,0x10000]).map(|(file,offset)|format!("osg_companion_serial::FirmwareSegment{{offset:{offset},bytes:include_bytes!({:?})}}",board.join(file))).collect::<Vec<_>>().join(",")
        }else{String::new()};
        generated.push_str(&format!("#[cfg(debug_assertions)]\npub const {symbol}_VERSION: Option<&str> = {:?};\n#[cfg(not(debug_assertions))]\npub const {symbol}_VERSION: Option<&str> = None;\n",verified.as_deref()));
        generated.push_str(&format!("#[cfg(debug_assertions)]\npub static {symbol}: &[osg_companion_serial::FirmwareSegment<'static>] = &[{entries}];\n#[cfg(not(debug_assertions))]\npub static {symbol}: &[osg_companion_serial::FirmwareSegment<'static>] = &[];\n"));
        versions.push(verified);
    }
    let common=versions.first().and_then(|version|version.as_deref()).filter(|version|versions.iter().all(|other|other.as_deref()==Some(*version)));
    generated.push_str(&format!("#[cfg(debug_assertions)]\npub const LOCAL_FIRMWARE_VERSION: Option<&str> = {common:?};\n#[cfg(not(debug_assertions))]\npub const LOCAL_FIRMWARE_VERSION: Option<&str> = None;\n"));
    std::fs::write(std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("companion_firmware.rs"),generated).unwrap();

    let browser = root.join("../apps/browser-companion/dist");
    println!("cargo:rerun-if-changed={}", browser.display());
    let mut entries = Vec::new();
    fn collect(directory: &std::path::Path, root: &std::path::Path, entries: &mut Vec<String>) {
        if !directory.is_dir() { return; }
        let mut files = std::fs::read_dir(directory).unwrap().map(|v|v.unwrap().path()).collect::<Vec<_>>();
        files.sort();
        for path in files {
            if path.is_dir() { collect(&path, root, entries); continue; }
            let relative = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            let route = if relative=="index.html" { "/".to_string() } else { format!("/{relative}") };
            let mime = match path.extension().and_then(|e|e.to_str()).unwrap_or("") {
                "html"=>"text/html; charset=utf-8", "js"=>"text/javascript; charset=utf-8",
                "css"=>"text/css; charset=utf-8", "webmanifest"=>"application/manifest+json",
                "png"=>"image/png", _=>"application/octet-stream",
            };
            entries.push(format!("osg_companion_service::browser::BrowserAsset{{path:{route:?},mime:{mime:?},bytes:include_bytes!({path:?})}}"));
        }
    }
    collect(&browser, &browser, &mut entries);
    std::fs::write(std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("companion_browser.rs"),
        format!("static BROWSER_ASSETS: &[osg_companion_service::browser::BrowserAsset] = &[{}];", entries.join(","))).unwrap();

    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "persistence_status",
            "persistence_workspace",
            "persistence_ui_read",
            "observation_subscribe",
            "observation_acknowledge",
            "observation_unsubscribe",
            "gateway_request",
            "designer_compiler_take",
            "designer_compiler_progress",
            "designer_compiler_append",
            "designer_compiler_finish",
            "designer_compiler_fail",
            "designer_try_take",
            "designer_try_finish",
            "designer_try_fail",
            "designer_editor_snapshot",
            "profile_editor_snapshot",
            "profile_editor_take_open",
            "profile_editor_confirm_open",
            "profile_editor_open_result",
            "profile_editor_take_mutation",
            "profile_editor_commit_save",
            "profile_editor_mutation_result",
            "designer_editor_take_edit",
            "designer_editor_edit_result",
            "designer_editor_take_open",
            "designer_editor_confirm_open",
            "designer_editor_open_result",
            "designer_editor_take_save",
            "designer_editor_save_workspace",
            "designer_editor_save_companion",
            "designer_editor_save_result",
            "mcp_settings_get",
            "mcp_settings_update",
            "mcp_credential_create",
            "mcp_credential_revoke",
            "mcp_credential_rotate",
            "mcp_credential_take",
            "mcp_approval_review",
            "mcp_approval_respond",
            "mcp_assistant_ask",
            "mcp_assistant_settings_get",
            "mcp_assistant_settings_select",
            "mcp_managed_acp_probe",
            "mcp_managed_acp_stop",
            "mcp_chatgpt_callback_fixture",
            "mcp_chatgpt_callback_fixture_stop",
            "mcp_ollama_stop",
            "mcp_ollama_approval_state",
            "mcp_chat_completions_probe",
            "mcp_chat_completions_settings_get",
            "mcp_chat_completions_settings_save",
            "mcp_chat_completions_settings_remove",
            "mcp_chat_completions_settings_probe",
            "mcp_ollama_models",
            "mcp_ollama_probe",
            "mcp_ollama_settings_get",
            "mcp_ollama_settings_save",
            "profile_activation_window_open",
            "profile_activation_window_update",
            "profile_activation_window_state",
            "profile_activation_window_cancel",
            "profile_activation_window_close",
            "profile_progress_settings_get",
            "profile_progress_settings_save",
            "open_companion_browser",
            "export_companion_certificate",
            "optional_dependencies",
            "open_hidhide",
            "open_vjoy",
            "optional_dependency_install",
            "pick_game_executable",
            "pick_game_image",
            "pick_game_integration_folder",
            "desktop_preferences",
            "set_tray_preferences",
            "set_autostart",
        ]),
    ))
    .expect("could not build Cockpit desktop resources");
}
