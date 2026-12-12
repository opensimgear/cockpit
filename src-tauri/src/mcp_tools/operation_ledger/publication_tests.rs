use super::super::{Admission, MAX_CLIENTS, MAX_OPERATIONS};
use super::*;
use crate::mcp_tools::{digest, ASSISTANT_RUN_PREFIX};
use std::mem::size_of;

fn append(ledger: &mut Ledger, client: &str, index: usize) -> (String, String, Value) {
    let id = Uuid::from_u128(index as u128 + 1).to_string();
    let signature = digest(&json!(["companion_publish_chunk", {"offset":index*8192}]));
    assert!(matches!(
        ledger.begin(client, &id, signature.clone()),
        Ok(Admission::Fresh)
    ));
    let reply = acknowledgement(&id, ((index + 1) * 8192) as u32);
    ledger.finish(client, &id, "companion_publish_chunk", &reply);
    (id, signature, reply)
}

#[test]
fn full_publication_keeps_bounded_acknowledgements_without_evicting_any_operation() {
    let mut ledger = Ledger::default();
    let client = "publisher";
    let mut serialized = 0;
    for index in 0..1664 {
        let (id, signature, reply) = append(&mut ledger, client, index);
        let retained = ledger.replay(client, &id, &signature).unwrap().unwrap();
        assert_eq!(retained, reply);
        serialized += serde_json::to_vec(&retained).unwrap().len();
    }
    let receipts = &ledger.publication_chunks[client];
    assert_eq!(receipts.len(), 1664);
    assert!(ledger.clients[client].is_empty());
    // Measure fields and heap strings, excluding map nodes and allocator overhead.
    let fields = receipts
        .values()
        .map(|ack| size_of::<(Uuid, Receipt)>() + ack.signature.len())
        .sum::<usize>();
    assert!(fields <= 192 * 1024, "{fields} bytes");
    assert!(serialized <= 160 * 1024, "{serialized} serialized bytes");
    eprintln!("1664 acknowledgements, {fields} retained field bytes, {serialized} serialized bytes");
    let first = Uuid::from_u128(1).to_string();
    let last = Uuid::from_u128(1664).to_string();
    assert_eq!(
        ledger.status(client, &last)["data"]["result"]["data"]["received"],
        13 * 1024 * 1024
    );
    assert_eq!(
        ledger
            .begin_urgent(client, &first, "other".into())
            .err()
            .unwrap()["error"]["code"],
        "operation_conflict"
    );
    assert_eq!(
        ledger.status("foreign", &first)["error"]["code"],
        "operation_unknown"
    );

    // A further acknowledgement falls back to ordinary retention. A failed
    // chunk and a different tool with identical result shape stay ordinary.
    let (overflow, signature, reply) = append(&mut ledger, client, 1664);
    let failed = Uuid::new_v4().to_string();
    ledger.begin(client, &failed, signature.clone()).unwrap();
    ledger.finish(
        client,
        &failed,
        "companion_publish_chunk",
        &json!({"ok":false,"error":{"code":"stale"}}),
    );
    let unrelated = Uuid::new_v4().to_string();
    ledger.begin(client, &unrelated, signature.clone()).unwrap();
    ledger.finish(
        client,
        &unrelated,
        "companion_publish_commit",
        &acknowledgement(&unrelated, 1),
    );
    assert_eq!(ledger.publication_chunks[client].len(), 1664);
    assert_eq!(ledger.clients[client].len(), 3);
    for index in 3..MAX_OPERATIONS {
        ledger
            .begin(client, &format!("write-{index}"), "ordinary".into())
            .unwrap();
    }
    assert_eq!(
        ledger.begin(client, "full", "more".into()).err().unwrap()["error"]["code"],
        "capacity"
    );
    assert_eq!(
        ledger
            .replay(client, &overflow, &signature)
            .unwrap()
            .unwrap(),
        reply
    );
    assert_eq!(
        ledger.cancel(client, &first)["data"]["result"],
        acknowledgement(&first, 8192)
    );
    assert!(matches!(
        ledger.begin_urgent(client, "abort", "urgent".into()),
        Ok(Admission::Fresh)
    ));
}

#[test]
fn malformed_or_failed_chunks_cannot_free_ordinary_capacity() {
    let mut ledger = Ledger::default();
    let client = "invalid";
    for index in 0..MAX_OPERATIONS {
        let id = Uuid::new_v4().to_string();
        let signature = digest(&json!(["companion_publish_chunk", index]));
        ledger.begin(client, &id, signature.clone()).unwrap();
        let mut reply = acknowledgement(&id, 1);
        let mut tool = "companion_publish_chunk";
        match index % 4 {
            0 => reply = json!({"ok":false,"error":{"code":"stale"}}),
            1 => reply["data"]["extra"] = json!("another result field"),
            2 => reply["operationId"] = json!(Uuid::new_v4()),
            _ => tool = "companion_publish_commit",
        }
        ledger.finish(client, &id, tool, &reply);
        assert_eq!(ledger.replay(client, &id, &signature).unwrap().unwrap(), reply);
    }
    assert!(ledger.publication_chunks.is_empty());
    assert_eq!(
        ledger.begin(client, "full", "more".into()).err().unwrap()["error"]["code"],
        "capacity"
    );
}

#[test]
fn chunk_only_clients_and_retired_assistants_remain_fenced() {
    let mut ledger = Ledger::default();
    for index in 0..MAX_CLIENTS {
        append(&mut ledger, &format!("client-{index}"), 0);
    }
    assert_eq!(
        ledger
            .begin("extra", "next", "ordinary".into())
            .err()
            .unwrap()["error"]["code"],
        "capacity"
    );
    let client = format!("{ASSISTANT_RUN_PREFIX}{}", Uuid::new_v4());
    ledger.start_assistant_run(&client);
    let (id, signature, reply) = append(&mut ledger, &client, 0);
    let operation = Uuid::parse_str(&id).unwrap();
    assert_eq!(
        ledger.assistant_receipt(&client, operation).unwrap().phase,
        Completed
    );
    assert_eq!(
        ledger.replay(&client, &id, &signature).unwrap().unwrap(),
        reply
    );
    ledger.retire_assistant_run(&client, true);
    assert!(!ledger.publication_chunks.contains_key(&client));
    assert_eq!(
        ledger.assistant_receipt(&client, operation).unwrap().phase,
        Completed
    );
    assert_eq!(
        ledger.status(&client, &id)["error"]["code"],
        "operation_unknown"
    );
    assert_eq!(
        ledger.begin(&client, &id, signature).err().unwrap()["error"]["code"],
        "access_denied"
    );
}
