use super::*;

#[path = "profile_session_companion_compensation_tests.rs"]
mod compensation_tests;
#[path = "profile_session_companion_process_tests.rs"]
mod process_tests;
use serde_json::Value;
use osg_companion_service::{NullSourceSink, Publication, PublicationUpload};
use osg_mapping::signal::ScalarSchema;
use osg_profiles::compiler_models::{BackendCapabilities, CapturedResource};
use osg_profiles::resources::{Availability, Connection, ResourceSummary, ResourceType, Route};

#[path = "profile_session_companion_live_tests.rs"]
mod live;
#[path = "profile_session/companion_offline_tests.rs"]
mod offline;

#[test]
fn companion_progress_uses_the_reported_phase_and_byte_counts() {
    let (step, message) = panel_operation_status(&json!({"phase":"downloading","completedBytes":2048,"totalBytes":8193}));
    assert_eq!(step, "companion-downloading-assets");
    assert_eq!(message, "Companion downloading assets · 2 / 9 KiB");
    assert_eq!(panel_operation_status(&json!({"phase":"rendering"})),
        ("companion-rendering", "Companion rendering panel".into()));
    assert_eq!(panel_operation_status(&json!({"phase":"awaiting-neutral"})),
        ("companion-awaiting-neutral", "Waiting for companion touch controls to be released".into()));
    assert_eq!(panel_operation_status(&json!({"phase":"ready"})).0, "companion-baseline");
}

fn snapshot() -> CompileSnapshot {
    CompileSnapshot {
        inventory_session: "native".into(),
        inventory_revision: "1".into(),
        assignments: vec![],
        resources: vec![],
        game_context: None,
        backend: BackendCapabilities::default(),
        inventory_diagnostics: vec![],
        read_only: false,
    }
}
fn fixture() -> (Hub, Publication) {
    let (hub, publication, _) = fixture_with_sink(Arc::new(NullSourceSink));
    (hub, publication)
}
fn paired_with_sink(
    sink: Arc<dyn osg_companion_service::SourceSink>,
) -> (Hub, String) {
    pair_hub(Hub::new("profile-session-companion".into(), sink))
}

fn pair_hub(hub: Hub) -> (Hub, String) {
    let offer = hub
        .command(&json!({"command":"companion_pair_offer"}))
        .unwrap();
    let pairing = hub.handle_wire(
        json!({"type":"pair","secret":offer["secret"],"companionId":"screen","name":"Screen"}),
        "peer",
        hub.now_ms(),
    );
    hub.command(&json!({"command":"companion_approve","requestId":pairing["requestId"],"companionId":"screen"})).unwrap();
    let secret = hub.handle_wire(
        json!({"type":"pair-status","requestId":pairing["requestId"],"secret":offer["secret"]}),
        "peer",
        hub.now_ms(),
    )["token"]
        .as_str()
        .unwrap()
        .to_owned();
    (hub, secret)
}

fn fixture_with_sink(
    sink: Arc<dyn osg_companion_service::SourceSink>,
) -> (Hub, Publication, String) {
    let (hub, secret) = paired_with_sink(sink);
    let upload: PublicationUpload = serde_json::from_str(include_str!(
        "../../crates/companion-service/tests/fixtures/c1-flight-publication.json"
    ))
    .unwrap();
    let publication = Publication::validate_legacy_test_fixture(upload.clone()).unwrap();
    let mut command = serde_json::to_value(upload).unwrap();
    command["command"] = json!("companion_publish");
    crate::retain_companion_test_fixture(&hub,&command).unwrap();
    hub.command(&json!({"command":"companion_assign","instanceId":"instance","companionId":"screen","publicationHash":publication.publication_hash})).unwrap();
    (hub, publication, secret)
}
fn sources(hub: &Hub, publication: &Publication) -> CompanionSources {
    let mut plan = osg_profiles::compiler::compile(&osg_profiles::default_document(), &snapshot())
        .plan
        .unwrap();
    plan.companion_assignments
        .push(osg_profiles::CompanionAssignment {
            panel_id: None,
            resource_id: "panel".into(),
            publication_hash: publication.publication_hash.clone(),
        });
    CompanionSources::prepare(
        &plan,
        vec![PreparedCompanion {
            resource_id: "panel".into(),
            proof: hub
                .prepare_profile_assignment("instance", &publication.publication_hash)
                .unwrap(),
        }],
    )
    .unwrap()
}
fn empty_sources() -> CompanionSources {
    CompanionSources::prepare(
        &osg_profiles::compiler::compile(&osg_profiles::default_document(), &snapshot())
            .plan
            .unwrap(),
        vec![],
    )
    .unwrap()
}

#[test]
fn takeover_inherits_original_assignment_and_default_journals_omitted_instance_release() {
    let (hub, publication) = fixture();
    let first = capture(&hub, &sources(&hub, &publication), &[]).unwrap();
    let old = receipts(&first).unwrap();
    hub.acquire_profile_assignment(&old[0].1).unwrap();
    let second = capture(&hub, &sources(&hub, &publication), &first).unwrap();
    let incoming = receipts(&second).unwrap();
    assert_ne!(
        old[0].1.owner(),
        incoming[0].1.owner(),
        "Coordinator session reuse cannot reuse assignment authority"
    );
    hub.acquire_profile_assignment(&incoming[0].1).unwrap();
    assert_eq!(
        hub.restore_profile_assignment(&old[0].1).unwrap(),
        osg_companion_service::profile::AssignmentRestore::OwnershipLost
    );
    let default = capture(&hub, &empty_sources(), &second).unwrap();
    assert_eq!(default.len(), 1);
    assert_eq!(default[0].kind, RELEASE);
    let release = receipts(&default).unwrap();
    restore(&hub, &release, true).unwrap();
    assert_eq!(
        hub.restore_profile_assignment(&incoming[0].1).unwrap(),
        osg_companion_service::profile::AssignmentRestore::AlreadyBaseline
    );
    // Repeated Default and Stop do not acquire or rearm a profile panel.
    assert!(capture(&hub, &empty_sources(), &default)
        .unwrap()
        .is_empty());
    restore(&hub, &release, false).unwrap();
    assert!(hub
        .validate_profile_assignment_owner(&incoming[0].1)
        .is_err());
}

