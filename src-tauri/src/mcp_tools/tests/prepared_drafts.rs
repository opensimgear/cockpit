use super::*;

#[test]
fn prepared_profile_discard_serializes_with_save_and_retains_the_exact_receipt() {
    let (tools, fake) = setup();
    let saved_before = tools.call("profiles_list", json!({}), CLIENT);
    let prepared = tools.call(
        "profile_prepare_changes",
        json!({"expectedRevision":null,"name":"Temporary profile"}),
        CLIENT,
    );
    assert_eq!(prepared["ok"], true, "{prepared}");
    let id = &prepared["data"]["draftId"];
    let args = || json!({"draftId":id, "operationId":operation()});
    let discard = |args, client| {
        tools.call_with_authority("profile_prepared_discard", args, client, || Ok(()))
    };
    let foreign = discard(args(), "other-client");
    let missing = discard(
        json!({"draftId":operation(),"operationId":operation()}),
        CLIENT,
    );
    assert_eq!(missing["error"]["code"], "draft_expired");
    assert_eq!(foreign["error"], missing["error"]);
    assert_eq!(
        tools.call("profile_prepared_discard", args(), CLIENT)["error"]["code"],
        "access_denied"
    );

    // Saving retains an Arc reference across the native call. A competing discard
    // may never return a success receipt while that write could still commit.
    let save_in_flight = tools.drafts.lock().unwrap()[0].clone();
    let blocked_args = args();
    let blocked = discard(blocked_args.clone(), CLIENT);
    assert_eq!(blocked["error"]["code"], "draft_busy");
    drop(save_in_flight);
    assert_eq!(discard(blocked_args, CLIENT), blocked);

    let discard_args = args();
    let done = discard(discard_args.clone(), CLIENT);
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(
        done["data"],
        json!({
            "draftId":id, "discarded":true, "effects":{"saved":false,"selected":false,"applied":false},
        })
    );
    assert_eq!(discard(discard_args, CLIENT), done);
    assert_eq!(
        tools.call("profile_save_prepared", args(), CLIENT)["error"]["code"],
        "draft_expired"
    );
    assert_eq!(tools.call("profiles_list", json!({}), CLIENT), saved_before);
    assert!(fake
        .calls
        .lock()
        .unwrap()
        .iter()
        .all(|call| call["command"] != "profile_draft_save"));
}
