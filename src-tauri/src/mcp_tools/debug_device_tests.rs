use super::*;
use std::sync::Mutex;

const GATEWAY: &str = "pico:OSG-PICO-0123456789abcdef";
const MODULE: &str = "00112233445566778899aabbccddeeff";

struct DebugGateway {
    requests: Mutex<Vec<(Value, Option<Value>)>>,
    response: Mutex<Value>,
}

impl Backend for DebugGateway {
    fn request(&self, request: Value) -> Value {
        self.reply(request, None)
    }

    fn guarded(&self, request: Value, owner: Value) -> Value {
        self.reply(request, Some(owner))
    }
}

impl DebugGateway {
    fn reply(&self, request: Value, owner: Option<Value>) -> Value {
        self.requests.lock().unwrap().push((request, owner));
        self.response.lock().unwrap().clone()
    }
}

fn fixture() -> (Tools, Arc<DebugGateway>) {
    let gateway = Arc::new(DebugGateway {
        requests: Mutex::new(vec![]),
        response: Mutex::new(json!({"ok":true,"state":{"gatewayId":GATEWAY,"backend":"pico",
            "connected":true,"modules":[
                {"id":MODULE,"boot":41,"online":true,"axes":[65535],"buttons":[1],"unrelated":"excluded"},
                {"id":MODULE,"boot":40,"online":true,"axes":[0]}
            ],"debug":{"maxDevices":8,"presets":["radio"],"devices":[
                {"id":MODULE,"boot":41,"axes":[4095],"online":true}
            ]}}})),
    });
    (Tools {
        backend: gateway.clone(), ledger: Mutex::new(Default::default()), drafts: Mutex::new(vec![]),
        cleanup_previews: Mutex::default(),
        workspace_uploads: Mutex::new(vec![]), integration: OnceLock::new(), approval_journal: None,
    }, gateway)
}

#[test]
fn debug_device_tools_translate_typed_operations_and_replay_once() {
    let (tools, gateway) = fixture();
    let described = tools.call("debug_devices_get", json!({"gatewayId":GATEWAY}), "reader");
    assert_eq!(described["data"]["debug"]["devices"][0]["id"], MODULE, "{described}");
    assert_eq!(described["data"]["moduleSamples"], json!([
        {"id":MODULE,"boot":41,"axes":[65535],"buttons":[1]}
    ]));
    for (change, wire_args) in [
        (json!({"kind":"add","preset":"radio"}), json!([])),
        (json!({"kind":"online","moduleId":MODULE,"boot":41,"enabled":false}), json!([0])),
        (json!({"kind":"direct","moduleId":MODULE,"boot":41,"enabled":true}), json!([1])),
        (json!({"kind":"reboot","moduleId":MODULE,"boot":41}), json!([])),
        (json!({"kind":"keepalive","moduleId":MODULE,"boot":41}), json!([])),
        (json!({"kind":"contact","moduleId":MODULE,"boot":41,"index":151,"pressed":true}), json!([151,1])),
        (json!({"kind":"axis","moduleId":MODULE,"boot":41,"channel":7,"value":4095}), json!([7,4095])),
        (json!({"kind":"hat","moduleId":MODULE,"boot":41,"index":3,"direction":-1}), json!([3,-1])),
        (json!({"kind":"turn","moduleId":MODULE,"boot":41,"index":7,"steps":-32}), json!([7,-32])),
        (json!({"kind":"selector","moduleId":MODULE,"boot":41,"index":7,"position":2}), json!([7,2])),
        (json!({"kind":"expansion","moduleId":MODULE,"boot":41,"index":7,"enabled":true}), json!([7,1])),
        (json!({"kind":"neutral","moduleId":MODULE,"boot":41}), json!([])),
    ] {
        let args = json!({"operationId":uuid::Uuid::new_v4(),"gatewayId":GATEWAY,
            "expectedActiveOwner":null,"change":change});
        let reply = tools.call("debug_device_change", args.clone(), "writer");
        assert_eq!(reply["ok"], true, "{change}: {reply}");
        assert_eq!(tools.call("debug_device_change", args, "writer"), reply);
        let requests = gateway.requests.lock().unwrap();
        let (request, owner) = requests.last().unwrap();
        assert_eq!(owner, &Some(Value::Null));
        assert_eq!(request["command"], "debug_invoke");
        assert_eq!(request["debugOperation"], change["kind"]);
        assert_eq!(request["debugArgs"], wire_args);
        assert_eq!(request["moduleId"], change["moduleId"]);
        assert_eq!(request["boot"], change["boot"]);
        assert_eq!(request["preset"], change["preset"]);
    }
    let requests = gateway.requests.lock().unwrap();
    assert_eq!(requests.len(), 13);
    assert_eq!(requests[0].0["command"], "debug_describe");
    assert!(requests[0].1.is_none());
}

#[test]
fn debug_device_rejects_unscoped_or_invalid_changes_before_dispatch() {
    let (tools, gateway) = fixture();
    assert_eq!(tools.call("debug_devices_get", json!({"gatewayId":"stm32:00112233445566778899aabb"}), "reader")["error"]["code"], "invalid_arguments");
    for change in [
        json!({"kind":"reboot","moduleId":MODULE}),
        json!({"kind":"add","preset":"radio","moduleId":MODULE}),
        json!({"kind":"axis","moduleId":MODULE,"boot":41,"channel":0,"value":4096}),
        json!({"kind":"axis","moduleId":MODULE,"boot":41,"channel":0,"value":0.5}),
        json!({"kind":"turn","moduleId":MODULE,"boot":41,"index":0,"steps":0}),
        json!({"kind":"neutral","moduleId":"x".repeat(32),"boot":41}),
        json!({"kind":"raw","args":["debug","neutral"]}),
    ] {
        let args = json!({"operationId":uuid::Uuid::new_v4(),"gatewayId":GATEWAY,
            "expectedActiveOwner":null,"change":change});
        assert_eq!(tools.call("debug_device_change", args, "writer")["error"]["code"], "invalid_arguments", "{change}");
    }
    assert!(gateway.requests.lock().unwrap().is_empty());
}

#[test]
fn debug_device_change_with_no_exact_readback_is_uncertain() {
    let (tools, gateway) = fixture();
    *gateway.response.lock().unwrap() = json!({"ok":true,"state":{"gatewayId":GATEWAY,"backend":"pico"}});
    assert_eq!(tools.call("debug_devices_get", json!({"gatewayId":GATEWAY}), "reader")["error"]["code"], "invalid_native_result");
    for response in [
        json!({"ok":true,"state":{"gatewayId":GATEWAY,"backend":"stm32","debug":{}}}),
        json!({"ok":false,"error":crate::stm32::DEBUG_OUTCOME_UNCERTAIN}),
    ] {
        *gateway.response.lock().unwrap() = response;
        let operation = uuid::Uuid::new_v4();
        let args = json!({"operationId":operation,"gatewayId":GATEWAY,"expectedActiveOwner":null,
            "change":{"kind":"neutral","moduleId":MODULE,"boot":41}});
        let reply = tools.call("debug_device_change", args.clone(), "writer");
        assert_eq!(reply["error"]["code"], "outcome_uncertain", "{reply}");
        assert_eq!(tools.call("debug_device_change", args, "writer"), reply);
    }
    assert_eq!(gateway.requests.lock().unwrap().len(), 3);
}
