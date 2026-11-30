use super::*;

#[test]
fn external_approval_aliases_and_esp32_offers_are_rejected_before_service_initialization() {
    let runtime = runtime();
    for command in ["companion_approve", "companion_pair_approve", "pair_approve"] {
        let error = runtime.request_external(&json!({"command":command,"clientId":"external",
            "origin":"desktop","companion":{"origin":"desktop","approved":true}})).unwrap_err();
        assert!(error.contains("desktop approval"));
    }
    assert!(runtime.request_external(&json!({"command":"companion_revoke","clientId":"external",
        "companionId":"screen","expectedHostToken":"stale"})).unwrap_err().contains("desktop approval"));
    assert_eq!(runtime.request_external(&json!({"command":"companion_pair_offer","clientId":"external",
        "companion":{"kind":"esp32","autoApprove":true}})).unwrap_err(), "ESP32 pairing is temporarily unavailable.");
    assert!(runtime.services.get().is_none());
    assert!(runtime.metadata.get().is_none());
}

#[cfg(windows)]
#[test]
fn pairing_offer_auto_approval_comes_only_from_native_origin() {
    let runtime = runtime();
    let reservation = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = reservation.local_addr().unwrap().port();
    drop(reservation);
    call(&runtime, "companion_enable", json!({"address":"127.0.0.1","port":port,
        "advertisedHost":"127.0.0.1","discovery":false})).unwrap();
    let services = runtime.services().unwrap();
    for external in [true, false] {
        let request = json!({"command":"companion_pair_offer","clientId":"operator-one",
            "origin":if external {"desktop"} else {"mcp"},"autoApprove":external,
            "companion":{"kind":"desktop","origin":"desktop","autoApprove":external}});
        let offered = if external { runtime.request_external(&request) } else { runtime.request(&request) }.unwrap();
        let payload: Value = serde_json::from_str(offered["pairing"]["manualPayload"].as_str().unwrap()).unwrap();
        let paired = services.hub.handle_wire(json!({"type":"pair","secret":payload["secret"],
            "companionId":if external {"external-screen"} else {"local-screen"},
            "name":"Screen","approvalInReply":true}), "origin-peer", services.hub.now_ms());
        if external {
            assert_eq!(paired["type"], "pair-pending", "{paired}");
            assert!(paired.get("token").is_none());
            let status = services.hub.command(&json!({"command":"companion_status"})).unwrap();
            assert!(status["clients"].as_array().unwrap().is_empty());
        } else {
            assert_eq!(paired["type"], "paired", "{paired}");
            assert!(paired["token"].is_string());
        }
    }
    runtime.shutdown();
}
