use super::{definitions, json, Value};

fn uuid() -> Value {
    json!({"type":"string","format":"uuid","minLength":36,"maxLength":36})
}

fn hash() -> Value {
    json!({"type":"string","pattern":"^sha256:[a-f0-9]{64}$","minLength":71,"maxLength":71})
}

fn bytes(minimum: usize) -> Value {
    json!({"type":"integer","minimum":minimum,"maximum":8 * 1024 * 1024})
}

fn inputs(uploaded: bool) -> Value {
    let dimension = json!({"type":"integer","minimum":1,"maximum":8192});
    let scalar = json!({"type":["boolean","number","string"],"maxLength":120});
    let mut variants = vec![
        json!({"type":"object","additionalProperties":false,"required":["kind","source","parameters","width","height"],
            "properties":{"kind":{"const":"widget"},"source":{"type":"object"},
                "parameters":{"type":"object","maxProperties":64,"additionalProperties":scalar},
                "width":dimension,"height":dimension}}),
        json!({"type":"object","additionalProperties":false,"required":["kind","draft","sources"],
            "properties":{"kind":{"const":"panel"},"draft":{"type":"object"},
                "sources":{"type":"array","maxItems":256,"items":{"type":"object"}}}}),
    ];
    if uploaded {
        variants.push(
            json!({"type":"object","additionalProperties":false,"required":["kind","uploadId"],
            "properties":{"kind":{"const":"uploaded"},"uploadId":uuid()}}),
        );
    }
    json!({"oneOf":variants})
}

pub(crate) fn validate_input(input: &Value) -> Result<(), String> {
    definitions::validate(&inputs(false), input, "input")
}

pub(super) fn catalogue() -> Vec<Value> {
    use definitions::tool;
    let target = json!({"type":"object","additionalProperties":false,"required":["kind","motion","audio"],
        "properties":{"kind":{"const":"browser"},"motion":{"type":"boolean"},"audio":{"type":"boolean"}}});
    vec![
        tool("designer_compile_upload_begin", "Reserve a bounded upload for one widget or panel compiler input JSON document. Inputs within the MCP request limit can go directly to designer_compile_start.",
            vec![("byteLength",bytes(1)),("expectedHash",hash())], &["byteLength","expectedHash"]),
        tool("designer_compile_upload_chunk", "Append at most 48 KiB of base64-encoded compiler input at the returned byte offset. An exact repeated chunk returns the current offset.",
            vec![("uploadId",uuid()),("offset",bytes(0)),("base64",json!({"type":"string","minLength":4,"maxLength":65536}))],
            &["uploadId","offset","base64"]),
        tool("designer_compile_start", "Compile one widget or panel for the browser using the same compiler as the Cockpit designer. This queues a private job without saving, publishing, assigning, or delivering output.",
            vec![("input",inputs(true)),("target",target)], &["input","target"]),
        tool("designer_compile_status", "Read progress, diagnostics, or the successful artifact identity for your designer compilation.",
            vec![("compileId",uuid())], &["compileId"]),
        tool("designer_compiled_read", "Read one bounded byte chunk of your exact immutable designer artifact.",
            vec![("artifactId",uuid()),("expectedHash",hash()),("offset",json!({"type":"integer","minimum":0,"maximum":32 * 1024 * 1024}))],
            &["artifactId","expectedHash","offset"]),
        tool("designer_compile_cancel", "Cancel your exact queued or running designer compilation. A completed artifact remains readable.",
            vec![("compileId",uuid())], &["compileId"]),
    ]
}

#[cfg(test)]
#[test]
fn compiler_catalogue_validates_typed_inputs_and_the_streaming_upload() {
    let widget =
        json!({"kind":"widget","width":24,"height":24,"source":{},"parameters":{"mode":"test"}});
    let panel = json!({"kind":"panel","draft":{},"sources":[{}]});
    assert!(validate_input(&widget).is_ok());
    assert!(validate_input(&panel).is_ok());
    assert!(validate_input(
        &json!({"kind":"widget","source":{},"parameters":{},"width":0,"height":24})
    )
    .is_err());
    assert!(validate_input(&json!({"kind":"panel","draft":{},"sources":[],"path":"a"})).is_err());
    let catalogue = catalogue();
    assert_eq!(catalogue.len(), 6);
    let start = &catalogue[2]["inputSchema"];
    let job = json!({"operationId":uuid::Uuid::new_v4(),"input":widget,"target":{"kind":"browser","motion":false,"audio":false}});
    assert!(definitions::validate(start, &job, "arguments").is_ok());
    let mut wrong_target = job;
    wrong_target["target"]["kind"] = json!("esp32");
    assert!(definitions::validate(start, &wrong_target, "arguments").is_err());
    let upload = &catalogue[1]["inputSchema"];
    assert!(definitions::validate(
        upload,
        &json!({"uploadId":uuid::Uuid::new_v4(),"offset":0,"base64":"e30="}),
        "arguments"
    )
    .is_ok());
    assert!(definitions::is_mutation("designer_compile_upload_chunk"));
    assert!(definitions::is_streaming("designer_compile_upload_chunk"));
    assert!(!definitions::is_mutation("designer_compile_status"));
}
