//! Read-only lifecycle fixture: deliberately send old text after cancellation.
use super::{json, log, receive, send, PathBuf, Value};
use std::io;

pub(super) fn handle(
    prompt: &str,
    session: &str,
    id: &Value,
    input: &mut impl Iterator<Item = io::Result<String>>,
    log_path: &PathBuf,
) -> bool {
    let phase = if prompt.ends_with("SYNTHETIC_RESET_SEED") {
        "seed"
    } else if prompt.ends_with("SYNTHETIC_RESET_WAIT") {
        "waiting"
    } else if prompt.ends_with("SYNTHETIC_RESET_NEXT") {
        "next"
    } else {
        return false;
    };
    let history_turns = prompt
        .lines()
        .filter(|line| line.starts_with("User: "))
        .count()
        .saturating_sub(1);
    log(
        log_path,
        json!({"event":"resetHistory","phase":phase,"pid":std::process::id(),
        "historyTurns":history_turns,"hasSeed":prompt.contains("SYNTHETIC_RESET_SEED")}),
    );
    if phase != "waiting" {
        return false;
    }
    let cancel = receive(input);
    assert_eq!(cancel["method"], "session/cancel");
    assert_eq!(cancel["params"]["sessionId"], session);
    send(
        json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":session,
        "update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"SYNTHETIC_OLD_RESET_LATE"}}}}),
    );
    log(
        log_path,
        json!({"event":"resetCancelled","pid":std::process::id(),
        "lateChunkSent":true}),
    );
    send(json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":"cancelled"}}));
    true
}
