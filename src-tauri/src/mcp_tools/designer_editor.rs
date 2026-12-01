use super::{definitions::tool, json, Value};

pub(super) fn catalogue() -> Vec<Value> {
    let uuid = || json!({"type":"string","format":"uuid","minLength":36,"maxLength":36});
    let revision = || json!({"type":"integer","minimum":0,"maximum":9_007_199_254_740_991u64});
    vec![
        tool("designer_editor_status", "Read the identity and revision of the visible panel or widget editor. Draft contents require an owned attachment.", vec![], &[]),
        tool("designer_editor_attach", "Attach to the exact visible designer and revision for private inspection. Attachment leaves the editor and saved workspace unchanged.",
            vec![("editorId",uuid()),("expectedEditorRevision",revision())], &["editorId","expectedEditorRevision"]),
        tool("designer_editor_inspect", "Read the attached unsaved designer draft as UTF-8 JSON in base64 chunks. Pass expectedEditorRevision for subsequent offsets. The session belongs to your MCP client.",
            vec![("sessionId",uuid()),("expectedEditorRevision",revision()),("offset",json!({"type":"integer","minimum":0,"maximum":8*1024*1024}))], &["sessionId"]),
        tool("designer_editor_release", "Release your designer attachment. The unsaved draft stays in the mounted editor.",
            vec![("sessionId",uuid())], &["sessionId"]),
    ]
}
