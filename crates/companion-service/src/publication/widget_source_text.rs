//! Admission for the editable form of precompiled text runs.
use super::*;

fn references(value: &Value, texts: Option<&BTreeSet<&str>>) -> bool {
    match value {
        Value::Array(values) => values.iter().any(|v| references(v, texts)),
        Value::Object(fields) => {
            fields
                .get("ref")
                .and_then(Value::as_str)
                .is_some_and(|id| texts.is_none_or(|ids| ids.contains(id)))
                || texts.is_none() && fields.contains_key("state")
                || fields.values().any(|v| references(v, texts))
        }
        _ => false,
    }
}
pub(super) fn validate(source: &Value) -> Result<(), String> {
    let signals = source["behavior"]["signals"].as_array().unwrap();
    let texts = signals
        .iter()
        .filter(|s| s["type"] == "text")
        .map(|s| s["id"].as_str().unwrap())
        .collect::<BTreeSet<_>>();
    let mut runs = 0;
    let mut layers = BTreeSet::new();
    for node in source["scene"].as_array().unwrap() {
        if !references(node, Some(&texts)) {
            ensure(runs == 0, "Dynamic text must follow all other artwork.")?;
            continue;
        }
        runs += 1;
        layers.insert(node["id"].as_str().unwrap());
        ensure(
            runs <= 8 && node["kind"] == "text",
            "Invalid dynamic text layer.",
        )?;
        object(&node["text"], &["ref"], &[])?;
        ensure(
            node["text"]["ref"]
                .as_str()
                .is_some_and(|s| texts.contains(s)),
            "Dynamic text requires a direct text signal reference.",
        )?;
        let mut style = node.clone();
        style.as_object_mut().unwrap().remove("text");
        ensure(
            !references(&style, None),
            "Dynamic text appearance must be static.",
        )?;
        ensure(
            node["font"] == "mono"
                && node.get("align").is_none_or(|v| v == "left")
                && node.get("transform").is_none()
                && node["x"].is_number()
                && node["fontSize"].is_number(),
            "Dynamic text requires static left-aligned mono typography.",
        )?;
        ensure(
            node.get("stroke").is_none()
                || node["stroke"] == "none"
                || node["stroke"] == "transparent"
                || node.get("strokeWidth").is_none()
                || node["strokeWidth"].as_f64() == Some(0.),
            "Dynamic text does not support painted strokes.",
        )?;
    }
    for motion in source
        .get("motions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for field in ["from", "to"] {
            ensure(
                motion[field]
                    .as_object()
                    .is_some_and(|s| s.keys().all(|key| !texts.contains(key.as_str()))),
                "Text signals cannot select baked motions.",
            )?;
        }
        ensure(
            motion["tracks"].as_array().is_some_and(|tracks| {
                tracks
                    .iter()
                    .all(|track| track["node"].as_str().is_none_or(|id| !layers.contains(id)))
            }),
            "Dynamic text cannot have baked motion tracks.",
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_values_cannot_be_authored_as_controller_inputs() {
        let mut source = json!({"id":"text","title":"Text","size":{"width":96,"height":48},"parameters":[],"visualDomains":[],"inputs":[],"outputs":[],"hitRegions":[],"behavior":{"version":1,"signals":[{"id":"text","source":"local","type":"text","initial":"0","maxLength":2,"characters":"01"}],"events":[],"regions":[]},"scene":[{"id":"caption","kind":"text","x":2,"y":28,"text":{"ref":"text"},"font":"mono","fontSize":20}]});
        super::super::source(&source).unwrap();
        source["inputs"] = json!([{"id":"text","label":"Text","signal":"text","type":"text","maxLength":2,"characters":"01"}]);
        source["behavior"]["outputs"] =
            json!([{"id":"text","type":"text","neutral":"0","maxLength":2,"characters":"01"}]);
        assert!(super::super::source(&source)
            .unwrap_err()
            .contains("Text signals cannot publish controller inputs"));
    }

    #[test]
    fn overlapping_stroked_glyphs_cannot_compound_text_opacity() {
        let source = json!({"id":"text","title":"Text","size":{"width":96,"height":48},"parameters":[],"visualDomains":[],"inputs":[],"outputs":[],"hitRegions":[],"behavior":{"version":1,"signals":[{"id":"text","source":"input","type":"text","initial":"AV","maxLength":2,"characters":"AV"}],"events":[],"regions":[]},"scene":[{"id":"caption","kind":"text","x":16,"y":32,"text":{"ref":"text"},"font":"mono","fontSize":24,"fill":"#ff0000","opacity":0.5}]});
        for (paint, width) in [
            (json!("#00ff00"), json!(12)),
            (json!({"literal":"#00ff00"}), json!(12)),
            (json!("#00ff00"), json!({"literal":12})),
        ] {
            let mut stroked = source.clone();
            stroked["scene"][0]["stroke"] = paint;
            stroked["scene"][0]["strokeWidth"] = width;
            assert!(super::super::source(&stroked)
                .unwrap_err()
                .contains("painted strokes"));
        }
        for (paint, width) in [
            (None, Some(json!(12))),
            (Some(json!("none")), Some(json!(12))),
            (Some(json!("transparent")), Some(json!({"literal":12}))),
            (Some(json!("#00ff00")), None),
            (Some(json!({"literal":"#00ff00"})), Some(json!(0.))),
        ] {
            let mut harmless = source.clone();
            if let Some(paint) = paint {
                harmless["scene"][0]["stroke"] = paint;
            }
            if let Some(width) = width {
                harmless["scene"][0]["strokeWidth"] = width;
            }
            super::super::source(&harmless).unwrap();
        }
    }

    #[test]
    fn text_source_ports_and_artwork_pass_native_save_admission() {
        let mut source = json!({"id":"altitude","title":"Altitude","size":{"width":160,"height":40},"parameters":[],"visualDomains":[],"inputs":[],"outputs":[{"id":"altitude","label":"Altitude","type":"text","signal":"altitude","maxLength":8,"characters":"0123456789.- "}],"hitRegions":[],"behavior":{"version":1,"signals":[{"id":"altitude","source":"feedback","type":"text","initial":"","maxLength":8,"characters":"0123456789.- "}],"events":[{"id":"feedback","updates":["altitude"]}],"regions":[]},"scene":[{"id":"caption","kind":"text","x":2,"y":28,"text":{"ref":"altitude"},"font":"mono","fontSize":20}]});
        assert!(super::super::source(&source).is_ok());
        source["outputs"][0]["maxLength"] = json!(7);
        assert!(super::super::source(&source).is_err());
        source["outputs"][0]["maxLength"] = json!(8);
        source["scene"][0]["font"] = json!("sans");
        assert!(super::super::source(&source).is_err());
        source["scene"][0]["font"] = json!("mono");
        source["visualDomains"] = json!([{"signal":"altitude","values":[""]}]);
        assert!(super::super::source(&source).is_err());
    }
}
