use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc,
};

pub(super) struct Process {
    child: Child,
    input: ChildStdin,
    replies: mpsc::Receiver<Value>,
}
impl Process {
    pub(super) fn spawn(executable: &str, args: &[String], log: &Path) -> Self {
        let mut child = Command::new(executable)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(log).unwrap())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let (tx, replies) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                let reply = serde_json::from_str(&line).unwrap_or_else(|_| json!({"error":line}));
                if tx.send(reply).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            input,
            replies,
        }
    }
    pub(super) fn admin(&mut self, command: &str) -> Value {
        writeln!(self.input, "sim 1 {command}").unwrap();
        self.input.flush().unwrap();
        let value = self
            .replies
            .recv_timeout(Duration::from_secs(20))
            .expect("Production C process reply");
        assert_eq!(value["ok"], true, "{value}");
        value["simulation"].clone()
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(super) fn wait(
    mut read: impl FnMut() -> Value,
    accepts: impl Fn(&Value) -> bool,
    label: &str,
) -> Value {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let value = read();
        if accepts(&value) {
            return value;
        }
        assert!(Instant::now() < deadline, "{label}: {value}");
        std::thread::sleep(Duration::from_millis(40));
    }
}
pub(super) fn request(manager: &GatewayManager, command: &str, fields: Value) -> Value {
    let mut request = fields;
    request["command"] = json!(command);
    request["clientId"] = json!("dcs-module-protocol-fixture");
    let reply = manager.mcp_request(request);
    assert_eq!(reply["ok"], true, "{command}: {reply}");
    reply["state"].clone()
}

pub(super) struct FixtureProcess;
impl crate::game_discovery::Platform for FixtureProcess {
    fn integration_setup_supported(&self) -> bool {
        true
    }
    fn catalogue(&self, _: &BTreeMap<String, String>) -> Vec<Value> {
        vec![
            json!({"id":"dcs","name":"DCS process/wire fixture, no game","provider":"dcs-bios","installed":true,"executable":"/FIXTURE-NOT-ACTUAL-DCS.exe","launchSupported":false,"processMonitoringSupported":true}),
        ]
    }
    fn validate(&self, id: &str, path: &str) -> Result<(), String> {
        if id == "dcs" && path == "/FIXTURE-NOT-ACTUAL-DCS.exe" {
            Ok(())
        } else {
            Err("Only the labelled software fixture exists".into())
        }
    }
    fn launch(&self, _: &Value) -> Result<crate::game_discovery::ProcessIdentity, String> {
        panic!("No game launches in protocol fixture")
    }
    fn find(&self, _: &Value) -> Result<Option<crate::game_discovery::ProcessIdentity>, String> {
        Ok(Some(crate::game_discovery::ProcessIdentity {
            pid: 4242,
            path: "/FIXTURE-NOT-ACTUAL-DCS.exe".into(),
            epoch: 1,
        }))
    }
    fn alive(&self, identity: &crate::game_discovery::ProcessIdentity) -> Result<bool, String> {
        Ok(identity.pid == 4242
            && identity.epoch == 1
            && identity.path == "/FIXTURE-NOT-ACTUAL-DCS.exe")
    }
}

