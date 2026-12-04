use super::*;

const REVIEW_WINDOW: Duration = Duration::from_secs(60);

#[cfg(test)]
mod roster_tests {
    use super::*;
    #[test]
    fn exact_deadline_changes_only_lifecycle_fingerprint(){
        let mut intent=Intent{id:"PRIVATE-ID".into(),owner:"PRIVATE-OWNER".into(),kind:"browser".into(),
            expires:Instant::now()+Duration::from_secs(1),offer:None};
        let (first,reviewable,offer,delay)=intent.roster_signal();
        assert!(reviewable);assert!(offer.is_none());assert!(delay.unwrap()<=Duration::from_secs(1));
        assert_eq!(intent.roster_signal().0,first);
        intent.expires=Instant::now()-Duration::from_secs(1);
        let (expired,reviewable,_,delay)=intent.roster_signal();assert_ne!(expired,first);assert!(!reviewable);assert!(delay.is_none());
    }
    #[test]
    fn public_review_withdraws_at_existing_intent_deadline_without_getter(){
        let owner=Arc::new(Runtime::new(None,Arc::new(CompanionProvider::new(Arc::new(||1)))));
        let expires=Instant::now()+Duration::from_secs(1);
        *owner.pairing_intent.lock().unwrap()=Some(Intent{id:"PRIVATE-ID".into(),owner:"PRIVATE-OWNER".into(),kind:"browser".into(),expires,offer:None});
        let observations=crate::observations::Runtime::new();owner.observe_presence(&observations).unwrap();
        let mut reader=observations.broker().subscribe("deadline","mcp","companion.presence").unwrap();
        let deadline=Instant::now()+Duration::from_secs(3);let mut revision=None;
        loop{
            if let Some(frame)=reader.try_recv().unwrap(){if let Some(payload)=frame.payload{
                assert!(!payload.to_string().contains("PRIVATE"));
                if payload["pairingReviewable"]==true{revision=Some(payload["pairingRevision"].clone());}
                else if let Some(previous)=&revision{assert!(Instant::now()>=expires);assert_ne!(&payload["pairingRevision"],previous);break;}
            }}
            assert!(Instant::now()<deadline);std::thread::yield_now();
        }
        assert!(owner.metadata.get().is_none());assert!(owner.services.get().is_none());owner.shutdown();
    }
}

pub(super) struct Intent {
    id: String,
    owner: String,
    kind: String,
    expires: Instant,
    offer: Option<String>,
}

impl Intent {
    pub(super) fn roster_signal(&self) -> (Value, bool, Option<&str>, Option<Duration>) {
        let remaining=self.expires.saturating_duration_since(Instant::now());
        let active=!remaining.is_zero();
        (json!({"id":self.id,"offer":self.offer,"active":active}),active&&self.offer.is_none(),
            self.offer.as_deref(),active.then_some(remaining))
    }
    fn receipt(&self) -> Value {
        let remaining = self.expires.saturating_duration_since(Instant::now());
        let state = if remaining.is_zero() {
            "expired"
        } else if self.offer.is_some() {
            "presented"
        } else {
            "awaiting-desktop"
        };
        json!({"id":self.id,"kind":self.kind,"state":state,"ttlMs":remaining.as_millis()})
    }
}

impl Runtime {
    pub(super) fn add_pairing_intent(&self, state: &mut Value, owner: Option<&str>) {
        if owner.is_none() {
            state["pairingRequest"] = Value::Null;
        }
        let slot = self
            .pairing_intent
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(intent) = slot.as_ref().filter(|intent| {
            owner.map_or_else(
                || intent.expires > Instant::now(),
                |owner| intent.owner == owner,
            )
        }) {
            let mut receipt = intent.receipt();
            if let (Some(offer), Some(Ok(services))) =
                (intent.offer.as_deref(), self.services.get())
            {
                if let Some(responder) = services.hub.pairing_offer_responder(offer) {
                    receipt["responder"] = responder;
                }
            }
            state["pairingRequest"] = receipt;
        }
    }

