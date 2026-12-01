use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager, WebviewWindow};
use uuid::Uuid;

pub(crate) const LEASE_IDLE: Duration = Duration::from_secs(120);
const MAX_PENDING: usize = 8;

pub(crate) type SnapshotSender<T> = mpsc::SyncSender<Option<T>>;
pub(crate) type PendingSnapshots<T> = HashMap<Uuid, SnapshotSender<T>>;

pub(crate) fn queue_snapshot<T>(
    pending: &mut PendingSnapshots<T>,
    id: Uuid,
    sender: SnapshotSender<T>,
    stopped: bool,
) -> Result<(), String> {
    if stopped || pending.len() >= MAX_PENDING {
        return Err("The mounted editor is unavailable or busy.".into());
    }
    pending.insert(id, sender);
    Ok(())
}

pub(crate) fn answer_snapshot<T>(
    pending: &mut PendingSnapshots<T>,
    id: Uuid,
    snapshot: Option<T>,
) -> bool {
    pending
        .remove(&id)
        .is_some_and(|sender| sender.try_send(snapshot).is_ok())
}

pub(crate) fn sample<T>(
    app: &tauri::AppHandle,
    event: &str,
    editor: Option<Uuid>,
    include_draft: bool,
    queue: impl FnOnce(Uuid, SnapshotSender<T>) -> Result<u64, String>,
    clear: impl FnOnce(Uuid),
) -> Result<(u64, T), String> {
    let id = Uuid::new_v4();
    let (sender, receiver) = mpsc::sync_channel(1);
    let page = queue(id, sender)?;
    let payload = json!({"requestId":id,"editorId":editor,"includeDraft":include_draft});
    let received = app
        .emit_to(tauri::EventTarget::webview_window("main"), event, payload)
        .map(|()| receiver.recv_timeout(Duration::from_secs(2)));
    clear(id);
    let snapshot = received
        .ok()
        .and_then(Result::ok)
        .flatten()
        .ok_or("The requested editor is no longer visible in Cockpit.")?;
    Ok((page, snapshot))
}

pub(crate) struct Lease {
    pub(crate) owner: String,
    pub(crate) session_id: Uuid,
    pub(crate) editor_id: Uuid,
    pub(crate) touched: Instant,
}

impl Lease {
    pub(crate) fn current(slot: &mut Option<Self>, now: Instant) -> Option<&mut Self> {
        if slot
            .as_ref()
            .is_some_and(|lease| now.duration_since(lease.touched) >= LEASE_IDLE)
        {
            *slot = None;
        }
        slot.as_mut()
    }

    pub(crate) fn attach(
        slot: &mut Option<Self>,
        owner: &str,
        editor: Uuid,
        previous: Option<Uuid>,
        now: Instant,
    ) -> Result<Uuid, String> {
        if let Some(lease) = Self::current(slot, now) {
            if lease.editor_id == editor {
                if lease.owner != owner {
                    return Err("The mounted editor belongs to a different MCP client.".into());
                }
                lease.touched = now;
                return Ok(lease.session_id);
            }
            if Some(lease.session_id) != previous {
                return Err(
                    "The attachment changed while the mounted editor was being inspected.".into(),
                );
            }
        }
        let session_id = Uuid::new_v4();
        *slot = Some(Self {
            owner: owner.to_owned(),
            session_id,
            editor_id: editor,
            touched: now,
        });
        Ok(session_id)
    }

    pub(crate) fn owned<'a>(
        slot: &'a mut Option<Self>,
        owner: &str,
        session: Uuid,
        now: Instant,
    ) -> Result<&'a mut Self, String> {
        Self::current(slot, now)
            .filter(|lease| lease.owner == owner && lease.session_id == session)
            .ok_or_else(|| "Unknown, expired, or unowned mounted editor session.".into())
    }
}

pub(crate) fn canonical_id(request: &Value, field: &str) -> Result<Uuid, String> {
    request[field]
        .as_str()
        .and_then(|value| {
            Uuid::parse_str(value)
                .ok()
                .filter(|id| id.to_string() == value)
        })
        .ok_or_else(|| format!("Provide an exact canonical {field}."))
}

pub(crate) fn require_main(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "main"
        || !crate::local_document(
            &window.url().map_err(|error| error.to_string())?,
            window.app_handle().config().build.dev_url.as_ref(),
        )
    {
        return Err("Only the local Cockpit window can answer mounted editor requests.".into());
    }
    Ok(())
}
