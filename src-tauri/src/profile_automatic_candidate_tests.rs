use super::*;

#[test]
fn enabled_explicit_rule_precedes_launch_preference_and_keeps_its_priority() {
    let fixture = Fixture::new();
    let manager = &fixture.manager;
    let explicit = create(manager, "Explicit DCS profile");
    let preferred = create(manager, "Remembered DCS profile");
    let other = create(manager, "Other game profile");
    rule(manager, "dcs", &explicit, 12);
    rule(manager, "assetto-corsa-rally", &other, 4);
    let mut document = ok(manager, "profile_get", json!({"id":preferred}))["document"].clone();
    document["eligibility"]["gameIds"] = json!(["dcs"]);
    let revision = document["revision"].clone();
    ok(
        manager,
        "profile_save",
        json!({"document":document,"expectedRevision":revision}),
    );
    ok(
        manager,
        "profile_game_preference_save",
        json!({"gameId":"dcs","profileId":preferred}),
    );
    fixture.process("dcs", 1);
    fixture.process("assetto-corsa-rally", 1);
    fixture.wait_game("dcs");
    fixture.wait_game("assetto-corsa-rally");
    mode(manager, "automatic");

    let (decision, _, _) = manager.automatic_decision().unwrap();
    let Decision::Select(target) = decision else {
        panic!("Expected the highest-priority explicit rule, got {decision:?}");
    };
    assert_eq!(target.profile_id, explicit);
    assert_eq!(target.game_id.as_deref(), Some("dcs"));
    assert!(target.process_session.is_some());
}

#[test]
fn disabled_explicit_rule_suppresses_implicit_saved_context_selection() {
    let fixture = Fixture::new();
    let manager = &fixture.manager;
    let id = create(manager, "Disabled DCS profile");
    rule(manager, "dcs", &id, 12);
    ok(
        manager,
        "profile_game_rule_save",
        json!({"gameId":"dcs","profileId":id,"priority":12,"enabled":false}),
    );
    fixture.process("dcs", 1);
    fixture.wait_game("dcs");
    mode(manager, "automatic");

    let (decision, _, _) = manager.automatic_decision().unwrap();
    assert_eq!(decision, Decision::Select(Target::default()));
    assert!(owner(manager).is_none());
}

#[test]
fn mismatched_explicit_rule_identity_suppresses_implicit_saved_context_selection() {
    let fixture = Fixture::new();
    let manager = &fixture.manager;
    let id = create(manager, "DCS profile");
    rule(manager, "dcs", &id, 12);
    fixture.process("dcs", 1);
    fixture.wait_game("dcs");
    let observed = manager.games.profile_activation_observations().unwrap();
    let profiles = manager.context_documents().unwrap();
    let (mut settings, _, _) = manager.profile_automatic.config();
    settings.rules[0].identity.executable = "C:\\Games\\Other\\game.exe".into();

    assert!(
        launch::automatic_candidates(&settings, &observed, &profiles)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        osg_profiles::activation::select(
            SelectionMode::Automatic,
            Locks::default(),
            &[],
            &observed,
            &profiles,
        )
        .unwrap(),
        Decision::Select(Target::default())
    );
}
