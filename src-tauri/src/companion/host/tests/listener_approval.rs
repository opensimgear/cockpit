use super::*;

fn runtime(path: PathBuf) -> Runtime {
    Runtime::new(Some(path), Arc::new(CompanionProvider::new(Arc::new(||1))))
}
fn enable(revision: u64, port: u16) -> Value {
    json!({"command":"companion_enable","clientId":"listener-test","companion":{
        "expectedSettingsRevision":revision,"address":"127.0.0.1","port":port,
        "advertisedHost":"127.0.0.1","discovery":false}})
}
fn disable(revision: u64) -> Value {
    json!({"command":"companion_disable","clientId":"listener-test","companion":{"expectedSettingsRevision":revision}})
}

#[test]
fn preview_denial_and_external_aliases_never_initialize_the_host_or_namespace() {
    let directory=crate::test_directory();let path=directory.path().join("absent");
    let runtime=runtime(path.clone());
    let plan=runtime.listener_approval_preview(&enable(0,19443)).unwrap();
    assert_eq!(plan.revision(),0);assert_eq!(plan.requester(),"listener-test");
    assert_eq!(plan.command(),"companion_enable");
    assert!(plan.summary().contains("127.0.0.1:19443"));
    assert!(runtime.listener_change_admitted(&plan,||Err("denied".into())).unwrap_err().contains("denied"));
    for command in ["companion_enable","companion_disable"] {
        let mut request=enable(0,19443);request["command"]=json!(command);
        assert!(runtime.request_external(&request).unwrap_err().contains("desktop approval"));
    }
    assert!(runtime.metadata.get().is_none());assert!(runtime.services.get().is_none());assert!(!path.exists());
    runtime.shutdown();assert!(runtime.listener_approval_preview(&enable(0,19443)).is_err());
}

#[test]
fn approval_summary_preserves_full_hosts_and_escapes_invisible_characters() {
    let directory=crate::test_directory();let runtime=runtime(directory.path().into());
    let mut request=enable(0,19443);
    let host="\u{200b}".repeat(80);request["companion"]["advertisedHost"]=json!(host);
    let summary=runtime.listener_approval_preview(&request).unwrap().summary();
    assert!(!summary.contains('\u{200b}'));
    assert_eq!(summary.replace('\n',"").matches("\\u{200b}").count(),80);
    assert!(summary.lines().count()<=6);assert!(summary.lines().all(|line|line.chars().count()<=450));
    assert!(summary.starts_with("Current revision 0 disabled\nRequested "));
}

#[test]
fn invalid_or_stale_preview_and_changed_approval_preserve_settings_without_services() {
    let directory=crate::test_directory();let runtime=runtime(directory.path().into());
    for (key,value) in [("expectedSettingsRevision",json!("0")),("port",json!(80)),("address",json!("localhost")),
        ("advertisedHost",json!("https://bad")),("discovery",json!("yes")),("unexpected",json!(true))] {
        let mut request=enable(0,19443);request["companion"][key]=value;
        assert!(runtime.listener_approval_preview(&request).is_err());
    }
    let mut missing=enable(0,19443);missing["companion"].as_object_mut().unwrap().remove("expectedSettingsRevision");
    assert!(runtime.listener_approval_preview(&missing).is_err());
    let plan=runtime.listener_approval_preview(&disable(0)).unwrap();
    let config=ServerConfig{bind:"127.0.0.1:19443".parse().unwrap(),advertised_host:"127.0.0.1".into(),discovery:false};
    let saved=Listener::open(directory.path()).unwrap();saved.save(Some(config),Some(0)).unwrap();
    assert!(runtime.listener_change_admitted(&plan,||Ok(())).unwrap_err().contains("changed"));
    assert!(runtime.listener_approval_preview(&disable(0)).is_err());
    assert!(runtime.services.get().is_none());assert!(runtime.metadata.get().is_none());
    assert!(saved.refresh().unwrap().1.is_some());
    let other=Runtime::new(None,Arc::new(CompanionProvider::new(Arc::new(||1))));
    assert!(other.listener_change_admitted(&plan,||Ok(())).unwrap_err().contains("another runtime"));
}

#[test]
fn approved_disable_commits_without_initializing_or_starting_saved_services() {
    let directory=crate::test_directory();let runtime=runtime(directory.path().into());
    let config=ServerConfig{bind:"127.0.0.1:19443".parse().unwrap(),advertised_host:"127.0.0.1".into(),discovery:false};
    let saved=Listener::open(directory.path()).unwrap();saved.save(Some(config),Some(0)).unwrap();
    let plan=runtime.listener_approval_preview(&disable(1)).unwrap();
    let denied=std::sync::atomic::AtomicUsize::new(0);
    assert!(runtime.listener_change_admitted(&plan,||{
        if denied.fetch_add(1,Ordering::SeqCst)==0 {Ok(())}else{Err("expired at commit".into())}
    }).unwrap_err().contains("expired at commit"));
    assert_eq!(saved.refresh().unwrap().0,1);assert!(saved.snapshot().1.is_some());
    let result=runtime.listener_change_admitted(&plan,||Ok(())).unwrap();
    assert_eq!(result["settingsRevision"],2);assert_eq!(result["configuredEnabled"],false);
    assert_eq!(result["enabled"],false);assert!(runtime.services.get().is_none());
    assert!(runtime.metadata.get().is_none());assert!(saved.refresh().unwrap().1.is_none());
}

#[cfg(windows)]
#[test]
fn committed_enable_retains_intent_on_bind_failure_and_disable_stops_live_listener() {
    let directory=crate::test_directory();let runtime=Arc::new(runtime(directory.path().into()));
    let blocker=std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port=blocker.local_addr().unwrap().port();
    let plan=runtime.listener_approval_preview(&enable(0,port)).unwrap();
    let failed=runtime.listener_change_admitted(&plan,||Ok(())).unwrap();
    assert_eq!(failed["configuredEnabled"],true);assert_eq!(failed["enabled"],false);
    assert!(failed["lastError"].as_str().is_some_and(|error|!error.is_empty()));
    drop(blocker);runtime.start_detection();
    let services=runtime.services().unwrap();
    let deadline=Instant::now()+Duration::from_secs(5);
    while !services.server.status().enabled {
        assert!(Instant::now()<deadline,"saved listener was not retried");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(runtime.listener_change_admitted(&plan,||Ok(())).unwrap_err().contains("changed"));
    let disable=runtime.listener_approval_preview(&disable(1)).unwrap();
    let disabled=runtime.listener_change_admitted(&disable,||Ok(())).unwrap();
    assert_eq!(disabled["enabled"],false);assert_eq!(disabled["configuredEnabled"],false);
    assert!(!runtime.start_saved_listener(services));runtime.shutdown();
    assert!(!services.server.status().enabled);
}
