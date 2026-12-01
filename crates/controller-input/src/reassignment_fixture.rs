use super::ControllerService;
use crate::registry::{Control, Definition, Identity};

impl ControllerService {
    pub fn seed_reassignment_fixture(&self) -> (String, String) {
        let definition = |path: &str| Definition {
            identity: Identity {
                backend: "test".into(), vendor_id: 0x231d, product_id: 0x0200, serial: None,
                collection: "fixture-controller".into(), fingerprint: String::new(), path: path.into(),
            },
            name: "Fixture Controller".into(),
            controls: vec![Control::new(9, 1, 1, 0, 0)], diagnostics: vec![],
        };
        let mut registry = self.registry.lock().unwrap();
        let remembered = registry.connect(definition("fixture-old-port")).unwrap();
        registry.disconnect(&remembered);
        let observed = registry.connect(definition("fixture-new-port")).unwrap();
        (remembered, observed)
    }
}
