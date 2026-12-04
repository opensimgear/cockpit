use super::*;
fn host() -> Value {
    json!({"clients":[],"pending":[],"instances":[]})
}
#[test]
fn public_allowlist_excludes_authority_and_peer_fields() {
    let host = json!({"hostToken":"SECRET","publications":["SECRET"],"values":{"SECRET":1},
        "clients":[{"companionId":"one","name":"Screen","kind":"esp32","connected":true,"sessionConnected":false,
            "transports":[],"token":"SECRET","renderProfile":{"SECRET":true},"operation":{"SECRET":true},
            "displayReports":[{"pageId":"page","warning":null,"SECRET":"SECRET"}]}],
        "pending":[{"key":"opaque","name":"Pending","approved":false,"requestId":"SECRET"}],
        "instances":[{"instanceId":"i","sourceId":"i","generation":"12","sessionId":"session","hostToken":"SECRET"}]});
    let usb = json!({"connected":true,"scan":{"SECRET":true},"device":{"name":"Screen","companionId":"one",
        "ssid":"SECRET","password":"SECRET","renderProfile":{"SECRET":true},"operation":{"SECRET":true}},
        "recovery":{"phase":"retry","attempt":1,"message":"Retrying","ageMs":99}});
    let wire = public(
        host,
        json!({"one":{"version":"1","privatePath":"SECRET"},"unpaired":{"version":"SECRET"}}),
        &[usb],
        true,
        7,
    )
    .unwrap();
    assert!(!wire.to_string().contains("SECRET"));
    assert_eq!(wire["pairingRevision"], "7");
    assert_eq!(wire["pairingReviewable"], true);
    assert_eq!(wire["usb"]["connected"], true);
    assert_eq!(wire["host"]["clients"][0]["renderProfile"], Value::Null);
    assert_eq!(wire["host"]["clients"][0]["operation"], Value::Null);
}
#[test]
fn supported_maximum_roster_fits_and_overflow_is_truthful() {
    let mut source = host();
    source["clients"]=json!((0..32).map(|id|json!({"companionId":format!("companion-{id}"),"name":"Maximum retained display name",
        "kind":"browser","connected":id<8,"sessionConnected":id<8,"transports":["network"],"displayReports":[]})).collect::<Vec<_>>());
    source["instances"]=json!((0..32).map(|id|json!({"instanceId":format!("instance-{id}"),"sourceId":format!("instance-{id}"),
        "name":"Maximum retained panel name","publicationHash":format!("sha256:{}","a".repeat(64)),"companionId":format!("companion-{id}"),
        "generation":"18446744073709551615","connected":true,"armed":false,"transport":"network","sessionId":"public-session"})).collect::<Vec<_>>());
    let wire = public(source.clone(), json!({}), &[], false, 0).unwrap();
    assert!(serde_json::to_vec(&wire).unwrap().len() < MAX_BYTES);
    source["clients"][0]["name"] = json!("x".repeat(MAX_BYTES));
    assert!(public(source, json!({}), &[], false, 0)
        .unwrap_err()
        .contains("60 KiB"));
    assert_eq!(empty(false, Some("unavailable"), 0)["host"], host());
}
#[test]
fn malformed_diagnostics_and_row_bounds_reject_without_truncation() {
    for reports in [
        json!([{"warning":{"private":1}}]),
        json!([{"displayWidth":65537}]),
        json!([{"pageId":"bad\n"}]),
        json!(vec![json!({}); 17]),
    ] {
        let mut source = host();
        source["clients"] = json!([{"companionId":"one","displayReports":reports}]);
        assert!(public(source, json!({}), &[], false, 0).is_err());
    }
    let mut source = host();
    source["clients"] = json!(vec![json!({}); 33]);
    assert!(public(source, json!({}), &[], false, 0).is_err());
    assert!(public(
        host(),
        json!({}),
        &[json!({"port":{"private":1}})],
        false,
        0
    )
    .is_err());
    assert!(public(json!({}), json!({}), &[], false, 0).is_err());
}
#[test]
fn renderer_dictionary_preserves_distinct_profiles_and_supported_capacity() {
    let fixtures: Value = serde_json::from_str(include_str!(
        "../../../../../apps/companion-esp32/test/render-profiles.json"
    ))
    .unwrap();
    let rich = fixtures["valid"][1].clone();
    let compact = fixtures["valid"][0].clone();
    let mut source = host();
    let mut firmware = json!({});
    source["clients"]=json!((0..32).map(|id|{
        let key=format!("00000000-0000-0000-0000-{id:012}");
        firmware[&key]=json!({"version":rich["firmwareVersion"],"profile":rich["boardProfile"],"connectionMode":"wifi","renderProfile":rich,"width":800,"height":480});
        json!({"companionId":key,"name":"Public screen","kind":"esp32","connected":id<8,"sessionConnected":id<8,
            "transports":if id<8{json!(["network"])}else{json!([])},"renderProfile":if id<8{rich.clone()}else{Value::Null},
            "displayReports":if id<8{json!([{"publicationHash":format!("sha256:{}","a".repeat(64)),"pageId":"page","warning":null}])}else{json!([])}})
    }).collect::<Vec<_>>());
    source["instances"]=json!((0..32).map(|id|json!({"instanceId":format!("instance-{id}"),"sourceId":format!("instance-{id}"),
        "companionId":format!("00000000-0000-0000-0000-{id:012}"),"name":"Public panel","publicationHash":format!("sha256:{}","a".repeat(64)),
        "connected":id<8,"armed":false,"transport":"network","sessionId":"public-session","generation":"1","profileOwned":false})).collect::<Vec<_>>());
    let wire = public(source.clone(), firmware.clone(), &[], false, 0).unwrap();
    assert_eq!(wire["renderProfiles"], json!([rich]));
    assert_eq!(wire["host"]["clients"][0]["renderProfile"], 0);
    assert!(serde_json::to_vec(&wire).unwrap().len() < MAX_BYTES);
    source["clients"][0]["renderProfile"] = compact.clone();
    let usb = json!({"device":{"renderProfile":compact}});
    let distinct = public(source, firmware, &[usb], false, 0).unwrap();
    assert_eq!(distinct["renderProfiles"].as_array().unwrap().len(), 2);
    assert_eq!(
        distinct["usb"]["devices"][0]["device"]["renderProfile"],
        distinct["host"]["clients"][0]["renderProfile"]
    );
    assert_ne!(
        distinct["host"]["clients"][0]["renderProfile"],
        distinct["host"]["clients"][1]["renderProfile"]
    );
}