#[test]
fn recovery_preserves_explicit_operator_assignment_and_rejects_malformed_journal_before_effects() {
    let (hub, publication) = fixture();
    let journal = capture(&hub, &sources(&hub, &publication), &[]).unwrap();
    let owned = receipts(&journal).unwrap();
    hub.acquire_profile_assignment(&owned[0].1).unwrap();
    let mut malformed = journal.clone();
    malformed[0].resource_id = "another-instance".into();
    assert!(receipts(&malformed).is_err());
    hub.validate_profile_assignment_owner(&owned[0].1).unwrap();
    let mut duplicate = journal.clone();
    let mut release = journal[0].clone();
    release.kind = RELEASE.into();
    duplicate.push(release);
    assert!(receipts(&duplicate).is_err());
    // An explicit operator takeover clears the stamp even if publication is the same.
    hub.command(&json!({"command":"companion_assign","instanceId":"instance","companionId":"screen","publicationHash":publication.publication_hash})).unwrap();
    let before = hub.assignment_snapshot(&["instance".into()]).unwrap();
    restore(&hub, &owned, false).unwrap();
    assert_eq!(
        hub.assignment_snapshot(&["instance".into()]).unwrap(),
        before
    );
    assert!(capture(&hub, &empty_sources(), &journal)
        .unwrap()
        .is_empty());
}

#[test]
fn prospective_catalogue_uses_retained_desired_publication_without_mutating_observed_metadata() {
    let (hub, publication) = fixture();
    let mut upload: PublicationUpload = serde_json::from_str(include_str!(
        "../../crates/companion-service/tests/fixtures/c1-flight-publication.json"
    ))
    .unwrap();
    upload.canonical_document = upload
        .canonical_document
        .replace("Flight instruments", "Changed instrument panel");
    use sha2::{Digest, Sha256};
    upload.publication_hash = format!(
        "sha256:{:x}",
        Sha256::digest(upload.canonical_document.as_bytes())
    );
    upload.capability_fingerprint = None;
    let desired = Publication::validate_legacy_test_fixture(upload.clone()).unwrap();
    let mut command = serde_json::to_value(upload).unwrap();
    command["command"] = json!("companion_publish");
    crate::retain_companion_test_fixture(&hub,&command).unwrap();
    assert_ne!(desired.publication_hash, publication.publication_hash);
    let mut candidate = Candidate { virtual_slots: Default::default(), launch_preparation: false,
        document: osg_profiles::default_document(),
        assignments: vec![],
        read_only: false,
        game_id: None,
        admission_epoch: Some(1),
        stage: None,
    };
    candidate
        .document
        .companion_assignments
        .push(osg_profiles::CompanionAssignment {
            panel_id: None,
            resource_id: "panel".into(),
            publication_hash: desired.publication_hash.clone(),
        });
    let mut captured = snapshot();
    captured
        .assignments
        .push(osg_profiles::store::LocalAssignment {
            resource_id: "panel".into(),
            source_id: "inventory".into(),
            ports: vec![],
        });
    captured.resources.push(CapturedResource {
        summary: ResourceSummary {
            id: "inventory".into(),
            name: "Screen".into(),
            resource_type: ResourceType::Companion,
            availability: Availability::Online,
            generation: "1".into(),
            capability_revision: "current".into(),
            port_count: 0,
            cached_port_count: 0,
            connections: vec![Connection {
                scope: "companions".into(),
                key: "instance".into(),
                route: Route {
                    id: "companion:instance".into(),
                    transport: Transport::Network,
                    provider_generation: "1".into(),
                    attributes: BTreeMap::new(),
                    baseline_ready: false,
                    writable: false,
                    priority: 1,
                },
            }],
            attributes: BTreeMap::from([(
                "publicationHash".into(),
                publication.publication_hash.clone(),
            )]),
            diagnostics: vec![],
        },
        ports: vec![],
        tokens: vec![],
        provider_setup_revision: None,
        game_id: None,
    });
    let before = hub.assignment_snapshot(&["instance".into()]).unwrap();
    let (catalogues, bindings) = prepare_catalogues(&hub, &captured, &candidate).unwrap();
    assert_eq!(catalogues[0].publication_hash, desired.publication_hash);
    assert!(
        catalogues[0].ports.is_empty(),
        "Unused advertised ports do not consume the capture budget"
    );
    assert_eq!(bindings.len(), 1);
    assert_eq!(
        captured.resources[0].summary.attributes["publicationHash"],
        publication.publication_hash
    );
    assert!(!admitted(&captured, &catalogues[0]));
    assert_eq!(
        hub.assignment_snapshot(&["instance".into()]).unwrap(),
        before
    );
    candidate.document.companion_assignments[0].panel_id=Some("different-panel".into());
    let error=prepare_catalogues(&hub,&captured,&candidate).err().unwrap();
    assert!(error.contains("panel identity does not match"),"{error}");
    assert_eq!(hub.assignment_snapshot(&["instance".into()]).unwrap(),before,"Mismatched stable identity is rejected during read-only preparation");
    candidate.document.companion_assignments[0].panel_id=Some(desired.ui_id.clone());
    assert!(prepare_catalogues(&hub,&captured,&candidate).is_ok());
    captured.resources[0].summary.connections.clear();
    assert!(prepare_catalogues(&hub, &captured, &candidate).is_err());
    captured.resources[0].summary.availability = Availability::Offline;
    let (catalogues, bindings) = prepare_catalogues(&hub, &captured, &candidate).unwrap();
    assert!(catalogues.is_empty() && bindings.is_empty(), "An absent screen must not load a panel or create an assignment owner");
    assert_eq!(hub.assignment_snapshot(&["instance".into()]).unwrap(), before);
    candidate.document.companion_assignments[0].publication_hash =
        format!("sha256:{}", "f".repeat(64));
    assert!(prepare_catalogues(&hub, &captured, &candidate).is_err());
}

type InventoryBoundary = Arc<std::sync::Mutex<Option<(u64, Box<dyn FnOnce() + Send>)>>>;

