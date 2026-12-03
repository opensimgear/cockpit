use super::*;

fn companion_port(access: Access) -> (Registry, ResourceToken, PortPreparation, Route) {
    let mut registry = Registry::new();
    let port = PortDescriptor {
        id: "control".into(),
        name: "Control".into(),
        direction: if access == Access::Read {
            osg_profiles::Direction::Output
        } else {
            osg_profiles::Direction::Input
        },
        contract: PortContract::State {
            schema: ScalarSchema::Boolean {},
            freshness_ms: 1000,
            fallback: Some(PortValue::Boolean(false)),
        },
    };
    let route = Route {
        id: "companion:panel".into(),
        transport: Transport::Network,
        provider_generation: "wss-connection-1".into(),
        attributes: BTreeMap::new(),
        baseline_ready: true,
        writable: true,
        priority: 1,
    };
    registry
        .reconcile(ProviderBatch {
            scope: "companions".into(),
            session: "provider-1".into(),
            revision: 1,
            complete: true,
            observations: vec![Observation {
                key: "panel".into(),
                name: "Panel".into(),
                resource_type: ResourceType::Companion,
                evidence: vec![IdentityEvidence {
                    kind: EvidenceKind::CompanionInstance,
                    value: "panel".into(),
                }],
                attributes: BTreeMap::new(),
                diagnostics: vec![],
                route: Some(route.clone()),
                ports: Some(PortUpdate::complete(vec![port.clone()]).unwrap()),
            }],
        })
        .unwrap();
    let id = registry.list(0, 1).unwrap().resources[0].id.clone();
    let token = registry.token(&id, &port.id, access).unwrap();
    let pin = registry
        .prepare_companion_port(
            &id,
            "panel",
            &format!("sha256:{}", "a".repeat(64)),
            &format!("sha256:{}", "b".repeat(64)),
            port,
            access,
        )
        .unwrap();
    (registry, token, pin, route)
}

#[test]
fn acquired_companion_accepts_prospective_read_and_write_routes_without_granting_delivery() {
    for access in [Access::Read, Access::Write] {
        let (registry, token, pin, route) = companion_port(access);
        assert!(!pin.resolved().route.baseline_ready);
        assert!(!pin.resolved().route.writable);
        let validated = std::cell::Cell::new(false);
        hardware_pin(
            Some(&token),
            Some(&route),
            Some(&pin),
            Some(&pin.resolved().route),
            |t| {
                validated.set(true);
                registry.validate_token(t, &t.port_id, t.access).map(|_| ())
            },
        )
        .unwrap();
        assert!(validated.get());
        assert!(!pin.resolved().route.baseline_ready);
        assert!(!pin.resolved().route.writable);
    }
}

#[test]
fn prospective_companion_still_rejects_replaced_routes_and_invalid_delivery() {
    let (registry, token, pin, route) = companion_port(Access::Read);
    for case in 0..6 {
        let mut changed = route.clone();
        match case {
            0 => changed.provider_generation = "wss-connection-2".into(),
            1 => changed.id = "companion:replacement".into(),
            2 => changed.transport = Transport::Usb,
            3 => {
                changed
                    .attributes
                    .insert("replacement".into(), "true".into());
            }
            4 => changed.baseline_ready = false,
            _ => changed.writable = false,
        }
        assert!(hardware_pin(
            Some(&token),
            Some(&changed),
            Some(&pin),
            Some(&pin.resolved().route),
            |_| Ok(())
        )
        .is_err());
    }
    let error = hardware_pin(
        Some(&token),
        Some(&route),
        Some(&pin),
        Some(&pin.resolved().route),
        |_| Err("revoked delivery".into()),
    )
    .unwrap_err();
    assert_eq!(error, "revoked delivery");
    let mut stale = token.clone();
    stale.generation = "replaced-resource".into();
    assert!(hardware_pin(
        Some(&stale),
        Some(&route),
        Some(&pin),
        Some(&pin.resolved().route),
        |_| Ok(())
    )
    .is_err());
    assert!(registry
        .validate_token(&token, &token.port_id, token.access)
        .is_ok());
}
