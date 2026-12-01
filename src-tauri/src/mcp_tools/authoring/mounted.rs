use super::*;

/// Apply and validate one mounted profile editor change without side effects.
/// The returned document remains a draft: incomplete graph wiring is reported
/// by the compiler and is intentionally accepted here.
pub(crate) fn apply_profile_editor_change(
    current_document: &Value,
    current_assignments: &[Value],
    request: &Value,
) -> Result<(Value, Vec<Value>), String> {
    let request_bytes = serde_json::to_vec(request).map_err(|error| error.to_string())?;
    if request_bytes.len() > osg_profiles::MAX_EDITOR_REQUEST_BYTES {
        return Err("Profile editor change exceeds the native request limit.".into());
    }
    let object = request
        .as_object()
        .ok_or("Profile editor change must be a JSON object.")?;
    let has_document = object.contains_key("document");
    let has_edits = object.contains_key("edits");
    let has_assignments = object.contains_key("assignments");
    if has_document && has_edits {
        return Err("A full document cannot be combined with typed edits.".into());
    }
    if !has_document && !has_edits && !has_assignments {
        return Err("Supply a document, typed edits, or replacement assignments.".into());
    }

    let current = ProfileDocument::parse_draft(
        &serde_json::to_vec(current_document).map_err(|error| error.to_string())?,
    )?;
    let mut document = if has_document {
        ProfileDocument::parse_draft(
            &serde_json::to_vec(&request["document"]).map_err(|error| error.to_string())?,
        )?
    } else {
        current.clone()
    };
    if has_edits {
        edits(&mut document, &request["edits"]).map_err(|failure| {
            failure["error"]["message"]
                .as_str()
                .unwrap_or("Typed profile edit is invalid.")
                .to_owned()
        })?;
    }
    document = ProfileDocument::parse_draft(
        &serde_json::to_vec(&document).map_err(|error| error.to_string())?,
    )?;
    if document.id != current.id || document.revision != current.revision {
        return Err("A mounted profile edit must preserve its profile ID and revision.".into());
    }
    if current.id == osg_profiles::DEFAULT_PROFILE_ID && document.name != "Default" {
        return Err("The built-in Default profile keeps its protected name.".into());
    }

    let mut assignments: Vec<osg_profiles::store::LocalAssignment> = if has_assignments {
        serde_json::from_value(request["assignments"].clone())
            .map_err(|error| format!("Invalid local assignments: {error}"))?
    } else {
        serde_json::from_value(Value::Array(current_assignments.to_vec()))
            .map_err(|error| format!("Invalid current local assignments: {error}"))?
    };
    if !has_assignments {
        prune_assignments(&document, &mut assignments);
    }
    if assignments.len() > 64
        || assignments
            .iter()
            .map(|assignment| assignment.ports.len())
            .sum::<usize>()
            > 1024
    {
        return Err(
            "Local assignments exceed the documented 64 assignment or 1024 port limit.".into(),
        );
    }
    osg_profiles::store::validate_assignments(&document, &assignments)?;
    let document = serde_json::to_value(document).map_err(|error| error.to_string())?;
    let assignments = assignments
        .into_iter()
        .map(serde_json::to_value)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec(&json!({"document":document,"assignments":assignments}))
        .map_err(|error| error.to_string())?;
    if bytes.len() > osg_profiles::MAX_EDITOR_REQUEST_BYTES {
        return Err("The amended draft exceeds the native request limit.".into());
    }
    Ok((document, assignments))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_editor_change_preserves_identity_revision_and_prunes_removed_assignments() {
        let current =
            serde_json::to_value(osg_profiles::new_document("Original").unwrap()).unwrap();
        let edited = apply_profile_editor_change(
            &current,
            &[json!({"resourceId":"removed-resource","sourceId":"source","ports":[]})],
            &json!({"edits":[{"kind":"set_name","name":"Edited"}]}),
        )
        .unwrap();
        assert_eq!(edited.0["id"], current["id"]);
        assert_eq!(edited.0["revision"], current["revision"]);
        assert_eq!(edited.0["name"], "Edited");
        assert_eq!(edited.1, Vec::<Value>::new());
    }

    #[test]
    fn profile_editor_change_rejects_identity_revision_and_default_name_changes() {
        let current = serde_json::to_value(osg_profiles::default_document()).unwrap();
        let mut changed_id = current.clone();
        changed_id["id"] = json!(uuid::Uuid::new_v4().to_string());
        assert!(
            apply_profile_editor_change(&current, &[], &json!({"document":changed_id})).is_err()
        );

        let mut changed_revision = current.clone();
        changed_revision["revision"] = json!(2);
        assert!(
            apply_profile_editor_change(&current, &[], &json!({"document":changed_revision}))
                .is_err()
        );

        assert!(apply_profile_editor_change(
            &current,
            &[],
            &json!({"edits":[{"kind":"set_name","name":"Renamed"}]})
        )
        .is_err());
    }

    #[test]
    fn profile_editor_change_requires_one_authoring_form_and_rejects_ambiguous_inputs() {
        let current = serde_json::to_value(osg_profiles::default_document()).unwrap();
        assert!(apply_profile_editor_change(&current, &[], &json!({})).is_err());
        assert!(apply_profile_editor_change(
            &current,
            &[],
            &json!({"document":current,"edits":[]})
        )
        .is_err());
    }

    #[test]
    fn profile_editor_change_validates_explicit_local_assignment_replacement() {
        let current = serde_json::to_value(osg_profiles::default_document()).unwrap();
        let (document, assignments) =
            apply_profile_editor_change(&current, &[], &json!({"assignments":[]})).unwrap();
        assert_eq!(document, current);
        assert!(assignments.is_empty());
        assert!(apply_profile_editor_change(
            &current,
            &[],
            &json!({"assignments":[{"resourceId":"absent","sourceId":"source","ports":[]}]})
        )
        .is_err());
        assert!(apply_profile_editor_change(&current, &[], &json!({"assignments":[{}]})).is_err());
    }
}