#[test]
fn unassigned_paired_component_prepares_and_journals_its_first_panel_without_a_current_publication() {
    let(hub,panel)=fixture();
    hub.command(&json!({"command":"companion_unassign","instanceId":"instance"})).unwrap();
    let instance=osg_companion_service::profile::profile_instance_id("screen");
    let mut candidate=Candidate { virtual_slots: Default::default(),launch_preparation:false,document:osg_profiles::default_document(),assignments:vec![],read_only:false,game_id:None,admission_epoch:Some(1),stage:None};
    candidate.document.companion_assignments.push(osg_profiles::CompanionAssignment{panel_id:None,resource_id:"screen".into(),publication_hash:panel.publication_hash.clone()});
    let mut captured=snapshot();
    captured.assignments.push(osg_profiles::store::LocalAssignment{resource_id:"screen".into(),source_id:"paired-inventory".into(),ports:vec![]});
    captured.resources.push(CapturedResource{summary:ResourceSummary{
        id:"paired-inventory".into(),name:"Screen".into(),resource_type:ResourceType::Companion,availability:Availability::Online,
        generation:"1".into(),capability_revision:"metadata-only".into(),port_count:0,cached_port_count:0,
        connections:vec![Connection{scope:"paired-companions".into(),key:"paired:screen".into(),route:Route{
            id:format!("companion:{instance}"),transport:Transport::Integration,provider_generation:"metadata".into(),
            attributes:BTreeMap::from([("preparationOnly".into(),"paired-companion".into())]),baseline_ready:false,writable:false,priority:0}}],
        attributes:BTreeMap::from([("componentKind".into(),"paired-companion".into()),("companionId".into(),"screen".into())]),diagnostics:vec![]},
        ports:vec![],tokens:vec![],provider_setup_revision:None,game_id:None});
    let(catalogues,bindings)=prepare_catalogues(&hub,&captured,&candidate).unwrap();
    assert_eq!(catalogues[0].instance_id,instance);assert_eq!(bindings[0].proof.companion_id(),"screen");
    assert!(hub.resource_instance_ids().is_empty());
    let mut plan=osg_profiles::compiler::compile(&osg_profiles::default_document(),&snapshot()).plan.unwrap();
    plan.companion_assignments=candidate.document.companion_assignments;
    let sources=CompanionSources::prepare(&plan,bindings).unwrap();
    let journal=capture(&hub,&sources,&[]).unwrap();let receipt=receipts(&journal).unwrap().remove(0).1;
    hub.acquire_profile_assignment(&receipt).unwrap();assert!(hub.resource_instance_ids().contains(&instance));
    hub.restore_profile_assignment(&receipt).unwrap();assert!(hub.resource_instance_ids().is_empty());
    captured.resources[0].summary.attributes.insert("companionId".into(),"another-installation".into());
    let candidate=Candidate { virtual_slots: Default::default(),launch_preparation:false,document:{let mut document=osg_profiles::default_document();document.companion_assignments=plan.companion_assignments;document},assignments:vec![],read_only:false,game_id:None,admission_epoch:Some(1),stage:None};
    assert!(prepare_catalogues(&hub,&captured,&candidate).is_err());
}

