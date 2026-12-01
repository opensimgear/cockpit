use super::{definitions::tool, json, schema, Value};

pub(super) fn catalogue() -> Vec<Value> {
    let uuid = || json!({"type":"string","format":"uuid","minLength":36,"maxLength":36});
    let revision = || json!({"type":"integer","minimum":0,"maximum":9_007_199_254_740_991u64});
    let source = json!({"oneOf":[
        {"type":"object","additionalProperties":false,"required":["kind","name"],
            "properties":{"kind":{"const":"blank"},"name":{"type":"string","minLength":1,"maxLength":80}}},
        {"type":"object","additionalProperties":false,"required":["kind","profileId","expectedRevision"],
            "properties":{"kind":{"enum":["copy","saved"]},"profileId":uuid(),
                "expectedRevision":{"type":"integer","minimum":1,"maximum":osg_profiles::MAX_REVISION}}}
    ]});
    let editor = json!({"oneOf":[{"type":"null"},
        {"type":"object","additionalProperties":false,"required":["editorId","editorRevision"],
            "properties":{"editorId":uuid(),"editorRevision":revision()}}
    ]});
    vec![
        tool("profile_editor_status", "Observe the mounted Profiles editor identity, base revision, dirty and busy state. A private attachment is required to read the unsaved draft.", vec![], &[]),
        tool("profile_editor_begin", "Open a blank, copied or saved draft in the visible Profiles editor and return a private session. Supply the observed clean editor or explicit null. Copy and saved sources require the exact saved revision. A dirty editor must be closed before opening another draft.",
            vec![("binding",json!({"const":"visible-editor"})),("source",source),("expectedEditor",editor)],
            &["binding","source","expectedEditor"]),
        tool("profile_editor_attach", "Attach to the exact visible Profiles editor and revision. This grants your MCP client private inspection of the current draft. It does not change the draft.",
            vec![("editorId",uuid()),("expectedEditorRevision",revision())], &["editorId","expectedEditorRevision"]),
        tool("profile_editor_read", "Read the attached unsaved profile document and its local assignments as UTF-8 JSON in base64 chunks. For every later offset pass the first chunk's editor revision and draft hash.",
            vec![("sessionId",uuid()),("offset",json!({"type":"integer","minimum":0,"maximum":osg_profiles::MAX_EDITOR_REQUEST_BYTES})),
                ("expectedEditorRevision",revision()),("expectedDraftHash",json!({"type":"string","minLength":71,"maxLength":71,"pattern":"^sha256:[a-f0-9]{64}$"}))],
            &["sessionId"]),
        tool("profile_editor_release", "Release your Profiles editor attachment. The unsaved draft remains in the Profiles editor.",
            vec![("sessionId",uuid())], &["sessionId"]),
        tool("profile_editor_change", "Edit the exact attached Profiles working copy. Supply typed edits or a full document with the same identity and revision. Local assignments may be replaced separately. The changes enter the editor's undo history without saving or activating the profile.",
            vec![("sessionId",uuid()),("expectedEditorRevision",revision()),
                ("edits",json!({"type":"array","minItems":1,"maxItems":256,"items":schema::reference("Edit")})),
                ("document",schema::reference("ProfileDocument")),
                ("assignments",json!({"type":"array","maxItems":64,"items":schema::reference("LocalAssignment")}))],
            &["sessionId","expectedEditorRevision"]),
        tool("profile_editor_history", "Undo or redo one step in the exact attached Profiles editor revision through its own history. Unavailable steps are rejected. This does not save or activate the profile.",
            vec![("sessionId",uuid()),("expectedEditorRevision",revision()),("action",json!({"enum":["undo","redo"]}))],
            &["sessionId","expectedEditorRevision","action"]),
        tool("profile_editor_save", "Save the exact attached Profiles working copy and its local assignments. Use save-only to persist without applying, or replace-own-active to also attempt replacement of this profile's exact observed active run. Check both effects and saveApplication.",
            vec![("sessionId",uuid()),("editorId",uuid()),("expectedEditorRevision",revision()),
                ("expectedSavedRevision",json!({"type":["integer","null"],"minimum":1,"maximum":osg_profiles::MAX_REVISION})),
                ("expectedActiveOwner",super::definitions::owner()),
                ("apply",json!({"enum":["save-only","replace-own-active"]}))],
            &["sessionId","editorId","expectedEditorRevision","expectedSavedRevision","expectedActiveOwner","apply"]),
        tool("profile_editor_discard", "Close the exact attached Profiles draft. Dirty drafts require approval in the Cockpit review dialog. Poll operation_status using the original operationId. Saved and applied profiles are preserved.",
            vec![("sessionId",uuid()),("expectedEditorRevision",revision())],
            &["sessionId","expectedEditorRevision"]),
    ]
}
