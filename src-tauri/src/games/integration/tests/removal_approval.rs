use super::*;

fn allow() -> crate::games::IntegrationRemovalAdmission {
    Arc::new(|_, commit| commit())
}
fn recheck() -> crate::games::IntegrationRemovalRecheck { Arc::new(|| Ok(())) }

#[test]
fn approved_provider_removal_checks_aba_and_commit_admission() {
    let scratch = Scratch::new();
    let path = scratch.0.join("setup.json");
    let runtime = GameIntegrationSetup::new(path.clone(), true);
    let game = json!({"id":"x-plane-12","integrationCompatible":true,"integrationKey":"x-plane-12",
        "provider":"x-plane","installed":true,"executable":"/fixture/X-Plane.exe"});
    let platform: Arc<dyn Platform> = Arc::new(FakePlatform(false));
    let setup = |port| runtime.request(&json!({"command":"game_integration_setup","connection":{"port":port}}),
        &game, platform.clone()).unwrap();
    setup(49000);
    let request = json!({"command":"game_integration_remove"});
    let stale = runtime.removal_preview(&request, &game, platform.clone()).unwrap();
    setup(49001);
    setup(49000);
    let before = read_settings(&path).unwrap();
    assert!(runtime.remove_approved(&game, stale, platform.clone(), allow(), recheck())
        .unwrap_err().contains("revision"));
    assert_eq!(read_settings(&path).unwrap(), before);
    let plan = runtime.removal_preview(&request, &game, platform.clone()).unwrap();
    let expires: crate::games::IntegrationRemovalRecheck = Arc::new(|| Err("Approval expired.".into()));
    assert!(runtime.remove_approved(&game, plan, platform.clone(), allow(), expires)
        .unwrap_err().contains("expired"));
    assert_eq!(read_settings(&path).unwrap(), before);
    let plan = runtime.removal_preview(&request, &game, platform.clone()).unwrap();
    assert!(runtime.remove_approved(&game, plan, platform, allow(), recheck()).unwrap().is_none());
    assert!(read_settings(&path).unwrap()["games"]["x-plane-12"].is_null());
}

#[test]
fn approved_dcs_removal_denied_at_first_intent_preserves_files_and_receipts() {
    let scratch = Scratch::new();
    let target = scratch.0.join("DCS");
    fs::create_dir(&target).unwrap();
    crate::dcs_setup::fixture_module(&target);
    osg_persistence::register_namespace(&[scratch.0.clone()], &scratch.0.join("cockpit.sqlite3")).unwrap();
    let runtime = GameIntegrationSetup::new(scratch.0.join("setup.json"), true);
    let platform: Arc<dyn Platform> = Arc::new(FakePlatform(false));
    runtime.request(&json!({"command":"game_integration_setup","userFolder":target}),
        &game(), platform.clone()).unwrap();
    wait_setup(&runtime);
    let before = fs::read(target.join("Scripts/Export.lua")).unwrap();
    let request = json!({"command":"game_integration_remove","userFolder":target});
    let plan = runtime.removal_preview(&request, &game(), platform.clone()).unwrap();
    let denied: crate::games::IntegrationRemovalAdmission = Arc::new(|worker, _| {
        assert!(worker);
        Err("MCP authorization was revoked.".into())
    });
    let job = runtime.remove_approved(&game(), plan, platform.clone(), denied, recheck()).unwrap();
    assert!(job.is_some());
    wait_setup(&runtime);
    assert_eq!(fs::read(target.join("Scripts/Export.lua")).unwrap(), before);
    assert!(!runtime.pending());
    assert!(crate::dcs_setup::removal_available(&target, &runtime.inner.work).unwrap());
    let plan = runtime.removal_preview(&request, &game(), platform.clone()).unwrap();
    let cancelled_inner = runtime.inner.clone();
    let cancel_at_admission: crate::games::IntegrationRemovalAdmission = Arc::new(move |worker, commit| {
        assert!(worker);
        cancelled_inner.cancel.store(true, Ordering::Release);
        commit()
    });
    assert!(runtime.remove_approved(&game(), plan, platform.clone(), cancel_at_admission, recheck()).unwrap().is_some());
    wait_setup(&runtime);
    assert_eq!(fs::read(target.join("Scripts/Export.lua")).unwrap(), before);
    assert!(!runtime.pending());
    assert!(crate::dcs_setup::removal_available(&target, &runtime.inner.work).unwrap());
    let plan = runtime.removal_preview(&request, &game(), platform.clone()).unwrap();
    let expired: crate::games::IntegrationRemovalRecheck = Arc::new(|| Err("Approval expired.".into()));
    assert!(runtime.remove_approved(&game(), plan, platform.clone(), allow(), expired).unwrap().is_some());
    wait_setup(&runtime);
    assert_eq!(fs::read(target.join("Scripts/Export.lua")).unwrap(), before);
    assert!(!runtime.pending());
    assert!(crate::dcs_setup::removal_available(&target, &runtime.inner.work).unwrap());
    let plan = runtime.removal_preview(&request, &game(), platform.clone()).unwrap();
    assert!(runtime.remove_approved(&game(), plan, platform, allow(), recheck()).unwrap().is_some());
    wait_setup(&runtime);
    assert!(!target.join("Scripts/Export.lua").exists());
    assert!(!crate::dcs_setup::removal_available(&target, &runtime.inner.work).unwrap());
}
