use super::*;

#[test]
fn text_domains_admit_formatted_strings_and_enforce_assignment_bounds() {
    let text = json!({"type":"text","maxLength":8,"characters":"0123456789.-+ "});
    let mut signal = text.clone();
    signal["id"] = json!("display");
    signal["source"] = json!("input");
    signal["initial"] = json!("");
    let mut output = text.clone();
    output["id"] = json!("result");
    output["neutral"] = json!("");
    let mut d = json!({"version":1,"signals":[signal],"events":[{"id":"update","updates":["display"]}],"outputs":[output],"regions":[{"id":"r","initial":"ready","states":["ready"],"transitions":[{"id":"emit","from":"*","event":"update","actions":[{"type":"emit","port":"result","value":{"ref":"display"}}]}]}]});
    assert!(validate(&d).is_ok());
    assert!(accepts(&text, &json!("-123.4")));
    assert!(accepts(&text, &json!("")));
    for value in ["123456789", "é", "NaN", "\n"] {
        assert!(!accepts(&text, &json!(value)));
    }
    d["outputs"][0]["maxLength"] = json!(7);
    assert!(validate(&d).is_err());
    d["outputs"][0] = json!({"id":"result","type":"enum","values":["ready"],"neutral":"ready"});
    assert!(validate(&d).is_err());
    for chars in ["", "00", "é", "\n"] {
        let mut bad = text.clone();
        bad["characters"] = json!(chars);
        assert!(domain(&bad, &json!("")).is_err());
    }
}