pub(crate) struct NativeFixture {
    _directory: tempfile::TempDir,
    hub: Hub,
    original: Publication,
    desired: Publication,
    resources: Arc<crate::profile_resources::Runtime>,
    controllers: Arc<osg_controller_input::ControllerService>,
    games: Arc<crate::games::GamesRuntime>,
    companions: Arc<crate::companion_host::Runtime>,
    epoch: Arc<AtomicU64>,
    quit: Arc<std::sync::atomic::AtomicBool>,
    peer: Option<std::thread::JoinHandle<()>>,
    inventory: Option<std::thread::JoinHandle<()>>,
    reply: Arc<std::sync::Mutex<serde_json::Value>>,
    inventory_boundary: InventoryBoundary,
    baseline_delay_ms: Arc<AtomicU64>,
    baseline_waiting: Arc<std::sync::atomic::AtomicBool>,
    peer_session: Arc<std::sync::Mutex<Value>>,
    secret: String,
}
impl NativeFixture {
    pub(crate) fn new() -> Self {
        Self::with_inventory_interval(std::time::Duration::ZERO)
    }
    fn with_inventory_interval(inventory_interval: std::time::Duration) -> Self {
        Self::start(inventory_interval, None)
    }
    fn start(inventory_interval: std::time::Duration, persistent: Option<&std::path::Path>) -> Self {
        use osg_profiles::resources::{EvidenceKind, IdentityEvidence, Observation, ProviderBatch};
        use osg_profiles::resources_ports::PortUpdate;
        let directory = crate::test_directory();
        let controllers = Arc::new(osg_controller_input::ControllerService::new(None, false));
        let clock = controllers.clone();
        let provider = Arc::new(osg_mapping_host::companions::CompanionProvider::new(
            Arc::new(move || clock.stream_page("", 0).captured_us),
        ));
        let mut open = json!({"type":"open","instanceId":"instance"});
        let (hub, original, desired, secret) = if let Some(directory) = persistent {
            open["widgetCapabilities"] = process_tests::capabilities();
            process_tests::provision(directory, provider.clone())
        } else {
            let (hub, original, secret) = fixture_with_sink(provider.clone());
            let mut upload: PublicationUpload = serde_json::from_str(include_str!(
                "../../crates/companion-service/tests/fixtures/c1-flight-publication.json"
            ))
            .unwrap();
            upload.canonical_document = upload
                .canonical_document
                .replace("Flight instruments", "Applied profile panel");
            use sha2::{Digest, Sha256};
            upload.publication_hash = format!(
                "sha256:{:x}",
                Sha256::digest(upload.canonical_document.as_bytes())
            );
            upload.capability_fingerprint = None;
            let desired = Publication::validate_legacy_test_fixture(upload.clone()).unwrap();
            let mut command = serde_json::to_value(upload).unwrap();
            command["command"] = json!("companion_publish");
            crate::retain_companion_test_fixture(&hub,&command).unwrap();
            (hub, original, desired, secret)
        };
        let companions = Arc::new(crate::companion_host::Runtime::with_profile_metadata(
            hub.clone(),
            provider.clone(),
            directory.path().join("companions"),
        ));
        let observed = provider.clone();
        let metadata = companions.clone();
        let inventory_boundary: InventoryBoundary = Arc::default();
        let before_publish = inventory_boundary.clone();
        let collect: crate::profile_resources::Collect = Arc::new(move |revision| {
            let result = (|| {
                let observations = observed
                    .resource_inventory()
                    .into_iter()
                    .map(|source| {
                        let publication =
                            metadata.resource_publication(&source.definition.source_id)?;
                        let ports = crate::profile_resource_ports::companion(
                            &source.definition,
                            &publication.feedback,
                        )?;
                        let transport = metadata.resource_transport(&source.definition.source_id);
                        Ok(Observation {
                            key: source.definition.source_id.clone(),
                            name: source.definition.name.clone(),
                            resource_type: ResourceType::Companion,
                            evidence: vec![IdentityEvidence {
                                kind: EvidenceKind::CompanionInstance,
                                value: source.definition.source_id.clone(),
                            }],
                            attributes: BTreeMap::from([
                                ("publicationHash".into(), publication.publication_hash),
                                (
                                    "capabilityFingerprint".into(),
                                    publication.capability_fingerprint,
                                ),
                            ]),
                            diagnostics: vec![],
                            route: source
                                .online
                                .then_some(transport)
                                .flatten()
                                .map(|transport| Route {
                                    id: format!("companion:{}", source.definition.source_id),
                                    transport: match transport {
                                        osg_companion_service::SourceTransport::Network => {
                                            Transport::Network
                                        }
                                        osg_companion_service::SourceTransport::Usb => {
                                            Transport::Usb
                                        }
                                    },
                                    provider_generation: source.generation.to_string(),
                                    attributes: BTreeMap::new(),
                                    baseline_ready: source.baseline_ready,
                                    writable: source.baseline_ready,
                                    priority: 0,
                                }),
                            ports: Some(PortUpdate::complete(ports)?),
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                let callback = {
                    let mut boundary = before_publish.lock().unwrap();
                    let ready = boundary.as_ref().is_some_and(|(minimum, _)| {
                        observations.iter().any(|source| {
                            source.route.as_ref().is_some_and(|route| {
                                route.baseline_ready
                                    && route
                                        .provider_generation
                                        .parse::<u64>()
                                        .is_ok_and(|value| value >= *minimum)
                            })
                        })
                    });
                    ready.then(|| boundary.take().unwrap().1)
                };
                if let Some(callback) = callback {
                    callback();
                }
                Ok(ProviderBatch {
                    scope: "companions".into(),
                    session: "actual-companion-provider".into(),
                    revision,
                    complete: true,
                    observations,
                })
            })();
            vec![("companions".into(), result)]
        });
        let resources = Arc::new(crate::profile_resources::Runtime::new(None, collect, false));
        let peer_hub = hub.clone();
        let checkpoint = persistent.map(|path| (path.to_owned(), desired.publication_hash.clone()));
        let controls = original.controls.clone();
        let quit = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = quit.clone();
        let reply = Arc::new(std::sync::Mutex::new(json!({})));
        let captured_reply = reply.clone();
        let baseline_delay_ms = Arc::new(AtomicU64::new(0));
        let peer_delay = baseline_delay_ms.clone();
        let baseline_waiting = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let peer_waiting = baseline_waiting.clone();
        let peer_session = Arc::new(std::sync::Mutex::new(Value::Null));
        let session_capture = peer_session.clone();
        let retained_secret = secret.clone();
        let peer = std::thread::spawn(move || {
            let mut opened: Option<serde_json::Value> = None;
            let mut sequence = 0u64;
            while !stop.load(Ordering::Acquire) {
                if opened.is_none() {
                    peer_hub.handle_wire(
                        json!({"type":"auth","token":secret}),
                        "peer",
                        peer_hub.now_ms(),
                    );
                    let current = peer_hub.handle_wire(
                        open.clone(),
                        "peer",
                        peer_hub.now_ms(),
                    );
                    if current["ok"] == true {
                        *session_capture.lock().unwrap() = current.clone();
                        if let Some((path, hash)) = &checkpoint {
                            if current["publicationHash"] == *hash {
                                process_tests::before_baseline(path, &current);
                            }
                        }
                        let delay = peer_delay.swap(0, Ordering::AcqRel);
                        if delay > 0 {
                            // A genuine peer remains connected while loading its
                            // display, but cannot claim an input baseline yet.
                            peer_waiting.store(true, Ordering::Release);
                            let deadline = Instant::now() + std::time::Duration::from_millis(delay);
                            let mut heartbeat = 0u64;
                            while Instant::now() < deadline && !stop.load(Ordering::Acquire) {
                                heartbeat += 1;
                                let reply = peer_hub.handle_wire(json!({"version":1,"type":"heartbeat","clientId":current["clientId"],"sessionId":current["sessionId"],"generation":current["generation"],"publicationHash":current["publicationHash"],"sequence":heartbeat.to_string()}), "peer", peer_hub.now_ms());
                                if reply["ok"] != true { break; }
                                std::thread::sleep(std::time::Duration::from_millis(5));
                            }
                            sequence = heartbeat;
                            peer_waiting.store(false, Ordering::Release);
                        } else { sequence = 0; }
                        let baseline = json!({"version":1,"type":"baseline","clientId":current["clientId"],"sessionId":current["sessionId"],"generation":current["generation"],"publicationHash":current["publicationHash"],"sequence":"0",
                            "values":controls.iter().map(|c|(c.id.clone(),c.fallback())).collect::<BTreeMap<_,_>>()});
                        if peer_hub.handle_wire(baseline, "peer", peer_hub.now_ms())["ok"] == true {
                            opened = Some(current);
                        }
                    }
                } else if let Some(current) = &opened {
                    sequence += 1;
                    let heartbeat = json!({"version":1,"type":"heartbeat","clientId":current["clientId"],"sessionId":current["sessionId"],"generation":current["generation"],"publicationHash":current["publicationHash"],"sequence":sequence.to_string()});
                    let received = peer_hub.handle_wire(heartbeat, "peer", peer_hub.now_ms());
                    if received["ok"] != true {
                        opened = None;
                    } else if received["feedback"]["values"].as_array().is_some_and(|values| !values.is_empty()) {
                        // Feedback is a delta stream. Later empty acknowledgements
                        // must not erase evidence already consumed by this peer.
                        *captured_reply.lock().unwrap() = received;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        });
        // Production inventory collection is independent of wire processing
        // and the Host's bounded activation wait.
        let inventory_resources = resources.clone();
        let inventory_stop = quit.clone();
        let inventory = std::thread::Builder::new()
            .name("fixture-companion-inventory".into())
            .spawn(move || {
                let mut last_inventory: Option<Instant> = None;
                while !inventory_stop.load(Ordering::Acquire) {
                    if last_inventory.is_none_or(|last| last.elapsed() >= inventory_interval) {
                        inventory_resources.refresh_native().unwrap();
                        last_inventory = Some(Instant::now());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            })
            .unwrap();
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        while resources
            .request(&json!({"command":"profile_resources_list"}))
            .unwrap()["resources"]
            .as_array()
            .is_none_or(Vec::is_empty)
            || resources
                .request(&json!({"command":"profile_resources_list"}))
                .unwrap()["resources"][0]["connections"]
                .as_array()
                .is_none_or(Vec::is_empty)
        {
            assert!(
                Instant::now() < deadline,
                "Actual peer never established its initial native route"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let games = Arc::new(crate::games::GamesRuntime::test_runtime(
            Arc::new(|_| json!({"ok":false})),
            {
                let fixture_metadata_path = directory.path().join("games.json");
                crate::games::Paths {
                    installations: fixture_metadata_path.with_extension("installations-v1.json"),
                    provider_setup: fixture_metadata_path.with_extension("integration-setup.json"),
                    recovery: fixture_metadata_path.with_extension("recovery.json"),
                }
            },
            Arc::new(crate::game_discovery::NativePlatform),
        ));
        Self {
            _directory: directory,
            hub,
            original,
            desired,
            resources,
            controllers,
            games,
            companions,
            epoch: Arc::new(AtomicU64::new(1)),
            quit,
            peer: Some(peer),
            inventory: Some(inventory),
            reply,
            inventory_boundary,
            baseline_delay_ms,
            baseline_waiting,
            peer_session,
            secret: retained_secret,
        }
    }
    pub(crate) fn host(&self) -> NativeProfileHost {
        NativeProfileHost::new(
            self.resources.clone(),
            self.controllers.clone(),
            self.games.clone(),
            self.companions.clone(),
            Arc::new(crate::gateways::ProfilePanelIo::empty()),
            false,
            self.epoch.clone(),
        )
    }
    pub(crate) fn candidate(&self, default: bool) -> Candidate {
        let mut candidate = Candidate { virtual_slots: Default::default(), launch_preparation: false,
            document: osg_profiles::default_document(),
            assignments: vec![],
            read_only: false,
            game_id: None,
            admission_epoch: Some(1),
            stage: None,
        };
        if !default {
            candidate.document = osg_profiles::new_document("Assigned companion").unwrap();
            let native = osg_mapping_host::companions::native_definition(
                self.desired.definition("instance"),
            )
            .unwrap();
            let ports =
                crate::profile_resource_ports::companion(&native, &self.desired.feedback).unwrap();
            let input = ports
                .iter()
                .find(|p| {
                    p.direction == osg_profiles::Direction::Output
                        && matches!(
                            p.contract,
                            osg_profiles::PortContract::State {
                                schema: ScalarSchema::Boolean {},
                                ..
                            }
                        )
                })
                .unwrap();
            let output = ports
                .iter()
                .find(|p| {
                    p.direction == osg_profiles::Direction::Input
                        && matches!(
                            p.contract,
                            osg_profiles::PortContract::State {
                                schema: ScalarSchema::Boolean {},
                                ..
                            }
                        )
                })
                .unwrap();
            candidate.document.resources.push(osg_profiles::Resource {
                id: "panel".into(),
                name: "Assigned screen".into(),
                kind: osg_profiles::ResourceKind::Companion,
                required: true,
                ports: vec![
                    osg_profiles::Port {
                        id: "button".into(),
                        name: "Button".into(),
                        direction: input.direction,
                        contract: input.contract.clone(),
                    },
                    osg_profiles::Port {
                        id: "indicator".into(),
                        name: "Indicator".into(),
                        direction: output.direction,
                        contract: output.contract.clone(),
                    },
                ],
            });
            candidate.document.bindings.push(osg_profiles::Binding {
                id: "feedback".into(),
                from: osg_profiles::Endpoint {
                    node_id: "panel".into(),
                    port_id: "button".into(),
                },
                to: osg_profiles::Endpoint {
                    node_id: "panel".into(),
                    port_id: "indicator".into(),
                },
            });
            candidate
                .document
                .companion_assignments
                .push(osg_profiles::CompanionAssignment {
            panel_id: None,
                    resource_id: "panel".into(),
                    publication_hash: self.desired.publication_hash.clone(),
                });
            let id = self
                .resources
                .request(&json!({"command":"profile_resources_list"}))
                .unwrap()["resources"][0]["id"]
                .as_str()
                .unwrap()
                .to_owned();
            candidate
                .assignments
                .push(osg_profiles::store::LocalAssignment {
                    resource_id: "panel".into(),
                    source_id: id,
                    ports: vec![
                        osg_profiles::resources::PortExpectation {
                            profile_port_id: "button".into(),
                            observed_port_id: input.id.clone(),
                            expected_contract_hash: input.contract_hash().unwrap(),
                        },
                        osg_profiles::resources::PortExpectation {
                            profile_port_id: "indicator".into(),
                            observed_port_id: output.id.clone(),
                            expected_contract_hash: output.contract_hash().unwrap(),
                        },
                    ],
                });
        }
        candidate.stage = Some(
            NativeProfileHost::stage(
                &self.resources,
                &self.games,
                &self.companions,
                self.controllers.clone(),
                false,
                &candidate,
            )
            .unwrap(),
        );
        candidate
    }
    fn feedback_only_candidate(&self) -> Candidate {
        let mut candidate = self.candidate(false);
        candidate.document.resources[0]
            .ports
            .retain(|port| port.id == "indicator");
        candidate.assignments[0]
            .ports
            .retain(|port| port.profile_port_id == "indicator");
        let contract = candidate.document.resources[0].ports[0].contract.clone();
        candidate
            .document
            .processing_nodes
            .push(osg_profiles::ProcessingNode { draft: None,
                id: "constant".into(),
                name: "Feedback only".into(),
                operation: osg_profiles::Operation::Constant {
                    value: osg_profiles::PortValue::Boolean(true),
                },
                inputs: vec![],
                outputs: vec![osg_profiles::Port {
                    id: "value".into(),
                    name: "Value".into(),
                    direction: osg_profiles::Direction::Output,
                    contract,
                }],
            });
        candidate.document.bindings[0].from = osg_profiles::Endpoint {
            node_id: "constant".into(),
            port_id: "value".into(),
        };
        candidate.stage = Some(
            NativeProfileHost::stage(
                &self.resources,
                &self.games,
                &self.companions,
                self.controllers.clone(),
                false,
                &candidate,
            )
            .unwrap(),
        );
        candidate
    }
}
impl Drop for NativeFixture {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Release);
        if let Some(peer) = self.peer.take() {
            peer.join().unwrap();
        }
        if let Some(inventory) = self.inventory.take() {
            inventory.join().unwrap();
        }
        self.resources.shutdown();
        self.games.shutdown();
        self.companions.shutdown();
        self.controllers.shutdown();
    }
}

#[test]
fn companion_panel_loading_can_finish_after_the_old_three_second_deadline() {
    let fixture = NativeFixture::new();
    let candidate = fixture.candidate(false);
    fixture.baseline_delay_ms.store(3_400, Ordering::Release);
    let mut coordinator = crate::profile_session::Coordinator::new(fixture.host(), None);
    let started = Instant::now();
    coordinator.apply(candidate).unwrap();
    assert!(started.elapsed() >= std::time::Duration::from_millis(3_400));
    assert_eq!(coordinator.status().state, crate::profile_session::State::Running);
    assert!(coordinator.status().fault.is_none());
    let status = fixture.hub.command(&json!({"command":"companion_status"})).unwrap();
    assert_eq!(status["instances"][0]["publicationHash"], fixture.desired.publication_hash);
    assert_eq!(status["instances"][0]["armed"], true);
    coordinator.stop().unwrap();
    assert_eq!(fixture.hub.assignment_snapshot(&["instance".into()]).unwrap()["assignments"][0]["publicationHash"], fixture.original.publication_hash);
}

#[test]
fn native_control_cancels_a_loading_companion_without_waiting_for_its_deadline() {
    let fixture = NativeFixture::new();
    let candidate = fixture.candidate(false);
    fixture.baseline_delay_ms.store(10_000, Ordering::Release);
    let waiting = fixture.baseline_waiting.clone();
    let epoch = fixture.epoch.clone();
    let admission = fixture.games.read_model_signal();
    let canceller = std::thread::spawn(move || {
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        while !waiting.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline, "The peer never began loading its replacement panel");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let cancelled = Instant::now();
        // Stop/Recover invalidate this atomic epoch before taking the profile
        // coordinator lock, which is held by the pending activation.
        epoch.fetch_add(1, Ordering::AcqRel);
        admission.wake_profile_admission();
        cancelled
    });
    let mut coordinator = crate::profile_session::Coordinator::new(fixture.host(), None);
    let error = coordinator.apply(candidate).unwrap_err();
    let cancelled = canceller.join().unwrap();
    assert!(error.contains("cancelled"), "{error}");
    assert!(cancelled.elapsed() < std::time::Duration::from_secs(1), "Cancellation must interrupt the passive panel wait promptly");
    assert!(coordinator.status().owner.is_none());
    assert_eq!(fixture.hub.assignment_snapshot(&["instance".into()]).unwrap()["assignments"][0]["publicationHash"], fixture.original.publication_hash);
    coordinator.recover().unwrap();
    assert_eq!(coordinator.status().state, crate::profile_session::State::Stopped);
}

#[test]
fn native_activation_reports_the_devices_exact_load_failure_without_waiting_for_timeout() {
    let fixture = NativeFixture::new(); let candidate = fixture.candidate(false);
    fixture.baseline_delay_ms.store(10_000, Ordering::Release);
    let waiting = fixture.baseline_waiting.clone(); let hub = fixture.hub.clone(); let peer_session = fixture.peer_session.clone();
    let reporter = std::thread::spawn(move || {
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        while !waiting.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline,"The target never began loading");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let actual = peer_session.lock().unwrap().clone();
        let reply=hub.handle_wire(json!({"version":1,"type":"heartbeat","clientId":actual["clientId"],
            "sessionId":actual["sessionId"],"generation":actual["generation"],"publicationHash":actual["publicationHash"],
            "sequence":"1000000","panelError":true,"operation":{"instanceId":"instance","publicationHash":actual["publicationHash"],
            "sessionId":actual["sessionId"],"generation":actual["generation"],"phase":"failed","errorCode":"cache_full", "retryable":false,
            "message":"Active and incoming images do not fit in flash","completedBytes":0,"totalBytes":65536}}),"peer",hub.now_ms());
        assert_eq!(reply["ok"],true,"{reply}");
    });
    let mut coordinator = crate::profile_session::Coordinator::new(fixture.host(),None);
    let started=Instant::now(); let error=coordinator.apply(candidate).unwrap_err();
    reporter.join().unwrap();
    assert!(started.elapsed()<std::time::Duration::from_secs(2),"Terminal failures must not wait for the loading deadline");
    assert!(error.contains("cache_full")&&error.contains("Active and incoming images do not fit in flash"),"{error}");
    assert!(coordinator.status().owner.is_none());
    assert_eq!(fixture.hub.assignment_snapshot(&["instance".into()]).unwrap()["assignments"][0]["publicationHash"],fixture.original.publication_hash);
    coordinator.recover().unwrap();
}

#[test]
fn pre_open_failure_feedback_waits_for_a_new_report_and_never_rejects_a_retry_from_retained_error() {
    let initial=json!({"instanceId":"instance","publicationHash":"hash","attemptId":1,"phase":"failed","errorCode":"open-panel-rejected","retryable":true});
    let mut report=crate::companion_host::ProfilePanelOperation { operation:initial.clone(),live_session:false,fresh:true,fallback_expires_at:None };
    assert!(diagnostic_failure(&report,None).is_none(),"The first status on a newly detected link may still describe a prior failure");
    assert!(diagnostic_failure(&report,Some(&initial)).is_none(),"Retained failure cannot reject an explicit retry");
    report.operation["attemptId"]=json!(2);
    assert!(diagnostic_failure(&report,Some(&initial)).unwrap().contains("open-panel-rejected"),"A new exact-target attempt can fail before session-open");
    let mut previous_panel=initial.clone(); previous_panel["publicationHash"]=json!("previous-panel"); previous_panel["phase"]=json!("ready");
    assert!(diagnostic_failure(&report,Some(&previous_panel)).is_some(),"Pre-acquisition history distinguishes a fast new failure that arrived before the baseline wait started");
    report.fresh=false;
    assert!(diagnostic_failure(&report,Some(&initial)).is_none(),"Only current nonce-verified status can terminate the wait");
    report.fresh=true; report.operation["attemptId"]=json!(1);
    let mut opening=initial.clone(); opening["phase"]=json!("opening");
    assert!(diagnostic_failure(&report,Some(&opening)).is_some(),"An observed opening attempt can report its terminal failure");
    report.live_session=true;
    assert!(diagnostic_failure(&report,Some(&initial)).is_some(),"A current validated host session retains immediate failure handling");
}

#[test]
fn assignment_takeover_waits_for_the_background_inventorys_actual_generation() {
    // Cached old tokens cannot authorize the replacement writer. The actual
    // inventory arrives independently, even when publishing it takes longer
    // than a virtual output lease; the Host must keep waiting without discovery.
    let mut fixture = NativeFixture::with_inventory_interval(std::time::Duration::from_millis(600));
    fixture.desired = fixture.original.clone();
    let provider = fixture.companions.profile_provider();
    let before = provider.resource_inventory()[0].generation;
    assert!(before > 0);
    let published = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let captured = published.clone();
    *fixture.inventory_boundary.lock().unwrap() = Some((
        before + 1,
        Box::new(move || {
            assert_eq!(
                std::thread::current().name(),
                Some("fixture-companion-inventory")
            );
            std::thread::sleep(std::time::Duration::from_millis(600));
            captured.store(true, Ordering::Release);
        }),
    ));
    let mut coordinator = crate::profile_session::Coordinator::new(fixture.host(), None);
    let started = Instant::now();
    coordinator.apply(fixture.candidate(false)).unwrap();
    assert!(
        published.load(Ordering::Acquire),
        "Actual background publication must precede arming"
    );
    assert!(started.elapsed() >= std::time::Duration::from_millis(600));
    assert_eq!(
        coordinator.status().state,
        crate::profile_session::State::Running
    );
    let current = provider.resource_inventory()[0].generation;
    assert!(
        current > before,
        "Takeover must establish a new actual native baseline"
    );
    let listed = fixture
        .resources
        .request(&json!({"command":"profile_resources_list"}))
        .unwrap();
    let connections = listed["resources"][0]["connections"].as_array().unwrap();
    assert_eq!(
        connections.len(),
        1,
        "Only the exact verified native route is admitted"
    );
    assert_eq!(
        connections[0]["route"]["providerGeneration"],
        current.to_string()
    );
    assert_eq!(connections[0]["route"]["baselineReady"], true);
    coordinator.poll().unwrap();
    coordinator.stop().unwrap();
}

#[test]
fn feedback_only_takeover_waits_for_the_actual_background_generation() {
    let mut fixture = NativeFixture::with_inventory_interval(std::time::Duration::from_millis(600));
    fixture.desired = fixture.original.clone();
    let provider = fixture.companions.profile_provider();
    let before = provider.resource_inventory()[0].generation;
    let published = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let captured = published.clone();
    *fixture.inventory_boundary.lock().unwrap() = Some((
        before + 1,
        Box::new(move || {
            assert_eq!(
                std::thread::current().name(),
                Some("fixture-companion-inventory")
            );
            std::thread::sleep(std::time::Duration::from_millis(600));
            captured.store(true, Ordering::Release);
        }),
    ));
    let candidate = fixture.feedback_only_candidate();
    assert!(candidate.document.resources[0]
        .ports
        .iter()
        .all(|port| port.direction == osg_profiles::Direction::Input));
    let mut coordinator = crate::profile_session::Coordinator::new(fixture.host(), None);
    coordinator.apply(candidate).unwrap();
    assert!(published.load(Ordering::Acquire));
    let listed = fixture
        .resources
        .request(&json!({"command":"profile_resources_list"}))
        .unwrap();
    assert_eq!(
        listed["resources"][0]["connections"][0]["route"]["providerGeneration"],
        provider.resource_inventory()[0].generation.to_string()
    );
    assert_eq!(
        coordinator.status().state,
        crate::profile_session::State::Running
    );
    coordinator.poll().unwrap();
    coordinator.stop().unwrap();
}

#[test]
fn actual_peer_reconnect_between_inventory_capture_and_baseline_never_arms_the_old_generation() {
    let mut fixture = NativeFixture::with_inventory_interval(std::time::Duration::from_millis(600));
    fixture.desired = fixture.original.clone();
    let candidate = fixture.candidate(false);
    let provider = fixture.companions.profile_provider();
    let initial = provider.resource_inventory()[0].generation;
    let reconnected = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let captured = reconnected.clone();
    let current = provider.clone();
    let hub = fixture.hub.clone();
    *fixture.inventory_boundary.lock().unwrap() = Some((
        initial + 1,
        Box::new(move || {
            assert_eq!(
                std::thread::current().name(),
                Some("fixture-companion-inventory")
            );
            let old = current.resource_inventory()[0].generation;
            hub.disconnect_connection("peer", hub.now_ms());
            let deadline = Instant::now() + std::time::Duration::from_secs(2);
            loop {
                let observed = current.resource_inventory();
                if observed[0].generation > old && observed[0].online && observed[0].baseline_ready
                {
                    captured.store(observed[0].generation, Ordering::Release);
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "The actual wire peer did not reconnect with its fresh neutral baseline"
                );
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }),
    ));
    let mut coordinator = crate::profile_session::Coordinator::new(fixture.host(), None);
    let result = coordinator.apply(candidate);
    assert!(reconnected.load(Ordering::Acquire) > initial + 1);
    assert!(result.is_ok(), "A fresh exact-owned peer should finish bounded acquisition after a crossed inventory snapshot: {result:?}");
    assert_eq!(
        coordinator.status().state,
        crate::profile_session::State::Running
    );
    let listed = fixture
        .resources
        .request(&json!({"command":"profile_resources_list"}))
        .unwrap();
    assert_eq!(
        listed["resources"][0]["connections"][0]["route"]["providerGeneration"],
        reconnected.load(Ordering::Acquire).to_string()
    );
    coordinator.stop().unwrap();
}

#[test]
fn actual_host_acquires_desired_panel_reads_native_baseline_and_default_restores_original() {
    let fixture = NativeFixture::new();
    let journal = fixture._directory.path().join("session.json");
    let mut coordinator =
        crate::profile_session::Coordinator::new(fixture.host(), Some(journal.clone()));
    let stamp = || {
        let saved: serde_json::Value =
            serde_json::from_slice(&osg_persistence::test_support::read_evidence(&journal,"recovery-profile").unwrap()).unwrap();
        saved["active"]["receipts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["kind"] == ASSIGNMENT)
            .unwrap()["state"]["desired"]["ownership"]
            .clone()
    };
    let candidate = fixture.candidate(false);
    coordinator.apply(candidate).unwrap();
    assert_eq!(
        fixture
            .hub
            .assignment_snapshot(&["instance".into()])
            .unwrap()["assignments"][0]["publicationHash"],
        fixture.desired.publication_hash
    );
    coordinator.poll().unwrap();
    let deadline = Instant::now() + std::time::Duration::from_secs(1);
    loop {
        coordinator.poll().unwrap();
        if fixture.reply.lock().unwrap()["feedback"]["values"][0]["value"] == false {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Native feedback did not reach the actual wire peer: status={:?}, reply={}",
            coordinator.status(), fixture.reply.lock().unwrap()
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        fixture.reply.lock().unwrap()["feedback"]["values"][0]["provenance"],
        "local"
    );
    assert!(
        fixture
            .hub
            .clear_feedback(
                "instance",
                &fixture.desired.publication_hash,
                fixture.hub.now_ms()
            )
            .is_err(),
        "The legacy global feedback path cannot clear an owned panel"
    );
    let old_owner = coordinator.status().owner.clone().unwrap();
    let old_stamp = stamp();
    assert!(old_stamp["owner"].is_string());
    coordinator.apply(fixture.candidate(false)).unwrap();
    assert_eq!(
        coordinator.status().owner.as_ref().unwrap().session,
        old_owner.session
    );
    assert!(coordinator.status().owner.as_ref().unwrap().generation > old_owner.generation);
    assert_ne!(
        stamp(),
        old_stamp,
        "Each takeover has a distinct assignment receipt owner"
    );
    coordinator.apply(fixture.candidate(true)).unwrap();
    let restored = fixture
        .hub
        .assignment_snapshot(&["instance".into()])
        .unwrap();
    assert_eq!(
        restored["assignments"][0]["publicationHash"],
        fixture.original.publication_hash
    );
    coordinator.stop().unwrap();
    assert_eq!(
        fixture
            .hub
            .assignment_snapshot(&["instance".into()])
            .unwrap(),
        restored
    );
}

#[test]
fn actual_host_restart_restores_only_owned_original_panel_without_replaying_the_profile() {
    let fixture = NativeFixture::new();
    let journal = fixture._directory.path().join("profile-session.json");
    let mut coordinator =
        crate::profile_session::Coordinator::new(fixture.host(), Some(journal.clone()));
    coordinator.apply(fixture.candidate(false)).unwrap();
    coordinator.poll().unwrap();
    drop(coordinator); // Process loss leaves the durable intent and protected stamp.
    assert_eq!(
        fixture
            .hub
            .assignment_snapshot(&["instance".into()])
            .unwrap()["assignments"][0]["publicationHash"],
        fixture.desired.publication_hash
    );
    let mut restarted = crate::profile_session::Coordinator::new(fixture.host(), Some(journal));
    assert_eq!(
        restarted.status().state,
        crate::profile_session::State::RecoveryNeeded
    );
    assert!(restarted.status().owner.is_none());
    restarted.recover().unwrap();
    assert_eq!(
        restarted.status().state,
        crate::profile_session::State::Stopped
    );
    assert!(restarted.status().owner.is_none());
    assert_eq!(
        fixture
            .hub
            .assignment_snapshot(&["instance".into()])
            .unwrap()["assignments"][0]["publicationHash"],
        fixture.original.publication_hash
    );
    restarted.poll().unwrap();
    assert!(
        restarted.status().owner.is_none(),
        "Recovery never restarts the profile"
    );
}

#[test]
fn stale_native_preparation_fails_before_takeover_and_keeps_existing_panel_owner_renewing() {
    let fixture = NativeFixture::new();
    let mut coordinator = crate::profile_session::Coordinator::new(fixture.host(), None);
    coordinator.apply(fixture.candidate(false)).unwrap();
    let owner = coordinator.status().owner.clone().unwrap();
    let candidate = fixture.candidate(false);
    // Native setup changed while the candidate was staged. This update is
    // unrelated to the current panel, so failure must not revoke its run.
    let offer = fixture
        .hub
        .command(&json!({"command":"companion_pair_offer"}))
        .unwrap();
    let paired = fixture.hub.handle_wire(
        json!({"type":"pair","secret":offer["secret"],"companionId":"other-screen","name":"Other"}),
        "other-peer",
        fixture.hub.now_ms(),
    );
    fixture.hub.command(&json!({"command":"companion_approve","requestId":paired["requestId"],"companionId":"other-screen"})).unwrap();
    let error = coordinator.apply(candidate).unwrap_err();
    assert!(
        error.contains("changed after profile preparation"),
        "{error}"
    );
    assert_eq!(coordinator.status().owner.as_ref(), Some(&owner));
    coordinator.poll().unwrap();
    assert_eq!(coordinator.status().owner.as_ref(), Some(&owner));
    assert_eq!(
        fixture
            .hub
            .assignment_snapshot(&["instance".into()])
            .unwrap()["assignments"][0]["publicationHash"],
        fixture.desired.publication_hash
    );
    coordinator.stop().unwrap();
    assert_eq!(
        fixture
            .hub
            .assignment_snapshot(&["instance".into()])
            .unwrap()["assignments"][0]["publicationHash"],
        fixture.original.publication_hash
    );
}