pub(super) struct Wire {
    pub altitude: Arc<AtomicU64>,
    pub frozen: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Wire {
    pub(super) fn new(port: u16) -> Self {
        let altitude = Arc::new(AtomicU64::new(9000));
        let frozen = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let (a, f, s) = (altitude.clone(), frozen.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
            let mut counter = 0u8;
            while !s.load(Ordering::Acquire) {
                if !f.load(Ordering::Acquire) {
                    counter = counter.wrapping_add(1);
                }
                let mut packet = vec![0x55; 4];
                let mut block = |address: u16, bytes: &[u8]| {
                    packet.extend(address.to_le_bytes());
                    packet.extend((bytes.len() as u16).to_le_bytes());
                    packet.extend(bytes);
                };
                let mut aircraft = [0; 24];
                aircraft[..5].copy_from_slice(b"A-10C");
                block(0, &aircraft);
                block(1076, &(a.load(Ordering::Acquire) as u16).to_le_bytes());
                block(65534, &[counter, 0]);
                udp.send_to(&packet, ("127.0.0.1", port)).unwrap();
                std::thread::sleep(Duration::from_millis(25));
            }
        });
        Self {
            altitude,
            frozen,
            stop,
            thread: Some(thread),
        }
    }
}
impl Drop for Wire {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

pub(super) fn game(root: &Path, port: u16) -> Arc<crate::games::GamesRuntime> {
    let user = root.join("fixture-user");
    std::fs::create_dir_all(&user).unwrap();
    crate::dcs_setup::fixture_module(&user);
    crate::dcs_setup::fixture_exports(&user);
    let catalogue = user.join("Scripts/DCS-BIOS/doc/json");
    std::fs::write(
        catalogue.join("CommonData.json"),
        include_bytes!("../fixtures/dcs-bios/CommonData-altitude.json"),
    )
    .unwrap();
    // The small shared aircraft fixture predates CommonData. Declare the
    // association explicitly, as the real DCS-BIOS aircraft catalogue does.
    std::fs::write(
        catalogue.join("AircraftAliases.json"),
        json!({"A-10C": ["A-10C", "CommonData"]}).to_string(),
    )
    .unwrap();
    let games = Arc::new(crate::games::GamesRuntime::test_runtime(
        Arc::new(|_| panic!("No retired panel runtime")),
        crate::games::Paths::in_directory(&root.join("game")),
        Arc::new(FixtureProcess),
    ));
    let revision =
        games.resource_catalogue()[0]["integrationSetup"]["providerSetupRevision"].clone();
    games.request(&json!({"command":"game_integration_settings_save","gameId":"dcs","expectedSetupRevision":revision,"userFolder":user,"aircraftModule":"A-10C","connection":{"cataloguePath":catalogue,"freshnessMs":1500,"commandHost":"127.0.0.1","commandPort":7778,"listenAddress":"127.0.0.1","listenPort":port,"multicastGroup":"239.255.50.10","multicastInterface":"127.0.0.1"}})).unwrap();
    let ready = games.resource_catalogue();
    assert_eq!(ready[0]["integrationSetup"]["state"], "ready", "{ready:?}");
    games
}

pub(super) fn build_candidate(
    resources: &crate::profile_resources::Runtime,
    games: &crate::games::GamesRuntime,
    companions: &crate::companion_host::Runtime,
    controllers: Arc<osg_controller_input::ControllerService>,
    module: &str,
) -> crate::profile_session::Candidate {
    resources.refresh_native().unwrap();
    let inventory = resources
        .request(&json!({"command":"profile_resources_list","offset":0,"limit":128}))
        .unwrap();
    let rows = inventory["resources"].as_array().unwrap();
    let device = rows
        .iter()
        .find(|row| row["attributes"]["moduleId"] == module)
        .unwrap();
    let game = rows
        .iter()
        .find(|row| {
            row["attributes"]["gameId"] == "dcs"
                && row["attributes"]["aircraftModule"] == "CommonData"
        })
        .unwrap();
    let inspect = |row: &Value| {
        resources.request(&json!({"command":"profile_resources_inspect","resourceId":row["id"],"offset":0,"limit":128})).unwrap()
    };
    let ports = inspect(device);
    let action = ports["ports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["descriptor"]["id"] == "action:led.boolean.set_enabled" && p["current"] == true)
        .expect("Actual boolean LED setter");
    let game_ports = inspect(game);
    let raw = game_ports["ports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["descriptor"]["id"] == "channel:common:CommonData:ALT_MSL_FT:0")
        .unwrap();
    let mut document: Value =
        serde_json::from_str(include_str!("../fixtures/profiles/blank.json")).unwrap();
    document["id"] = json!(uuid::Uuid::new_v4().to_string());
    document["name"] = json!("DCS altitude to production C module LED");
    document["eligibility"]["gameIds"] = json!(["dcs"]);
    document["resources"] = json!([
        {"id":"dcs", "name":"Fixture CommonData", "kind":"game", "required":true,
         "ports":[{"id":"altitude", "name":"Raw MSL altitude", "direction":"output",
                   "contract":raw["descriptor"]["contract"]}]},
        {"id":"module", "name":"Production C module", "kind":"device", "required":true,
         "ports":[{"id":"led", "name":"LED", "direction":"input",
                   "contract":action["descriptor"]["contract"]}]}
    ]);
    let template: Value =
        serde_json::from_str(include_str!("../fixtures/profiles/complete-rig.json")).unwrap();
    let mut nodes = template["processingNodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| {
            ["altitude-quantity", "feet-to-metres", "altitude-threshold"]
                .contains(&n["id"].as_str().unwrap())
        })
        .cloned()
        .collect::<Vec<_>>();
    let parameter = action["descriptor"]["contract"]["parameters"][0]["id"]
        .as_str()
        .unwrap();
    let boolean =
        json!({"delivery":"state","schema":{"type":"boolean"},"freshnessMs":1000,"fallback":false});
    nodes.push(json!({
        "id":"led-setter", "name":"Explicit LED setter",
        "operation":{"kind":"set-on-change", "arguments":[parameter]},
        "inputs":[{"id":parameter, "name":"Threshold", "direction":"input", "contract":boolean}],
        "outputs":[{"id":"invoke", "name":"Set LED", "direction":"output",
                    "contract":{"delivery":"invocation", "semantics":"setter",
                                "parameters":action["descriptor"]["contract"]["parameters"]}}]
    }));
    document["processingNodes"] = json!(nodes);
    let edges = [
        ("dcs", "altitude", "altitude-quantity", "raw"),
        ("altitude-quantity", "feet", "feet-to-metres", "feet"),
        ("feet-to-metres", "metres", "altitude-threshold", "altitude"),
        ("altitude-threshold", "warning", "led-setter", parameter),
        ("led-setter", "invoke", "module", "led"),
    ];
    document["bindings"] = json!(edges
        .iter()
        .enumerate()
        .map(|(i, (from, fp, to, tp))| {
            json!({"id":format!("route-{i}"),
               "from":{"nodeId":from, "portId":fp},
               "to":{"nodeId":to, "portId":tp}})
        })
        .collect::<Vec<_>>());
    let assignments = json!([
        {"resourceId":"dcs", "sourceId":game["id"],
         "ports":[{"profilePortId":"altitude", "observedPortId":raw["descriptor"]["id"],
                   "expectedContractHash":raw["contractHash"]}]},
        {"resourceId":"module", "sourceId":device["id"],
         "ports":[{"profilePortId":"led", "observedPortId":action["descriptor"]["id"],
                   "expectedContractHash":action["contractHash"]}]}
    ]);
    let mut candidate = crate::profile_session::Candidate {
        virtual_slots: Default::default(),
        launch_preparation: false,
        document: serde_json::from_value(document).unwrap(),
        assignments: serde_json::from_value(assignments).unwrap(),
        read_only: false,
        game_id: Some("dcs".into()),
        admission_epoch: Some(1),
        stage: None,
    };
    candidate.stage = Some(
        crate::profile_session_host::NativeProfileHost::stage(
            resources,
            games,
            companions,
            controllers,
            false,
            &candidate,
        )
        .unwrap(),
    );
    candidate
}
