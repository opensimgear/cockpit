use super::{definitions::tool, json, Value};

pub(super) fn catalogue() -> Vec<Value> {
    let uuid = || json!({"type":"string","format":"uuid","minLength":36,"maxLength":36});
    let revision = || json!({"type":"integer","minimum":0,"maximum":9_007_199_254_740_991u64});
    let bytes = |minimum| json!({"type":"integer","minimum":minimum,"maximum":8*1024*1024});
    let source = json!({"oneOf":[
        {"type":"object","additionalProperties":false,"required":["kind"],"properties":{"kind":{"const":"blank"}}},
        {"type":"object","additionalProperties":false,"required":["kind","id"],"properties":{"kind":{"const":"saved"},"id":{"type":"string","minLength":1,"maxLength":64,"pattern":"^[A-Za-z0-9][A-Za-z0-9_-]*$"}}}
    ]});
    let expected_editor = json!({"type":"object","additionalProperties":false,"required":["editorId","editorRevision"],
        "properties":{"editorId":uuid(),"editorRevision":revision()}});
    let edit = json!({"oneOf":[
        {"type":"object","additionalProperties":false,"required":["kind"],"properties":{"kind":{"enum":["undo","redo"]}}},
        {"type":"object","additionalProperties":false,"required":["kind","draft"],"properties":{"kind":{"const":"replace"},"draft":{"type":"object"}}},
        {"type":"object","additionalProperties":false,"required":["kind","uploadId"],"properties":{"kind":{"const":"replace"},"uploadId":uuid()}}
    ]});
    let target = json!({"type":"object","additionalProperties":false,
        "required":["kind","motion","audio"],"properties":{
            "kind":{"const":"browser"},"motion":{"type":"boolean"},"audio":{"type":"boolean"},
            "width":{"type":"integer","minimum":1,"maximum":2048},
            "height":{"type":"integer","minimum":1,"maximum":2048}
        }});
    let build = json!({"type":"object","additionalProperties":false,
        "required":["artifactHash","target"],"properties":{
            "artifactHash":{"type":"string","pattern":"^sha256:[a-f0-9]{64}$","minLength":71,"maxLength":71},
            "target":target,"expectedHostToken":{"type":"string","minLength":1,"maxLength":128}
        }});
    vec![
        tool("designer_editor_status", "Read the identity and revision of the visible panel or widget editor. Draft contents require an owned attachment.", vec![], &[]),
        tool("designer_editor_open", "Open a blank or saved panel or widget in the Cockpit designer and return a private session. Use exact saved workspace revisions and supply the observed identity and revision when replacing a visible clean editor. Dirty editors require an explicit discard.",
            vec![("kind",json!({"enum":["widget","panel"]})),("source",source),
                ("expectedWorkspaceRevision",revision()),("expectedLibraryRevision",revision()),("expectedEditor",expected_editor)],
            &["kind","source","expectedWorkspaceRevision","expectedLibraryRevision"]),
        tool("designer_editor_attach", "Attach to the exact visible designer and revision for private inspection. Attachment leaves the editor and saved workspace unchanged.",
            vec![("editorId",uuid()),("expectedEditorRevision",revision())], &["editorId","expectedEditorRevision"]),
        tool("designer_editor_inspect", "Read the attached unsaved designer draft as UTF-8 JSON in base64 chunks. Pass expectedEditorRevision for subsequent offsets. The session belongs to your MCP client.",
            vec![("sessionId",uuid()),("expectedEditorRevision",revision()),("offset",json!({"type":"integer","minimum":0,"maximum":8*1024*1024}))], &["sessionId"]),
        tool("designer_editor_release", "Release your designer attachment. The unsaved draft stays in the mounted editor.",
            vec![("sessionId",uuid())], &["sessionId"]),
        tool("designer_editor_edit", "Replace, undo, or redo the exact revision of your attached unsaved widget or panel. Replacement preserves the draft identity and uses the mounted editor validators. Inspect the new revision to read the draft.",
            vec![("sessionId",uuid()),("expectedEditorRevision",revision()),("edit",edit)], &["sessionId","expectedEditorRevision","edit"]),
        tool("designer_editor_discard", "Discard the exact revision of your attached widget or panel draft. Clean drafts close directly. Dirty drafts require approval in the Cockpit review dialog. The saved workspace keeps its existing revisions.",
            vec![("sessionId",uuid()),("expectedEditorRevision",revision())], &["sessionId","expectedEditorRevision"]),
        tool("designer_editor_prepare_save", "Compile the exact attached designer draft for Save. Use the returned expectedBuild and workspace revisions when saving. The saved workspace is unchanged.",
            vec![("sessionId",uuid()),("expectedEditorRevision",revision()),("expectedWorkspaceRevision",revision()),("expectedLibraryRevision",revision())],
            &["sessionId","expectedEditorRevision","expectedWorkspaceRevision","expectedLibraryRevision"]),
        tool("designer_editor_save", "Save the exact attached draft using the expectedBuild and revisions returned by Prepare Save. Widgets close after saving. Panels remain open and report companion assignment separately from the workspace commit.",
            vec![("sessionId",uuid()),("expectedEditorRevision",revision()),("expectedWorkspaceRevision",revision()),("expectedLibraryRevision",revision()),("expectedBuild",build)],
            &["sessionId","expectedEditorRevision","expectedWorkspaceRevision","expectedLibraryRevision","expectedBuild"]),
        tool("designer_editor_upload_begin", "Reserve a private upload of up to 8 MiB for a replacement designer draft JSON document.",
            vec![("byteLength",bytes(1)),("expectedHash",json!({"type":"string","pattern":"^sha256:[a-f0-9]{64}$","minLength":71,"maxLength":71}))], &["byteLength","expectedHash"]),
        tool("designer_editor_upload_chunk", "Append at most 48 KiB of base64 to your designer draft upload. An exact repeated chunk returns the current offset.",
            vec![("uploadId",uuid()),("offset",bytes(0)),("base64",json!({"type":"string","minLength":4,"maxLength":65536}))],
            &["uploadId","offset","base64"]),
    ]
}