    pub(super) fn pairing_offer(
        &self,
        services: &Services,
        owner: &str,
        payload: &Value,
        external: bool,
    ) -> Result<Value, String> {
        let _listener = self.listener_gate.lock().unwrap_or_else(|p| p.into_inner());
        if self.stopped.load(Ordering::Acquire) {
            return Err("Companion service is stopped.".into());
        }
        let mut slot = self
            .pairing_intent
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if external {
            let kind = payload["kind"]
                .as_str()
                .filter(|kind| matches!(*kind, "browser" | "desktop" | "mobile"))
                .ok_or("Choose a supported companion type.")?;
            check_listener(services, kind)?;
            if slot.as_ref().is_some_and(|intent| {
                intent.expires > Instant::now()
                    && intent
                        .offer
                        .as_deref()
                        .and_then(|offer| services.hub.pairing_offer_responder(offer))
                        .is_none_or(|response| response["state"] != "paired")
            }) {
                return Err(
                    "A companion pairing request is already active. Finish or cancel it first."
                        .into(),
                );
            }
            if let Some(offer) = slot.take().and_then(|intent| intent.offer) {
                services.hub.cancel_pairing_offer(&offer);
            }
            let intent = Intent {
                id: uuid::Uuid::new_v4().to_string(),
                owner: owner.into(),
                kind: kind.into(),
                expires: Instant::now() + REVIEW_WINDOW,
                offer: None,
            };
            let receipt = intent.receipt();
            *slot = Some(intent);
            drop(slot);
            self.wake_pairing_intent();
            return Ok(json!({"pairingRequest":receipt}));
        }

        if let Some(expected) = payload.get("pairingId") {
            let intent = slot
                .as_mut()
                .filter(|intent| {
                    expected.as_str() == Some(intent.id.as_str())
                        && intent.expires > Instant::now()
                        && intent.offer.is_none()
                })
                .ok_or(
                    "This companion pairing request changed or expired. Request pairing again.",
                )?;
            let (mut state, offer, ttl) = self.present_pairing(services, &intent.kind, false)?;
            intent.offer = Some(offer);
            intent.expires = Instant::now() + ttl;
            state["pairingRequest"] = intent.receipt();
            drop(slot);
            self.wake_pairing_intent();
            return Ok(state);
        }

        let kind = payload["kind"].as_str().unwrap_or("desktop");
        check_listener(services, kind)?;
        if let Some(offer) = slot.take().and_then(|intent| intent.offer) {
            services.hub.cancel_pairing_offer(&offer);
        }
        let result = self
            .present_pairing(services, kind, true)
            .map(|(state, _, _)| state);
        drop(slot);
        self.wake_pairing_intent();
        result
    }

    pub(super) fn pairing_cancel(
        &self,
        services: &Services,
        owner: &str,
        payload: &Value,
        external: bool,
    ) -> Result<Value, String> {
        let mut slot = self
            .pairing_intent
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if external || payload.get("pairingId").is_some() {
            let intent = slot
                .as_ref()
                .filter(|intent| {
                    payload["pairingId"].as_str() == Some(intent.id.as_str())
                        && (!external || intent.owner == owner)
                })
                .ok_or("The companion pairing request is unavailable or has changed.")?;
            let result = json!({"pairingRequest":{"id":intent.id,"kind":intent.kind,"state":"cancelled","ttlMs":0}});
            if let Some(offer) = slot.take().and_then(|intent| intent.offer) {
                services.hub.cancel_pairing_offer(&offer);
            }
            drop(slot);
            self.wake_pairing_intent();
            return Ok(result);
        }
        slot.take();
        services
            .hub
            .command(&json!({"command":"companion_pair_cancel"}))?;
        drop(slot);
        self.wake_pairing_intent();
        self.status(services)
    }

    pub(crate) fn retire_pairing_intent(&self, owner: Option<&str>) {
        let mut slot = self
            .pairing_intent
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if !slot
            .as_ref()
            .is_some_and(|intent| owner.is_none_or(|owner| intent.owner == owner))
        {
            return;
        }
        if let (Some(offer), Some(Ok(services))) = (
            slot.take().and_then(|intent| intent.offer),
            self.services.get(),
        ) {
            services.hub.cancel_pairing_offer(&offer);
        }
        drop(slot);
        self.wake_pairing_intent();
    }

    fn present_pairing(
        &self,
        services: &Services,
        kind: &str,
        auto_approve: bool,
    ) -> Result<(Value, String, Duration), String> {
        let browser = check_listener(services, kind)?;
        let offer = services.hub.command(
            &json!({"command":"companion_pair_offer","kind":kind,"autoApprove":auto_approve}),
        )?;
        let offer_id = offer["offerId"]
            .as_str()
            .ok_or("Missing companion offer identity.")?
            .to_owned();
        let result = (|| {
            let secret = offer["secret"].as_str().ok_or("Missing pairing secret.")?;
            let ttl = offer["ttlMs"]
                .as_u64()
                .ok_or("Missing pairing offer duration.")?;
            let pairing = if let Some(browser) = browser {
                json!({"browserUrl":format!("{browser}#pair={secret}"),"ttlMs":ttl,"qrMatrix":[],"manualPayload":""})
            } else {
                let expires = offer["expiresAtMs"]
                    .as_u64()
                    .ok_or("Missing pairing offer expiry.")?;
                let payload = services.server.pairing_payload(secret, expires)?;
                let code = services
                    .hub
                    .command(&json!({"command":"companion_pair_code","payload":payload}))?;
                let manual = serde_json::to_string(&payload).map_err(|error| error.to_string())?;
                let matrix = osg_companion_service::qrcode_matrix(&manual)?
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .map(|dark| if dark { '1' } else { '0' })
                            .collect::<String>()
                    })
                    .collect::<Vec<_>>();
                json!({"manualPayload":manual,"qrMatrix":matrix,"ttlMs":ttl,"code":code["code"]})
            };
            let mut state = self.status(services)?;
            state["pairing"] = pairing;
            Ok((state, Duration::from_millis(ttl)))
        })();
        match result {
            Ok((state, ttl)) => Ok((state, offer_id, ttl)),
            Err(error) => {
                services.hub.cancel_pairing_offer(&offer_id);
                Err(error)
            }
        }
    }
}

fn check_listener(services: &Services, kind: &str) -> Result<Option<String>, String> {
    if kind == "browser" {
        services.server.browser_url().map(Some)
    } else {
        services.server.pairing_payload("", 0).map(|_| None)
    }
}
