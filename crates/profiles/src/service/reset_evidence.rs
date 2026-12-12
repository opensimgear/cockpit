use super::*;
use sha2::{Digest, Sha256};

impl Service {
    /// Hash the exact persisted library, including local bindings and virtual
    /// slot pins. Never substitute a fallback library after a storage error.
    pub fn reset_evidence(&self) -> Result<Value, String> {
        if self.read_only {
            return Err("Profile storage is read-only; exact persisted reset evidence is unavailable.".into());
        }
        let native = self.library.encode()?;
        let persisted = match &self.store {
            Some(store) => store.reset_evidence()?,
            None => native.clone(),
        };
        let saved: Library = serde_json::from_slice(&persisted)
            .map_err(|_| "Exact persisted profile reset evidence is unavailable.")?;
        if saved.encode()? != native {
            return Err("The persisted profile library changed; reload before resetting.".into());
        }
        let mut digest = Sha256::new();
        digest.update(b"profile-library-reset\0readOnly=false\0");
        digest.update(&persisted);
        let profiles: Vec<Value> = self.library.profiles.iter()
            .map(|profile| json!({"id":profile.id,"name":profile.name,"revision":profile.revision}))
            .collect();
        Ok(json!({"expectedLibraryHash":format!("sha256:{:x}",digest.finalize()),
            "readOnly":false,"profileCount":profiles.len(),"profiles":profiles,
            "localAssignmentCount":self.library.local_assignments.values().map(Vec::len).sum::<usize>(),
            "virtualSlotPinCount":self.library.local_virtual_slots.values().map(|pins|pins.len()).sum::<usize>()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evidence_is_passive_and_changes_for_saved_data_but_not_selection() {
        let mut service = Service::new(None);
        let original = service.reset_evidence().unwrap();
        let document = service.request(&json!({"command":"profile_create","name":"Review me"})).unwrap()["document"].clone();
        let changed = service.reset_evidence().unwrap();
        assert_ne!(original["expectedLibraryHash"],changed["expectedLibraryHash"]);
        assert_eq!(changed["profileCount"],2);
        service.request(&json!({"command":"profile_select","id":document["id"],"selectionSource":"manual"})).unwrap();
        assert_eq!(changed,service.reset_evidence().unwrap());
    }

    #[test]
    fn stale_reset_review_cannot_authorize_overwriting_a_newer_library() {
        let directory = crate::test_directory();
        let root = directory.path().join("profiles");
        let mut writer = Service::new(Some(root.clone()));
        let mut reviewer = Service::new(Some(root.clone()));
        let before = reviewer.reset_evidence().unwrap();

        writer.request(&json!({"command":"profile_create","name":"Keep this"})).unwrap();
        let committed = writer.reset_evidence().unwrap();
        assert_ne!(before["expectedLibraryHash"], committed["expectedLibraryHash"]);
        assert!(reviewer.reset_evidence().unwrap_err().contains("changed"));

        // A passive review must not refresh the stale writer's compare-and-swap revision.
        assert!(reviewer.request(&json!({"command":"profile_create","name":"Stale"})).is_err());
        drop((writer, reviewer));
        let reopened = Service::new(Some(root));
        assert_eq!(reopened.reset_evidence().unwrap(), committed);
        assert!(reopened.saved_documents().iter().any(|profile| profile.name == "Keep this"));
    }

    #[test]
    fn corrupt_storage_never_hashes_the_default_fallback() {
        let root = crate::test_directory();
        crate::fixture_record(&root.path().join("library.json"),"profiles","library",b"invalid library");
        let service = Service::new(Some(root.path().into()));
        assert!(service.reset_evidence().is_err());
    }
}
