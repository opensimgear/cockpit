//! Prepare a port against the current inventory, then validate actual delivery
//! separately. A preparation alone cannot authorize an invocation.
use super::{
    capability_revision, Access, EvidenceKind, PortPreparation, PortValue, PreparationPin,
    Registry, ResolvedRoute, ResourceToken, ResourceType, ValidatedInvocation,
};
use std::collections::BTreeSet;

impl Registry {
    pub fn token(&self, id: &str, port_id: &str, access: Access) -> Result<ResourceToken, String> {
        let entry = self.entry(id)?;
        let resolved = self.choose(entry, port_id, access)?;
        let live = entry
            .live
            .get(&(resolved.scope.clone(), resolved.key.clone()))
            .unwrap();
        Ok(ResourceToken {
            inventory_session: self.session.clone(),
            resource_id: entry.saved.id.clone(),
            generation: entry.generation.to_string(),
            capability_revision: capability_revision(entry)?,
            route_id: resolved.route.id.clone(),
            provider_session: live.provider_session.clone(),
            provider_generation: resolved.route.provider_generation.clone(),
            port_id: port_id.to_owned(),
            contract_hash: resolved.port.contract_hash()?,
            access,
        })
    }
    /// Current identity/catalogue admission only. Game provider setup and native
    /// process authority must still be checked by its acquisition adapter.
    pub fn prepare_port(
        &self,
        id: &str,
        port_id: &str,
        expected_contract_hash: &str,
        access: Access,
    ) -> Result<PortPreparation, String> {
        self.prepare_port_selection(id, port_id, expected_contract_hash, access, None)
    }
    /// Native game acquisition always pins catalogue metadata, never a live
    /// outgoing profile's reader. The metadata scope cannot be a delivery scope.
    pub fn prepare_game_metadata_port(
        &self,
        id: &str,
        port_id: &str,
        expected_contract_hash: &str,
        access: Access,
        game_id: &str,
    ) -> Result<PortPreparation, String> {
        let entry = self.entry(id)?;
        if entry.saved.resource_type != ResourceType::GameIntegration {
            return Err("Only game resources have game metadata acquisition scopes.".into());
        }
        let scopes = entry
            .saved
            .sightings
            .iter()
            .flat_map(|sighting| &sighting.evidence)
            .filter(|e| e.kind == EvidenceKind::GameScope)
            .filter(|e| {
                e.value == game_id
                    || game_id == "dcs"
                        && e.value.strip_prefix("dcs:").is_some_and(|module| {
                            !module.is_empty()
                                && module.trim() == module
                                && module.len() <= 63
                                && module
                                    .bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b"_- ".contains(&b))
                        })
            })
            .map(|e| format!("game:{}", e.value))
            .collect::<BTreeSet<_>>();
        if scopes.len() != 1 {
            return Err("The game resource has no single matching native catalogue scope.".into());
        }
        self.prepare_port_selection(
            id,
            port_id,
            expected_contract_hash,
            access,
            scopes.into_iter().next(),
        )
    }
    fn prepare_port_selection(
        &self,
        id: &str,
        port_id: &str,
        expected_contract_hash: &str,
        access: Access,
        selection_scope: Option<String>,
    ) -> Result<PortPreparation, String> {
        let entry = self.entry(id)?;
        let resolved =
            self.choose_mode_scope(entry, port_id, access, true, selection_scope.as_deref())?;
        let hash = resolved.port.contract_hash()?;
        if hash != expected_contract_hash {
            return Err("Resource contract changed before preparation; reconcile its exact local port expectation.".into());
        }
        let live = entry
            .live
            .get(&(resolved.scope.clone(), resolved.key.clone()))
            .unwrap();
        Ok(PortPreparation {
            pin: PreparationPin {
                inventory_session: self.session.clone(),
                resource_id: entry.saved.id.clone(),
                generation: entry.generation.to_string(),
                capability_revision: capability_revision(entry)?,
                provider_session: live.provider_session.clone(),
                scope: resolved.scope.clone(),
                key: resolved.key.clone(),
                route: resolved.route.clone(),
                port_id: port_id.into(),
                contract_hash: hash,
                access,
                selection_catalogue_revision: selection_scope
                    .as_ref()
                    .and(live.catalogue_revision.clone()),
                selection_scope,
                companion: None,
            },
            resolved,
        })
    }
    pub fn validate_preparation(
        &self,
        preparation: &PortPreparation,
    ) -> Result<ResolvedRoute, String> {
        if let Some(companion) = &preparation.pin.companion {
            let current = self.prepare_companion_port(
                &preparation.pin.resource_id,
                &companion.instance_id,
                &companion.publication_hash,
                &companion.capability_fingerprint,
                preparation.resolved.port.clone(),
                preparation.pin.access,
            )?;
            if current.pin != preparation.pin {
                return Err("The paired companion route changed after preparation.".into());
            }
            return Ok(current.resolved);
        }
        let mut current = self.prepare_port_selection(
            &preparation.pin.resource_id,
            &preparation.pin.port_id,
            &preparation.pin.contract_hash,
            preparation.pin.access,
            preparation.pin.selection_scope.clone(),
        )?;
        if preparation.pin.selection_scope.is_some() {
            // A separate outgoing/incoming delivery sighting may change the
            // aggregate entry generation. Metadata admission pins only its own
            // provider session, exact route and complete catalogue revision.
            current.pin.generation = preparation.pin.generation.clone();
            current.pin.capability_revision = preparation.pin.capability_revision.clone();
        }
        if current.pin != preparation.pin {
            return Err(
                "Resource identity, route, catalogue or generation changed after preparation."
                    .into(),
            );
        }
        Ok(current.resolved)
    }
    pub fn validate_token(
        &self,
        token: &ResourceToken,
        port_id: &str,
        access: Access,
    ) -> Result<ResolvedRoute, String> {
        if token.inventory_session != self.session
            || token.port_id != port_id
            || token.access != access
        {
            return Err("Stale inventory session or resource operation token.".into());
        }
        let current = self.token(&token.resource_id, port_id, access)?;
        if &current != token {
            return Err(
                "Resource route, capabilities or generation changed; capture a fresh token.".into(),
            );
        }
        self.choose(self.entry(&token.resource_id)?, port_id, access)
    }
    pub fn validate_invocation(
        &self,
        token: &ResourceToken,
        port_id: &str,
        arguments: &[PortValue],
    ) -> Result<ValidatedInvocation, String> {
        let resolved = self.validate_token(token, port_id, Access::Invoke)?;
        resolved.port.validate_arguments(arguments)?;
        Ok(ValidatedInvocation {
            token: token.clone(),
            resolved,
            arguments: arguments.to_vec(),
        })
    }
}
