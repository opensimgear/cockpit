use super::*;

impl GatewayManager {
    // The request router holds exclusive profile admission and has checked the
    // exact runtime owner before entering this path.
    pub(super) fn select_reviewed_profile(
        &self,
        request: &Value,
        authorization: Option<&McpAuthorization>,
    ) -> Result<Value, String> {
        let fields = ["command", "id", "expectedRevision", "selectionSource"];
        if request["selectionSource"] != "manual"
            || request
                .as_object()
                .is_none_or(|request| request.keys().any(|key| !fields.contains(&key.as_str())))
        {
            return Err("Select an exact saved profile manually.".into());
        }
        let id = request["id"]
            .as_str()
            .filter(|id| uuid::Uuid::parse_str(id).is_ok_and(|parsed| parsed.to_string() == *id))
            .ok_or("Provide a canonical saved profile ID.")?;
        let expected = request["expectedRevision"]
            .as_u64()
            .filter(|revision| (1..=osg_profiles::MAX_REVISION).contains(revision))
            .ok_or("Provide the exact saved profile revision.")?;
        let actual = self
            .profiles
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .saved_documents()
            .iter()
            .find(|document| document.id == id)
            .map(|document| document.revision)
            .ok_or("Profile not found.")?;
        if expected != actual {
            return Err(format!(
                "Profile revision conflict: expected {expected}, current {actual}."
            ));
        }

        let _authorized = self.mcp_authorization_guard(authorization)?;
        // Persist the manual pin first. A failed settings write must leave the
        // in-memory selection intact.
        self.automatic_manual_pin(id)?;
        self.invalidate_learning();
        let mut selected = self
            .profiles
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .request(&json!({"command":"profile_select","id":id,"selectionSource":"manual"}))?;
        selected["selectedRevision"] = json!(actual);
        self.decorate_profile_session(&mut selected);
        Ok(selected)
    }
}

#[cfg(test)]
#[test]
fn mcp_profile_selection_fences_revision_and_owner_without_changing_the_applied_run() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let tools = crate::mcp_tools::Tools::new(manager.clone());
    let client = "native-profile-selection-fixture";
    let native = crate::mcp_tools::native_client(client);
    manager.mcp_authorize_client(&native, true);
    let call = |tool, args| tools.call(tool, args, client);
    let document = call(
        "profile_create",
        json!({
            "name":"Select this saved profile","operationId":uuid::Uuid::new_v4(),
        }),
    )["data"]["document"]
        .clone();
    assert!(document["id"].is_string(), "{document}");
    let args = |revision, owner| {
        json!({"id":document["id"],"expectedRevision":revision,
        "expectedActiveOwner":owner,"operationId":uuid::Uuid::new_v4()})
    };
    let original = call("profile_status", json!({}));
    let epoch = || manager.profile_admission_epoch.load(Ordering::Acquire);
    let before = epoch();
    let stale = call("profile_select", args(json!(2), Value::Null));
    assert_eq!(stale["error"]["code"], "revision_conflict", "{stale}");
    let unchecked = manager.mcp_request(json!({"command":"profile_select","clientId":native,
        "id":document["id"],"expectedRevision":document["revision"],"selectionSource":"manual"}));
    assert_eq!(unchecked["ok"], false, "{unchecked}");
    assert_eq!(epoch(), before);
    assert_eq!(
        call("profile_status", json!({}))["data"]["session"],
        original["data"]["session"]
    );

    let applied = call(
        "profile_apply",
        json!({"id":osg_profiles::DEFAULT_PROFILE_ID,
        "expectedRevision":1,"expectedActiveOwner":null,"operationId":uuid::Uuid::new_v4()}),
    );
    assert_eq!(applied["ok"], true, "{applied}");
    let owner = applied["data"]["profileSession"]["owner"].clone();
    assert!(owner.is_object(), "{applied}");
    let before = epoch();
    let wrong_owner = call(
        "profile_select",
        args(document["revision"].clone(), Value::Null),
    );
    assert_eq!(
        wrong_owner["error"]["code"], "ownership_conflict",
        "{wrong_owner}"
    );
    assert_eq!(epoch(), before);
    let selection = args(document["revision"].clone(), owner.clone());
    let selected = call("profile_select", selection.clone());
    assert_eq!(selected["ok"], true, "{selected}");
    assert_eq!(selected["data"]["selectedRevision"], document["revision"]);
    assert_eq!(
        selected["data"]["session"]["selectedProfileId"],
        document["id"]
    );
    assert_eq!(selected["data"]["session"]["selectionMode"], "manual");
    assert_eq!(selected["data"]["profileSession"]["owner"], owner);
    assert_eq!(
        selected["data"]["profileSession"]["appliedSnapshot"],
        applied["data"]["profileSession"]["appliedSnapshot"]
    );
    assert_eq!(call("profile_select", selection), selected);
    assert_eq!(
        call("profile_stop", json!({"operationId":uuid::Uuid::new_v4()}))["ok"],
        true
    );
}
