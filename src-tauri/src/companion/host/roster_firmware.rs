//! Committed firmware metadata; source reconciliation never queries a device.
use super::*;
use std::path::Path;

pub(super) struct Cache {
    repository: Option<osg_persistence::Repository<Value>>,
    value: Value,
    error: Option<String>,
    loaded: bool,
    pub(super) revision: u64,
}

#[cfg(test)]
mod tests;
impl Default for Cache {
    fn default() -> Self {
        Self {
            repository: None,
            value: json!({}),
            error: None,
            loaded: false,
            revision: 0,
        }
    }
}
impl Cache {
    pub(super) fn detached(&self) -> Self {
        Self {
            repository: None,
            value: self.value.clone(),
            error: self.error.clone(),
            loaded: self.loaded,
            revision: self.revision,
        }
    }
    pub(super) fn accept(&mut self, candidate: Self) -> bool {
        if self.value == candidate.value {
            return false;
        }
        self.value = candidate.value;
        self.revision = self.revision.saturating_add(1);
        true
    }
    pub(super) fn persist(&mut self) -> Result<(), String> {
        let result = self
            .repository
            .as_ref()
            .map(|repository| repository.save(&self.value))
            .transpose();
        if let Err(error) = result {
            self.error = Some(error.clone());
            self.revision = self.revision.saturating_add(1);
            return Err(error);
        }
        Ok(())
    }
    pub(super) fn ready(&self) -> bool {
        self.loaded
    }
    pub(super) fn ensure(&mut self, directory: &Path) {
        if !self.loaded {
            self.load(directory);
        }
    }
    pub(super) fn load(&mut self, directory: &Path) {
        self.loaded = true;
        self.revision = self.revision.saturating_add(1);
        match crate::companion_settings::firmware(directory) {
            Ok((repository, value)) => {
                self.repository = Some(repository);
                self.value = value;
                self.error = None;
            }
            Err(error) => {
                self.repository = None;
                self.value = json!({});
                self.error = Some(error);
            }
        }
    }
    pub(super) fn reconcile(
        &mut self,
        host: &mut Value,
        devices: &[Value],
    ) -> Result<Value, String> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        let mut firmware = self.value.clone();
        firmware
            .as_object_mut()
            .ok_or("Saved firmware metadata is invalid.")?
            .retain(|id, _| {
                host["clients"].as_array().is_some_and(|clients| {
                    clients.iter().any(|client| client["companionId"] == *id)
                })
            });
        describe_usb_presence(host, devices);
        for usb in devices {
            if let Some(id) = usb["device"]["companionId"].as_str().filter(|id| {
                host["clients"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|c| c["companionId"] == *id))
            }) {
                let mut info = json!({"version":usb["device"]["firmwareVersion"].as_str().unwrap_or("unknown"),
                    "profile":usb["device"]["boardProfile"].as_str().or_else(||firmware[id]["profile"].as_str()),
                    "connectionMode":usb["device"]["connectionMode"].as_str().filter(|mode|matches!(*mode,"wifi"|"serial"))
                        .or_else(||firmware[id]["connectionMode"].as_str())});
                if let Ok(profile) =
                    osg_companion_service::render_profile::validate(&firmware[id]["renderProfile"])
                {
                    if profile["firmwareVersion"] == info["version"]
                        && profile["boardProfile"] == info["profile"]
                    {
                        info["renderProfile"] = profile;
                    }
                }
                firmware[id] = info;
            }
        }
        if let Some(clients) = host["clients"].as_array() {
            for client in clients {
                if client["kind"] != "esp32" {
                    continue;
                }
                if let Some(id) = client["companionId"].as_str() {
                    if client["renderProfileError"].is_null() {
                        if let Ok(profile) = osg_companion_service::render_profile::validate(
                            &client["renderProfile"],
                        ) {
                            if !firmware[id].is_object() {
                                firmware[id] = json!({});
                            }
                            firmware[id]["version"] = profile["firmwareVersion"].clone();
                            firmware[id]["profile"] = profile["boardProfile"].clone();
                            firmware[id]["renderProfile"] = profile;
                            continue;
                        }
                    }
                    if client["connected"] == true {
                        if let Some(info) = firmware
                            .as_object_mut()
                            .and_then(|rows| rows.get_mut(id))
                            .and_then(Value::as_object_mut)
                        {
                            info.remove("renderProfile");
                        }
                    }
                }
            }
        }
        if firmware != self.value {
            if let Some(repository) = &self.repository {
                repository.save(&firmware)?;
            }
            self.value = firmware.clone();
            self.revision = self.revision.saturating_add(1);
        }
        if let Some(metadata) = firmware.as_object_mut() {
            for info in metadata.values_mut() {
                if let Ok(profile) =
                    osg_companion_service::render_profile::validate(&info["renderProfile"])
                {
                    info["width"] = profile["screen"]["width"].clone();
                    info["height"] = profile["screen"]["height"].clone();
                } else if let Some((width, height)) =
                    screen_dimensions(info["profile"].as_str().unwrap_or(""))
                {
                    info["width"] = json!(width);
                    info["height"] = json!(height);
                }
            }
        }
        if let Some(clients) = host["clients"].as_array_mut() {
            for client in clients {
                if client["kind"] == "esp32" {
                    if let Ok(profile) =
                        osg_companion_service::render_profile::validate(&client["renderProfile"])
                    {
                        client["screen"] = profile["screen"].clone();
                    } else if let Some(id) = client["companionId"].as_str() {
                        if let Some(size) =
                            screen_dimensions(firmware[id]["profile"].as_str().unwrap_or(""))
                        {
                            client["screen"] = json!({"width":size.0,"height":size.1});
                        }
                    }
                }
            }
        }
        Ok(firmware)
    }
}
