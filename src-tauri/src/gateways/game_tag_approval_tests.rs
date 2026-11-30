use super::*;

#[test]
fn native_tag_removals_require_approval_and_pin_assignments_and_authority() {
    let manager=GatewayManager::mcp_test_manager();
    let client=crate::mcp_tools::native_client("tag-removal-approval");
    manager.mcp_authorize_client(&client,true);
    let directory=crate::test_directory();
    let executable=directory.path().join("Game.exe");
    std::fs::write(&executable,b"fixture").unwrap();
    let added=manager.mcp_request(json!({"command":"game_add","clientId":client,"name":"Tagged game",
        "installPath":directory.path(),"executable":executable}));
    assert_eq!(added["ok"],true,"{added}");
    let game=added["state"]["games"]["addedGameId"].clone();
    let assigned=manager.mcp_request(json!({"command":"game_tags_save","clientId":client,"gameId":game,
        "tagIds":["racing","simulation"],"expectedTagIds":[]}));
    assert_eq!(assigned["ok"],true,"{assigned}");
    let before=manager.games.status();
    let mut request=json!({"command":"game_tag_definitions_save","clientId":client,
        "tags":{},"expectedTags":before["tags"]});
    let authority=manager.mcp_approval_authorization(&client).unwrap();
    let (revision,count,assignments,names)=manager.mcp_tag_approval_preview(&request,&authority).unwrap().unwrap();
    assert_eq!(count,before["tags"].as_object().unwrap().len());
    assert_eq!(assignments,2);
    assert_eq!(names.len(),4);
    assert!(names.iter().all(|name|name.contains('[')));
    assert_eq!(manager.games.status()["libraryRevision"],revision,"preview must not publish");
    assert_eq!(manager.mcp_request(request.clone())["ok"],false);
    assert_eq!(manager.request(request.clone())["ok"],false);
    let mut anonymous=request.clone();anonymous["clientId"]=json!("unregistered-tag-client");
    assert_eq!(manager.mcp_request(anonymous)["ok"],false);
    request["expectedRevision"]=json!(revision);
    assert_eq!(manager.mcp_request(request.clone())["ok"],false,"forged revision cannot approve removal");
    assert!(manager.mcp_tag_approval_preview(&request,&authority).is_err());
    let mut wrong=request.clone();wrong["expectedRevision"]=json!("1");
    assert_eq!(manager.mcp_approved_tag_definitions(wrong,authority.clone())["ok"],false);
    let changed=manager.mcp_request(json!({"command":"game_tags_save","clientId":client,"gameId":game,
        "tagIds":["racing"],"expectedTagIds":["racing","simulation"]}));
    assert_eq!(changed["ok"],true,"{changed}");
    let stale=manager.mcp_approved_tag_definitions(request.clone(),authority.clone());
    assert_eq!(stale["ok"],false,"{stale}");
    assert!(stale["error"].as_str().unwrap().contains("changed"));
    request["expectedRevision"]=manager.games.status()["libraryRevision"].clone();
    manager.mcp_authorize_client(&client,false);
    manager.mcp_authorize_client(&client,true);
    assert_eq!(manager.mcp_approved_tag_definitions(request.clone(),authority)["ok"],false);
    let approved=manager.mcp_approved_tag_definitions(request,manager.mcp_approval_authorization(&client).unwrap());
    assert_eq!(approved["ok"],true,"{approved}");
    assert_eq!(manager.games.status()["tags"],json!({}));
    let catalogue=manager.games.status()["catalogue"].clone();
    let tagged=catalogue.as_array().unwrap().iter().find(|entry|entry["id"]==game).unwrap();
    assert_eq!(tagged["tagIds"],json!([]));
    assert!(executable.is_file());
    manager.shutdown();
}

#[test]
fn adding_and_renaming_tags_remains_immediate_and_native_ui_can_remove() {
    let manager=GatewayManager::mcp_test_manager();
    let client=crate::mcp_tools::native_client("tag-add-rename");
    manager.mcp_authorize_client(&client,true);
    let authority=manager.mcp_approval_authorization(&client).unwrap();
    let before=manager.games.status()["tags"].clone();
    let mut next=before.clone();next["racing"]=json!("Driving");next["custom"]=json!("Custom");
    let request=json!({"command":"game_tag_definitions_save","clientId":client,"tags":next,"expectedTags":before});
    assert!(manager.mcp_tag_approval_preview(&request,&authority).unwrap().is_none());
    let accepted=manager.mcp_request(request);
    assert_eq!(accepted["ok"],true,"{accepted}");
    let malformed=json!({"command":"game_tag_definitions_save","clientId":client,"tags":{"bad":""},"expectedTags":next});
    assert!(manager.mcp_tag_approval_preview(&malformed,&authority).is_err());
    let mut wrong=malformed.clone();wrong["clientId"]=json!("different-client");
    assert!(manager.mcp_tag_approval_preview(&wrong,&authority).is_err());
    assert_eq!(manager.mcp_approved_tag_definitions(wrong,authority.clone())["ok"],false);
    assert_eq!(manager.mcp_approved_tag_definitions(malformed,authority)["ok"],false);
    let ui=manager.request(json!({"command":"game_tag_definitions_save","clientId":"native-ui-tag-editor",
        "tags":{},"expectedTags":next}));
    assert_eq!(ui["ok"],true,"{ui}");
    manager.shutdown();
}
