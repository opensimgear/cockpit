use super::{
    assistant_client, failure, retired_run, Admission, Ledger, Operation, State, Value,
    MAX_CLIENTS, MAX_OPERATIONS,
};

const MAX_URGENT_CLIENTS: usize = 64;
const MAX_URGENT_OPERATIONS: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Lane {
    Regular,
    Urgent,
}

impl Ledger {
    pub(in crate::mcp_tools) fn begin(
        &mut self,
        client: &str,
        id: &str,
        signature: String,
    ) -> Result<Admission, Value> {
        self.begin_in_lane(client, id, signature, Lane::Regular)
    }

    pub(in crate::mcp_tools) fn begin_urgent(
        &mut self,
        client: &str,
        id: &str,
        signature: String,
    ) -> Result<Admission, Value> {
        self.begin_in_lane(client, id, signature, Lane::Urgent)
    }

    fn begin_in_lane(
        &mut self,
        client: &str,
        id: &str,
        signature: String,
        lane: Lane,
    ) -> Result<Admission, Value> {
        let assistant = assistant_client(client);
        if assistant && self.assistant.active(client).is_none() {
            return Err(retired_run());
        }
        // The operation ID namespace is shared across both lanes, including
        // restored receipts. A different tool cannot reuse the same identity.
        if let Some(reply) = self.replay(client, id, &signature)? {
            return Ok(Admission::Reply(reply));
        }
        let (client_limit, operation_limit, client_error, operation_error) = match lane {
            Lane::Regular => (
                MAX_CLIENTS, MAX_OPERATIONS,
                "The MCP operation client limit has been reached. Reconcile native state and restart MCP before admitting a new client.",
                "The retained operation limit for this client has been reached. Reconcile native state before restarting MCP.",
            ),
            Lane::Urgent => (
                MAX_URGENT_CLIENTS, MAX_URGENT_OPERATIONS,
                "The MCP urgent operation client limit has been reached.",
                "The retained urgent operation limit for this client has been reached.",
            ),
        };
        let entries = if assistant {
            &mut self
                .assistant
                .active(client)
                .expect("checked assistant run")
                .operations
        } else {
            let has_lane = |client: &str, entries: &std::collections::BTreeMap<String, Operation>| {
                (lane == Lane::Regular && self.publication_chunks.contains_key(client))
                    || entries.values().any(|entry| entry.lane == lane)
            };
            if !self.clients.get(client).is_some_and(|entries| has_lane(client, entries))
                && self
                    .clients
                    .iter()
                    .filter(|(client, entries)| has_lane(client, entries))
                    .count()
                    >= client_limit
            {
                return Err(failure("capacity", client_error, false));
            }
            self.clients.entry(client.into()).or_default()
        };
        if entries.values().filter(|entry| entry.lane == lane).count() >= operation_limit {
            return Err(failure("capacity", operation_error, false));
        }
        entries.insert(
            id.into(),
            Operation {
                signature,
                proposal_id: None,
                profile_id: None,
                state: State::Pending,
                lane,
            },
        );
        Ok(Admission::Fresh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urgent_limits_leave_regular_admission_and_shared_replay_intact() {
        let mut ledger = Ledger::default();
        let owner = "urgent-0";
        for index in 0..MAX_URGENT_CLIENTS {
            assert!(matches!(
                ledger.begin_urgent(&format!("urgent-{index}"), "initial", "urgent".into()),
                Ok(Admission::Fresh)
            ));
        }
        let extra = ledger
            .begin_urgent("extra", "next", "urgent".into())
            .err()
            .unwrap();
        assert_eq!(extra["error"]["code"], "capacity");
        for index in 1..MAX_URGENT_OPERATIONS {
            assert!(matches!(
                ledger.begin_urgent(owner, &format!("urgent-{index}"), "urgent".into()),
                Ok(Admission::Fresh)
            ));
        }
        let full = ledger
            .begin_urgent(owner, "another", "urgent".into())
            .err()
            .unwrap();
        assert_eq!(full["error"]["code"], "capacity");
        assert!(matches!(
            ledger.begin_urgent(owner, "initial", "urgent".into()),
            Ok(Admission::Reply(_))
        ));
        let conflict = ledger
            .begin(owner, "initial", "regular".into())
            .err()
            .unwrap();
        assert_eq!(conflict["error"]["code"], "operation_conflict");
        assert!(matches!(
            ledger.begin(owner, "ordinary", "regular".into()),
            Ok(Admission::Fresh)
        ));
    }
}
