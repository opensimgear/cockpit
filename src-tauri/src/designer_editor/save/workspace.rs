use super::*;

pub(super) fn validate_workspace(
    workspace: &Value,
    kind: Kind,
    draft: &Value,
    build: &Build,
) -> Result<Option<Value>, String> {
    let id = draft["id"]
        .as_str()
        .ok_or("The mounted designer draft has no identity.")?;
    let key = if kind == Kind::Widget {
        "sources"
    } else {
        "drafts"
    };
    if !workspace[key]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|row| row == draft))
    {
        return Err("The proposed workspace differs from the mounted draft.".into());
    }
    if kind == Kind::Widget {
        return Ok(None);
    }
    let publication =
        workspace["publications"][id]
            .as_array()
            .and_then(|rows| match rows.as_slice() {
                [publication] if publication["publicationHash"] == build.artifact_hash => {
                    Some(publication.clone())
                }
                _ => None,
            });
    publication
        .map(Some)
        .ok_or_else(|| "The proposed panel publication differs from the prepared build.".into())
}
