use super::*;

#[test]
fn discovery_removal_requires_approved_effective_plan_even_for_unregistered_mcp() {
    let manager=GatewayManager::mcp_test_manager();
    let client=crate::mcp_tools::native_client("discovery-approval-native");
    manager.mcp_authorize_client(&client,true);
    let directory=crate::test_directory();
    let root=directory.path().join("fixture");
    std::fs::create_dir(&root).unwrap();
    let executable=root.join("Fixture.exe");
    std::fs::write(&executable,b"fixture").unwrap();
    let added=manager.mcp_request(json!({"command":"game_add","clientId":client,"name":"Fixture",
        "installPath":root,"executable":executable}));
    assert_eq!(added["ok"],true,"{added}");
    std::fs::remove_file(&executable).unwrap();
    std::fs::remove_dir(&root).unwrap();
    let review=manager.stage_mcp_test_discovery(vec![]);
    let entry=review["entries"].as_array().unwrap().iter().find(|entry|entry["action"]=="remove").unwrap();
    let mut request=json!({"command":"game_discovery_apply","clientId":client,"scanId":review["scanId"],
        "actions":[{"id":entry["id"],"selected":true}]});
    let authority=manager.mcp_approval_authorization(&client).unwrap();
    let before=manager.games.status()["libraryRevision"].clone();
    let (revision,count,fingerprint,summaries)=manager.mcp_discovery_approval_preview(&request,&authority).unwrap().unwrap();
    assert_eq!(count,1);
    assert_eq!(summaries.len(),1);
    assert!(summaries[0].starts_with("Fixture ["));
    assert!(summaries[0].contains("remove installation at "));
    assert!(summaries[0].contains("fixture"));
    assert_eq!(before,revision);
    assert_eq!(manager.games.status()["libraryRevision"],before,"preview must not publish");
    assert_eq!(manager.mcp_request(request.clone())["ok"],false);
    assert_eq!(manager.request(request.clone())["ok"],false);
    let mut anonymous=request.clone();anonymous["clientId"]=json!("unregistered-discovery-client");
    assert_eq!(manager.mcp_request(anonymous)["ok"],false);
    request["expectedRevision"]=json!(revision);
    request["expectedPlan"]=json!("0".repeat(64));
    let mismatch=manager.mcp_approved_discovery_apply(request.clone(),authority.clone());
    assert_eq!(mismatch["ok"],false,"{mismatch}");
    assert!(mismatch["error"].as_str().unwrap().contains("plan changed"));
    request["expectedPlan"]=json!(fingerprint);
    request["expectedRevision"]=json!(revision+1);
    assert_eq!(manager.mcp_approved_discovery_apply(request.clone(),authority.clone())["ok"],false);
    request["expectedRevision"]=json!(revision);
    let accepted=manager.mcp_approved_discovery_apply(request,authority);
    assert_eq!(accepted["ok"],true,"{accepted}");
    assert_eq!(manager.games.status()["libraryRevision"],revision+1);
    manager.shutdown();
}
