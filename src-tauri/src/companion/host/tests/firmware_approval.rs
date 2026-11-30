use super::*;

fn request() -> Value {
    json!({"command":"companion_usb_flash","clientId":"operator","companion":{
        "port":"COM7","profile":"sunton-3248s035r"}})
}

#[test]
fn approval_selection_rejects_caller_firmware_and_untyped_options() {
    let parsed=Selection::parse(&request()).unwrap();
    assert_eq!(parsed.port,"COM7");assert!(parsed.companion_id.is_none());
    for (key,value) in [("port",json!("")),("port",json!("COM7\nCOM8")),("port",json!(false)),
        ("profile",json!("unknown")),("companionId",json!("")),("companionId",json!("other/device")),
        ("firmware",json!([1,2,3])),("version",json!("9.9.9")),("preservePairing",json!(false)),
        ("url",json!("https://example.com/firmware.zip"))] {
        let mut invalid=request();invalid["companion"][key]=value;
        assert!(Selection::parse(&invalid).is_err(),"accepted {key}");
    }
    let mut update=request();update["companion"]["companionId"]=json!("paired-screen");
    assert_eq!(Selection::parse(&update).unwrap().companion_id.as_deref(),Some("paired-screen"));
    update["command"]=json!("companion_usb_update_prepare");assert!(Selection::parse(&update).is_err());
}

#[test]
fn preview_and_external_legacy_path_never_initialize_services_or_storage() {
    let directory=crate::test_directory();let path=directory.path().join("absent");
    let runtime=Runtime::new(Some(path.clone()),Arc::new(CompanionProvider::new(Arc::new(||1))));
    assert!(runtime.firmware_approval_preview(&request()).err().unwrap().contains("USB detection"));
    assert!(runtime.request_external(&request()).unwrap_err().contains("desktop approval"));
    let mut missing=request();missing.as_object_mut().unwrap().remove("clientId");
    assert!(runtime.firmware_approval_preview(&missing).err().unwrap().contains("identity"));
    assert!(runtime.services.get().is_none());assert!(runtime.metadata.get().is_none());assert!(!path.exists());
    runtime.shutdown();
    assert!(runtime.firmware_approval_preview(&request()).err().unwrap().contains("stopped"));
}

#[test]
fn firmware_metadata_observation_does_not_create_a_namespace() {
    let directory=crate::test_directory();let path=directory.path().join("absent");
    assert_eq!(retained_firmware(&path).unwrap(),json!({}));
    assert!(!path.exists());
}

#[test]
fn paired_preview_checks_board_and_retains_exact_host_and_firmware_observation() {
    let directory=crate::test_directory();
    let hub=Hub::new("approval-host".into(),Arc::new(osg_companion_service::NullSourceSink));
    let selected=Selection{port:"COM7".into(),profile:"sunton-3248s035r".into(),companion_id:Some("screen".into())};
    assert!(read_paired(&hub,directory.path(),&selected).is_err());
    let mut install=selected;install.companion_id=None;
    assert!(read_paired(&hub,directory.path(),&install).unwrap().is_none());
    assert!(!directory.path().join("companion-settings").exists());
}

#[test]
fn paired_revalidation_rejects_revocation_rotation_and_changed_firmware() {
    let previous=PairedSelection{host_token:"runtime:2".into(),name:"Screen".into(),
        firmware:json!({"version":"1.2.3","profile":"sunton-3248s035r"})};
    assert!(validate_paired_observation(&Some(previous.clone()),Some(previous.clone())).is_ok());
    assert!(validate_paired_observation(&Some(previous.clone()),None).is_err());
    let mut changed=previous.clone();changed.host_token="runtime:3".into();
    assert!(validate_paired_observation(&Some(previous.clone()),Some(changed)).is_err());
    let mut changed=previous.clone();changed.firmware["version"]=json!("2.0.0");
    assert!(validate_paired_observation(&Some(previous),Some(changed)).is_err());
    assert!(validate_paired_observation(&None,None).is_ok());
}
