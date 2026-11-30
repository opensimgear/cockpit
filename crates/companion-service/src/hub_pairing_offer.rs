use super::*;

impl Hub {
    /// Correlate an offer with its exact responder without releasing pairing material.
    pub fn pairing_offer_responder(&self, offer_id: &str) -> Option<Value> {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let now = self.now_ms().max(inner.last_now);
        let (id, pending) = inner
            .pending
            .iter()
            .find(|(_, pending)| pending.offer_id == offer_id && pending.expires > now)?;
        Some(json!({"requestId":id,"companionId":pending.companion_id,
            "state":if pending.token.is_some() { "paired" } else { "awaiting-approval" }}))
    }

    /// Cancel only the selected native offer and its undecided responders.
    pub fn cancel_pairing_offer(&self, offer_id: &str) {
        let mut inner = self.mutation();
        if inner
            .offer
            .as_ref()
            .is_some_and(|offer| offer.id == offer_id)
        {
            inner.offer = None;
        }
        if inner
            .code_offer
            .as_ref()
            .and_then(|code| code.offer_id.as_deref())
            == Some(offer_id)
        {
            inner.code_offer = None;
        }
        let cancelled = inner
            .pending
            .iter()
            .filter(|(_, pending)| pending.offer_id == offer_id && pending.token.is_none())
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in cancelled {
            Self::notify_pairing(&mut inner, &id, Some("Pairing was cancelled by Cockpit."));
            inner.pending.remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_cancel_retires_only_its_offer_and_undecided_response() {
        let hub = Hub::new("pairing-scope-host".into(), Arc::new(NullSourceSink));
        let offer = || {
            hub.command(&json!({"command":"companion_pair_offer"}))
                .unwrap()
        };
        let respond = |offer: &Value, id: &str| {
            hub.handle_wire(
                json!({"type":"pair","secret":offer["secret"],
            "companionId":id,"name":"Screen"}),
                id,
                hub.now_ms(),
            )
        };
        let first = offer();
        let first_offer = first["offerId"].as_str().unwrap();
        assert!(hub.pairing_offer_responder(first_offer).is_none());
        let response = respond(&first, "first");
        assert_eq!(response["type"], "pair-pending");
        let observed = hub.pairing_offer_responder(first_offer).unwrap();
        assert_eq!(observed["requestId"], response["requestId"]);
        assert_eq!(observed["state"], "awaiting-approval");
        assert!(observed.get("secret").is_none());
        let next = offer();
        let next_offer = next["offerId"].as_str().unwrap();
        hub.cancel_pairing_offer(first_offer);
        assert!(hub.pairing_offer_responder(first_offer).is_none());
        let other = respond(&next, "second");
        assert_eq!(other["type"], "pair-pending");
        hub.cancel_pairing_offer(next_offer);
        assert!(hub.pairing_offer_responder(next_offer).is_none());
        assert_eq!(respond(&next, "third")["ok"], false);
    }
}
