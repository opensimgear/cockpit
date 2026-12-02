//! Bounded text uses precompiled glyph rasters, never runtime font rendering.
use super::*;

pub(super) fn validate(a: &Value) -> Result<(), String> {
    let Some(runs) = a.get("textRuns") else {
        return Ok(());
    };
    for run in list(runs, 0, 8)? {
        object(run, &["signal", "positions"], &[])?;
        let signal = a["behavior"]["signals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == run["signal"] && s["type"] == "text")
            .ok_or("Text run requires a text signal.")?;
        let length = signal["maxLength"].as_u64().unwrap() as usize;
        let characters: Vec<String> = signal["characters"]
            .as_str()
            .unwrap()
            .chars()
            .filter(|c| *c != ' ')
            .map(|c| c.to_string())
            .collect();
        for position in list(&run["positions"], length, length)? {
            let keys: Vec<&str> = characters.iter().map(String::as_str).collect();
            for frame_id in object(position, &keys, &[])?.values() {
                stable(frame_id)?;
                ensure(
                    a["frames"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|frame| frame["id"] == *frame_id && frame.get("selector").is_none()),
                    "Text glyph must reference a compiled raster frame.",
                )?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn glyph_runs_require_complete_bounded_raster_maps() {
        let mut a = json!({"behavior":{"signals":[{"id":"label","type":"text","maxLength":2,"characters":" 01"}]},"frames":[{"id":"zero"},{"id":"one"}],"textRuns":[{"signal":"label","positions":[{"0":"zero","1":"one"},{"0":"zero","1":"one"}]}]});
        assert!(validate(&a).is_ok());
        a["textRuns"][0]["positions"][0]
            .as_object_mut()
            .unwrap()
            .remove("1");
        assert!(validate(&a).is_err());
        a["textRuns"][0]["positions"][0]["1"] = json!("missing");
        assert!(validate(&a).is_err());
        a["textRuns"][0]["positions"][0]["1"] = json!("one");
        a["frames"][0]["selector"] = json!({});
        assert!(validate(&a).is_err());
    }
}
