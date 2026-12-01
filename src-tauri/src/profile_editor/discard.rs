use super::*;

impl EditorBridge {
    pub(crate) fn discard_preview<G>(
        &self,
        owner: &str,
        session: &str,
        revision: u64,
        authorize: impl FnOnce() -> Result<G, String>,
    ) -> Result<Option<&'static str>, String> {
        let session = canonical_id(&json!({"sessionId":session}), "sessionId")?;
        self.discard_preview_with(owner, session, revision, authorize, |editor| {
            self.sample(Some(editor), false)
        })
    }

    fn discard_preview_with<G>(
        &self,
        owner: &str,
        session: Uuid,
        revision: u64,
        authorize: impl FnOnce() -> Result<G, String>,
        sample: impl FnOnce(Uuid) -> Result<(u64, Snapshot), String>,
    ) -> Result<Option<&'static str>, String> {
        let editor =
            Lease::owned(&mut self.lock().lease, owner, session, Instant::now())?.editor_id;
        let (page, snapshot) = sample(editor)?;
        let _authorized = authorize()?;
        let mut state = self.lock();
        if state.stopped
            || state.page != page
            || state.mutation.is_some()
            || state.opening.is_some()
        {
            return Err("The Profiles editor changed or is handling another edit.".into());
        }
        let lease = Lease::owned(&mut state.lease, owner, session, Instant::now())?;
        if lease.editor_id != editor
            || snapshot.editor_id != editor
            || snapshot.editor_revision != revision
        {
            return Err(
                "The mounted Profiles editor revision changed. Read the draft again.".into(),
            );
        }
        if snapshot.busy {
            return Err("The Profiles editor is busy. Inspect it again before discarding.".into());
        }
        Ok(snapshot.dirty.then_some("Profiles draft"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_editor_discard_preview_pins_the_visible_owned_idle_revision() {
        let bridge = EditorBridge::default();
        let editor = Uuid::new_v4();
        let session = Lease::attach(
            &mut bridge.lock().lease,
            "owner",
            editor,
            None,
            Instant::now(),
        )
        .unwrap();
        let sample = |dirty, busy| {
            move |observed| {
                assert_eq!(observed, editor);
                Ok((
                    0,
                    Snapshot {
                        editor_id: editor,
                        editor_revision: 3,
                        profile_id: Uuid::new_v4(),
                        base_revision: Some(1),
                        dirty,
                        busy,
                        read_only: false,
                        conflict: false,
                        can_undo: false,
                        can_redo: false,
                        draft: None,
                    },
                ))
            }
        };
        let preview = |revision, dirty, busy| {
            bridge.discard_preview_with("owner", session, revision, || Ok(()), sample(dirty, busy))
        };
        assert_eq!(preview(3, false, false).unwrap(), None);
        assert_eq!(preview(3, true, false).unwrap(), Some("Profiles draft"));
        assert!(preview(2, true, false).is_err());
        assert!(preview(3, true, true).is_err());
        assert_eq!(
            bridge
                .discard_preview("owner", &session.to_string(), 3, || Ok(()))
                .unwrap_err(),
            "The local Profiles window is unavailable."
        );
        assert!(bridge
            .discard_preview("owner", "invalid-session", 3, || Ok(()))
            .is_err());
        assert!(bridge
            .discard_preview_with(
                "foreign",
                session,
                3,
                || Ok(()),
                |_| { panic!("a foreign caller cannot sample the draft") }
            )
            .is_err());
        assert!(bridge
            .discard_preview_with(
                "owner",
                session,
                3,
                || Err::<(), _>("revoked".into()),
                sample(true, false)
            )
            .is_err());
        let changed_page = bridge.discard_preview_with(
            "owner",
            session,
            3,
            || Ok(()),
            |editor| {
                let observed = sample(true, false)(editor);
                bridge.page_started("main");
                observed
            },
        );
        assert!(changed_page.unwrap_err().contains("editor changed"));
        assert!(preview(3, true, false).is_err());
    }
}
