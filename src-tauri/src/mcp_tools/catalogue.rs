use super::*;
#[path = "companion_catalogue.rs"]
mod companion;
#[path = "desktop_preview_catalogue.rs"]
mod desktop_preview_catalogue;
#[path = "hid_catalogue.rs"]
mod hid_catalogue;
#[path = "vjoy_debug_catalogue.rs"]
mod vjoy_debug_catalogue;

fn string(max: usize) -> Value {
    json!({"type":"string","minLength":1,"maxLength":max,"pattern":"^[^\\u0000-\\u001f\\u007f]*$"})
}
fn game_id() -> Value {
    json!({"type":"string","format":"game-id","minLength":1,"maxLength":96,"pattern":"^[a-z0-9][a-z0-9-]{0,95}$"})
}
fn integer(min: u64, max: u64) -> Value {
    json!({"type":"integer","minimum":min,"maximum":max})
}
fn uuid() -> Value {
    json!({"type":"string","format":"uuid","minLength":36,"maxLength":36})
}
fn assistant_conversation_fields() -> Vec<(&'static str, Value)> {
    vec![("conversationId",uuid()),("selectionRevision",integer(0,9007199254740991)),("expectedRevision",integer(0,9007199254740991))]
}
fn choice(values: &[&str]) -> Value {
    json!({"type":"string","enum":values})
}
fn object() -> Value {
    json!({"type":"object"})
}
fn nullable_revision() -> Value {
    json!({"type":["integer","null"],"minimum":1,"maximum":osg_profiles::MAX_REVISION})
}
fn revision() -> Value {
    integer(1, osg_profiles::MAX_REVISION)
}
pub(super) fn owner() -> Value {
    json!({"type":["object","null"],"description":"Exact profileSession.owner from profile_status, or explicit null when stopped. Never invent a native owner.","additionalProperties":false,"properties":{"session":string(36),"generation":revision(),"profileId":string(36),"profileRevision":revision(),"gameId":{"type":["string","null"]}},"required":["session","generation","profileId","profileRevision","gameId"]})
}
fn scope() -> Value {
    choice(&[
        "game-provider",
        "desktop",
        "selection-mode",
        "game-rule",
        "game-preference",
    ])
}
fn recovery_reference(provision: bool) -> Value {
    let hash = json!({"type":"string","pattern":"^sha256:[a-f0-9]{64}$"});
    if provision {
        return json!({"type":"object","additionalProperties":false,
            "properties":{"operation":string(36),"recordHash":hash,"target":integer(1,16),"refreshUncertain":{"type":"boolean"}},
            "required":["operation","recordHash","target","refreshUncertain"]});
    }
    let id = json!({"oneOf":[
        {"type":"object","additionalProperties":false,"properties":{"kind":choice(&["manual"])},"required":["kind"]},
        {"type":"object","additionalProperties":false,"properties":{"kind":choice(&["companion"]),"file":{"type":"string","pattern":"^instance-[a-f0-9]{32}$"}},"required":["kind","file"]}
    ]});
    json!({"type":"object","additionalProperties":false,"properties":{"id":id,"recordHash":hash,
        "owner":{"type":"object","additionalProperties":false,"properties":{"session":string(36),"generation":{"type":"string","maxLength":20,"pattern":"^[1-9][0-9]*$"}},"required":["session","generation"]}},
        "required":["id","owner","recordHash"]})
}
fn visibility_intent() -> Value {
    json!({"oneOf":[
        {"type":"object","additionalProperties":false,"properties":{"mode":choice(&["visible","hide-all","block-original-input"])},"required":["mode"]},
        {"type":"object","additionalProperties":false,"properties":{"mode":choice(&["hide-from-process"]),"executable":string(4096)},"required":["mode","executable"]}
    ]})
}
fn page() -> Vec<(&'static str, Value)> {
    vec![("offset", integer(0, 262_144)), ("limit", integer(1, 64))]
}
fn fields(
    mut base: Vec<(&'static str, Value)>,
    extra: Vec<(&'static str, Value)>,
) -> Vec<(&'static str, Value)> {
    base.extend(extra);
    base
}
pub(super) fn tool(name: &str, description: &str, properties: Vec<(&str, Value)>, required: &[&str]) -> Value {
    let mutation = is_mutation(name);
    let mut props = properties
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect::<serde_json::Map<String, Value>>();
    let mut required = required.iter().map(|key| json!(key)).collect::<Vec<_>>();
    if mutation && !is_streaming(name) {
        props.insert("operationId".into(),json!({"type":"string","format":"uuid","minLength":36,"maxLength":36,"description":"Fresh canonical lowercase UUID. Replay the exact same arguments with this identity to recover the original result; never reuse for different work."}));
        required.push(json!("operationId"));
    }
    let mut input = json!({"type":"object","properties":props,"required":required,"additionalProperties":false});
    if matches!(name, "profile_prepare_changes" | "profile_import" | "profile_editor_change") {
        input["$defs"] = schema::definitions();
    }
    json!({"name":name,"description":description,"inputSchema":input,"outputSchema":result_schema(),"annotations":{"readOnlyHint":!mutation,"destructiveHint":mutation,"idempotentHint":true,"openWorldHint":false}})
}

/// Explicit discoverable tasks; there is intentionally no generic invoke or
/// gateway command passthrough, even for an authenticated write-enabled client.
pub fn catalogue() -> Vec<Value> {
    let stm32_gateway = || json!({"type":"string","minLength":30,"maxLength":30,"pattern":"^stm32:[a-f0-9]{24}$"});
    let gateway_module = vec![
        ("gatewayId", stm32_gateway()),
        ("moduleId", json!({"type":"string","minLength":32,"maxLength":32,"pattern":"^[a-f0-9]{32}$"})),
    ];
    let gateway_action = vec![
        ("gatewayId", json!({"type":"string","minLength":30,"maxLength":30,"pattern":"^(stm32:[a-f0-9]{24}|pico:OSG-PICO-[a-fA-F0-9]{16})$"})),
        gateway_module[1].clone(),
        ("action", choice(&["enable","disable","update-profile","register","unregister"])),
    ];
    let gateway_hash = || json!({"type":"string","minLength":71,"maxLength":71,"pattern":"^sha256:[a-f0-9]{64}$"});
    let action_target = json!({"oneOf":[
        {"type":"object","additionalProperties":false,"required":["kind","gatewayId","moduleId"],
            "properties":{"kind":{"const":"gateway"},"gatewayId":gateway_action[0].1,"moduleId":gateway_module[1].1}},
        {"type":"object","additionalProperties":false,"required":["kind","key"],
            "properties":{"kind":{"const":"usb"},"key":string(256)}}
    ]});
    let action_page = || vec![("offset",integer(0,crate::actions::MAX_ACTIONS as u64)),("limit",integer(1,crate::actions::MAX_ACTIONS as u64))];
    let cleanup_targets = json!({"type":"array","minItems":1,"maxItems":64,"items":{"oneOf":[
        {"type":"object","additionalProperties":false,"required":["kind","sourceId"],
            "properties":{"kind":{"const":"controller"},"sourceId":uuid()}},
        {"type":"object","additionalProperties":false,"required":["kind","gatewayId","moduleId"],
            "properties":{"kind":{"const":"gateway-module"},"gatewayId":gateway_action[0].1,"moduleId":gateway_module[1].1}},
        {"type":"object","additionalProperties":false,"required":["kind","id"],
            "properties":{"kind":{"const":"remembered"},"id":string(512)}},
        {"type":"object","additionalProperties":false,"required":["kind","companionId"],
            "properties":{"kind":{"const":"companion"},"companionId":string(64)}}
    ]}});
    let mut tools=vec![
        tool("controller_update","Set the saved local name and role of a host controller. Discover its source ID in the controllers.inventory observation.",vec![("sourceId",json!({"type":"string","format":"uuid","minLength":36,"maxLength":36})),("name",string(80)),("role",choice(&["controller","joystick","wheelbase","pedals","throttle","panel"]))],&["sourceId","name","role"]),
        tool("device_actions_list","Discover the bounded firmware-advertised actions of a connected CAN or direct USB module. Returns its catalogue revision and route fingerprint for state reads.",fields(vec![("target",action_target.clone())],action_page()),&["target"]),
        tool("device_actions_state","Read current values for the readable actions on the exact module route and catalogue returned by device_actions_list.",fields(vec![("target",action_target.clone()),("expectedRouteHash",gateway_hash()),("expectedCatalogueRevision",integer(1,u32::MAX as u64))],action_page()),&["target","expectedRouteHash","expectedCatalogueRevision"]),
        tool("device_action_invoke","Request desktop approval to run one firmware-advertised CAN or direct USB action. Use the exact route fingerprint and catalogue revision from discovery and the advertised parameter values. Poll operation_status with the original operationId.",vec![("target",action_target),("expectedRouteHash",gateway_hash()),("expectedCatalogueRevision",integer(1,u32::MAX as u64)),("actionId",string(31)),("values",json!({"type":"array","maxItems":4,"items":{"anyOf":[{"type":"boolean"},{"type":"integer","minimum":i32::MIN,"maximum":i32::MAX},{"type":"string","maxLength":63}]}})),("expectedActiveOwner",owner())],&["target","expectedRouteHash","expectedCatalogueRevision","actionId","values","expectedActiveOwner"]),
        tool("gateway_controller_preview","Review an exact gateway controller action and its firmware capabilities. Use the returned fingerprint for the change.",gateway_action.clone(),&["gatewayId","moduleId","action"]),
        tool("gateway_controller_change","Request desktop approval to change one gateway controller. Automatic STM32 and Pico firmware publish their layouts. Legacy STM32 registration stages it. Poll operation_status with the original operationId.",fields(gateway_action,vec![("expectedStateHash",gateway_hash()),("expectedActiveOwner",owner())]),&["gatewayId","moduleId","action","expectedStateHash","expectedActiveOwner"]),
        tool("gateway_layout_preview","Review the pending USB controller layout of a connected legacy STM32 gateway.",vec![("gatewayId",stm32_gateway())],&["gatewayId"]),
        tool("gateway_layout_apply","Request desktop approval to publish a reviewed pending legacy STM32 USB controller layout. Poll operation_status with the original operationId.",vec![("gatewayId",stm32_gateway()),("expectedLayoutHash",gateway_hash()),("expectedActiveOwner",owner())],&["gatewayId","expectedLayoutHash","expectedActiveOwner"]),
        tool("gateway_module_forget_preview","Review one offline CAN module on a connected STM32 gateway and its roster fingerprint.",gateway_module.clone(),&["gatewayId","moduleId"]),
        tool("gateway_module_forget","Request desktop approval to forget one offline CAN module. Use the exact roster fingerprint and active owner. Poll operation_status with the original operationId.",fields(gateway_module,vec![("expectedRosterHash",json!({"type":"string","minLength":71,"maxLength":71,"pattern":"^sha256:[a-f0-9]{64}$"})),("expectedActiveOwner",owner())]),&["gatewayId","moduleId","expectedRosterHash","expectedActiveOwner"]),
        tool("controller_forget_preview","Review one offline remembered host controller and its saved profile references. Use the exact returned inventory fingerprint for removal.",vec![("sourceId",uuid())],&["sourceId"]),
        tool("controller_forget","Request desktop approval to forget one offline remembered host controller. Use the exact preview fingerprint and active owner. Poll operation_status using the original operationId.",vec![("sourceId",uuid()),("expectedInventoryHash",json!({"type":"string","minLength":71,"maxLength":71,"pattern":"^sha256:[a-f0-9]{64}$"})),("expectedActiveOwner",owner())],&["sourceId","expectedInventoryHash","expectedActiveOwner"]),
        tool("controller_reassign_preview","Review an offline remembered controller and a compatible connected controller. Use the exact returned inventory fingerprint for reassignment.",vec![("sourceId",uuid()),("observedId",uuid())],&["sourceId","observedId"]),
        tool("controller_reassign","Request desktop approval to move a connected controller to a remembered offline identity. Use the exact preview fingerprint and active owner. Poll operation_status using the original operationId.",vec![("sourceId",uuid()),("observedId",uuid()),("expectedInventoryHash",json!({"type":"string","minLength":71,"maxLength":71,"pattern":"^sha256:[a-f0-9]{64}$"})),("expectedActiveOwner",owner())],&["sourceId","observedId","expectedInventoryHash","expectedActiveOwner"]),
        tool("storage_status","List native SQLite backups and the exact catalogue revision. Backup paths and arbitrary SQL are never accepted.",vec![],&[]),
        tool("storage_create","Create an online SQLite backup with hash-checked immutable assets. One backup slot is reserved for restore rollback.",vec![("expectedRevision",integer(0,9007199254740990))],&["expectedRevision"]),
        tool("storage_cancel_create","Cancel the exact active backup creation reported by storage.backups before its inventory commit.",vec![("createId",json!({"type":"string","format":"uuid","minLength":36,"maxLength":36}))],&["createId"]),
        tool("storage_remove","Request desktop approval to retire one saved backup and clean up its bundle. Poll operation_status or cancel with operation_cancel using the original operationId.",vec![("id",string(36)),("expectedRevision",integer(0,9007199254740990))],&["id","expectedRevision"]),
        tool("storage_restore","Request desktop approval to restore one saved backup. An approved request requires stopped profiles and completed recovery, stops native workers and queues replacement of saved settings and content for the next restart. This invalidates historical credentials and cleanup authority. Poll operation_status or cancel with operation_cancel using the original operationId.",vec![( "id",string(36)),("expectedRevision",integer(0,9007199254740990))],&["id","expectedRevision"]),
        tool("storage_restart","Request desktop approval to restart Cockpit for the exact queued backup restore. Poll operation_status or cancel with operation_cancel using the original operationId. After restart, verify the restore locally and issue new credentials.",vec![],&[]),
        tool("ui_preferences_get","Read native SQLite UI preferences and revisions. Omit key for the eight frontend owners, or choose theme, devices-mode, canvas-navigation, canvas-styling, remembered, tray, progress, game-process-events or windows. Remembered observations remain stale/unowned until providers refresh.",vec![("key",choice(&["theme","devices-mode","canvas-navigation","canvas-styling","remembered","tray","progress","game-process-events","windows"]))],&[]),
        tool("ui_preferences_save","Save one exact native UI settings revision. Values: theme boolean; game-process-events boolean opts in to Windows process events when permitted; devices-mode list/topology; canvas-navigation {wheelAction:pan/zoom}; canvas-styling {arrowStyle:smooth/orthogonal,cornerRadius:0..100}; tray {closeToTray:boolean,minimizeToTray:boolean}; progress {delivery:system/window,position:bottom-right/bottom-left/top-right/top-left}; windows {x,y,width,height,scaleFactor,maximized} for next startup. Use device_history_preview and device_history_remove for local device history.",vec![("key",choice(&["theme","devices-mode","canvas-navigation","canvas-styling","tray","progress","game-process-events","windows"])),("expectedRevision",integer(0,9007199254740990)),("value",json!({"type":["boolean","string","object","null"]}))],&["key","expectedRevision","value"]),
        tool("devices_cleanup_preview","Review up to 64 offline controller, gateway module, remembered history or companion targets without removing them. Returns each target's eligibility, effect and available profile references with a five-minute client-bound preview.",vec![("targets",cleanup_targets)],&["targets"]),
        tool("devices_cleanup_apply","Request desktop approval for selected eligible targets from this client's exact cleanup preview. Poll operation_status for individual results. operation_cancel stops work after any target already started.",vec![("previewId",uuid()),("previewHash",json!({"type":"string","pattern":"^sha256:[a-f0-9]{64}$"})),("selectedIds",json!({"type":"array","minItems":1,"maxItems":64,"items":string(530)})),("expectedActiveOwner",owner())],&["previewId","previewHash","selectedIds","expectedActiveOwner"]),
        tool("gateway_history_preview","Review local history for one absent gateway. Returns the exact history revision, dependent entries, affected independent routes and saved profile use.",vec![("id",string(96))],&["id"]),
        tool("gateway_history_remove","Request desktop approval to remove an absent gateway and its dependent local history. Use the exact preview revision and poll operation_status. Independent routes and saved bindings are preserved.",vec![("id",string(96)),("expectedRevision",integer(1,9007199254740990))],&["id","expectedRevision"]),
        tool("device_history_preview","Read one local device history row and its stored revision. Discover its ID in ui_preferences_get remembered. This is saved metadata and does not report live device presence.",vec![("id",string(512))],&["id"]),
        tool("device_history_remove","Request desktop approval to remove one row from local device history. Use the exact revision from device_history_preview and poll operation_status. Live devices, profile bindings and remote storage are preserved.",vec![("id",string(512)),("expectedRevision",integer(1,9007199254740990))],&["id","expectedRevision"]),
        tool("operation_status","Inspect a retained mutation for this authenticated client. Protected operation summaries and checkpointed per-target cleanup receipts survive Cockpit restarts. Inspect uncertain targets before another write.",vec![("operationId",string(36))],&["operationId"]),
        tool("operation_cancel","Cancel this client's exact awaiting desktop approval, or stop remaining work in an executing device cleanup. Other executing operations and terminal operations report their current state.",vec![("operationId",string(36))],&["operationId"]),
        tool("profiles_list","List saved profile summaries, revisions, eligibility and selection. Saving and selection do not activate outputs.",page(),&[]),
        tool("profile_get","Read a saved portable profile and its exact machine-local resource assignments. Use returned revision for edits.",vec![("id",string(36))],&["id"]),
        tool("profile_virtual_slots_get","Read this computer's saved vJoy slot pins for one profile. These machine-local pins are separate from the portable profile document and do not acquire devices.",vec![("id",json!({"type":"string","format":"uuid","minLength":36,"maxLength":36}))],&["id"]),
        tool("profile_virtual_slot_set","Pin or unpin one logical virtual controller to a vJoy slot in this computer's local profile settings. Requires the exact saved profile revision; this does not activate or acquire the slot.",vec![("id",json!({"type":"string","format":"uuid","minLength":36,"maxLength":36})),("expectedRevision",revision()),("nodeId",json!({"type":"string","minLength":1,"maxLength":80,"pattern":"^[A-Za-z][A-Za-z0-9._-]{0,79}$"})),("slot",json!({"type":["integer","null"],"minimum":1,"maximum":16}))],&["id","expectedRevision","nodeId","slot"]),
        tool("profile_export","Export one portable JSON profile. Machine-local assignments are deliberately separate.",vec![("id",string(36))],&["id"]),
        tool("profile_status","Inspect selected, saved and applied snapshots, exact native owner, recovery and automatic policy. This never starts outputs.",vec![],&[]),
        tool("profile_select","Manually select a saved profile at its exact revision. Supply the active owner observed in profile_status or explicit null. Selection pins Manual mode and leaves the applied profile and outputs unchanged.",vec![("id",uuid()),("expectedRevision",revision()),("expectedActiveOwner",owner())],&["id","expectedRevision","expectedActiveOwner"]),
        tool("profile_read_model_page","Read one immutable UTF-8 chunk of automatic rules by a digest issued in profiles.runtime. Concatenate chunks, verify SHA-256 and parse the exact rules array. Expired identities require a fresh observation baseline. This reads only the process-local cache.",vec![("id",json!({"type":"string","pattern":"^sha256:[0-9a-f]{64}$","minLength":71,"maxLength":71})),("offset",integer(0,3*1024*1024))],&["id","offset"]),
        tool("game_read_model_page","Read an issued immutable UTF-8 game projection or artwork chunk. Verify the digest and byte count before using its paged JSON tree or image. Expired identities require a new observation baseline. This reads only process-local prepared memory.",vec![("id",json!({"type":"string","pattern":"^sha256:[0-9a-f]{64}$","minLength":71,"maxLength":71})),("offset",integer(0,16*1024*1024))],&["id","offset"]),
        tool("can_input_inspect","Read the fresh passive CAN input preview for one observed gateway and module. Use can.inputs.<gateway serial>.<module identity>. This sends no device command.",vec![("topic",string(68))],&["topic"]),
        tool("workspace_read_model_page","Read an issued immutable UTF-8 workspace page from the passive process-local cache. Verify the digest and byte count; an expired identity requires a fresh workspace observation.",vec![("id",json!({"type":"string","pattern":"^sha256:[0-9a-f]{64}$","minLength":71,"maxLength":71})),("offset",integer(0,16*1024*1024))],&["id","offset"]),
        tool("workspace_client_renew","Keep only this client's existing unexpired gateway configuration leases alive. Does not acquire a lease, renew output authority, connect, query a device or fetch display state. Returns current owned module IDs; stop renewal when editing ends.",vec![("gatewayId",string(80))],&["gatewayId"]),
        tool("profile_create","Create an empty saved profile without changing the applied run. Prefer profile_prepare_changes for validated authoring.",vec![("name",string(80))],&["name"]),
        tool("profile_duplicate","Duplicate an exact saved revision to a new identity without activating it. Reconnect retries require the original operationId.",vec![("id",string(36)),("name",string(80)),("expectedRevision",revision())],&["id","name","expectedRevision"]),
        tool("profile_rename","Rename exactly one saved revision. A stale expectedRevision is rejected; no activation is implied.",vec![("id",string(36)),("name",string(80)),("expectedRevision",revision())],&["id","name","expectedRevision"]),
        tool("profile_delete","Request desktop approval to delete exactly one saved revision. Poll operation_status or cancel with operation_cancel using the original operationId. Default and active profiles are protected by native admission.",vec![("id",string(36)),("expectedRevision",revision())],&["id","expectedRevision"]),
        tool("profile_reset_preview","Review the saved profile library and the native eligibility for replacing it with Default. The preview leaves the library and outputs unchanged.",vec![],&[]),
        tool("profile_reset","Request desktop approval to replace the exact reviewed saved profile library with Default. Use the hash and owner from profile_reset_preview. Stop applied profiles and resolve runtime recovery before requesting reset.",vec![("expectedLibraryHash",json!({"type":"string","pattern":"^sha256:[a-f0-9]{64}$"})),("expectedActiveOwner",owner())],&["expectedLibraryHash","expectedActiveOwner"]),
        tool("profile_import","Validate and import a portable profile into a fresh identity. Unknown nested fields, oversized graphs and invalid bindings are rejected.",vec![("document",schema::reference("ProfileDocument")),("name",string(80))],&["document"]),
        tool("resources_list","List cached native devices, modules, controllers, games and companions. Retained offline identities are distinguished from current capabilities.",page(),&[]),
        tool("resource_inspect","Inspect current/retained native port descriptors, contracts and stable identity evidence. These metadata do not grant output ownership.",fields(vec![("resourceId",string(36))],page()),&["resourceId"]),
        tool("resource_search_ports","Search command/telemetry/action port metadata within one exact resource, returning a bounded matching page. Refresh after capabilityStamp changes.",fields(vec![("resourceId",string(36)),("search",string(200))],page()),&["resourceId","search"]),
        tool("processing_operations_list","Discover/search native processing operations and their exact typed parameter schemas before adding a ProcessingNode. Returns stable schema hashes and bounded metadata; the shared native compiler decides compatibility with declared input/output port contracts. This is passive metadata and executes no operation.",fields(vec![("search",json!({"type":"string","maxLength":200})),("category",choice(&["numeric","logic","event","text","action","quantity","script","other"]))],page()),&[]),
        tool("games_list","List registered games, the current libraryRevision, tags, provider readiness and vehicle context. Use game_discovery_status for paged scan results.",page(),&[]),
        tool("game_profile_candidates","Read matching saved profiles and the remembered choice for one registered game. The candidatesHash covers the whole native snapshot. If it changes between pages, read again from the first page. Does not select, activate or launch anything.",fields(vec![("gameId",game_id())],page()),&["gameId"]),
        tool("game_launch","Request desktop approval to activate a matching profile and launch a registered game. Use the exact game_profile_candidates fingerprint and profile_status owner. Choose a matching profile before remembering it. Poll operation_status with the original operationId, or inspect native progress with activation_current.",vec![("gameId",game_id()),("expectedCandidatesHash",json!({"type":"string","pattern":"^sha256:[a-f0-9]{64}$"})),("expectedActiveOwner",owner()),("profileId",uuid()),("rememberChoice",json!({"type":"boolean"}))],&["gameId","expectedCandidatesHash","expectedActiveOwner"]),
        tool("game_discovery_start","Scan installed platform libraries and user-added folders. Optional paths must be existing folders containing game folders; only immediate child directories are considered, excluding existing installations and platform library trees. Returns a scan ID immediately; use game_discovery_status to poll and game_discovery_apply to commit selected actions. No catalogue changes occur before Apply.",vec![("paths",json!({"type":"array","maxItems":64,"items":{"type":"string","minLength":1,"maxLength":4096}}))],&[]),
        tool("game_discovery_status","Read progress, discovered entries and diagnostics for one exact discovery scan. Results are paged; Add/Update entries default selected and Remove entries default unselected. showAll includes paged unique installations, including unchanged games; library optionally filters both lists. Platform-owned installations are excluded from Local paths.",fields(vec![("scanId",string(36)),("showAll",json!({"type":"boolean"})),("library",choice(&["steam","epic","battlenet","ea","ubisoft","gog","xbox","disk"]))],page()),&["scanId"]),
        tool("game_discovery_apply","Atomically apply selected actions from the exact discovery scan. Batches that remove or replace saved installations require desktop approval. Use operation_status or operation_cancel with the original operationId.",vec![("scanId",string(36)),("actions",json!({"type":"array","maxItems":512,"items":{"type":"object","additionalProperties":false,"properties":{"id":string(256),"selected":{"type":"boolean"},"executable":{"type":["string","null"],"maxLength":4096},"replaceInstallationId":{"type":["string","null"],"maxLength":256},"gameId":game_id()},"required":["id","selected"]}}))],&["scanId","actions"]),
        tool("game_metadata_get","Read cached Wikidata game metadata, provenance, genres, platforms, developers, publishers, release dates and external identifiers for a discovered game. Performs no network request or metadata changes. A rescan populates this cache; not-cached and unmatched are normal outcomes.",vec![("gameId",game_id())],&["gameId"]),
        tool("game_artwork_list","List cached artwork for the exact library identities attached to one imported game. Returns thumbnail images and opaque IDs; use game_artwork_preview before aligning and saving an image.",fields(vec![("gameId",game_id())],page()),&["gameId"]),
        tool("game_artwork_preview","Load a full bounded image for an artwork ID returned by game_artwork_list. No saved image changes until game_background_save.",vec![("gameId",game_id()),("artworkId",string(64))],&["gameId","artworkId"]),
        tool("game_background_save","Save a game's image and normalized 16:9 crop from game_artwork_preview. To reset the saved artwork, use path:null with only gameId and operationId and wait for desktop approval.",vec![("gameId",game_id()),("imageData",string(174792)),("crop",json!({"type":"object","additionalProperties":false,"properties":{"x":{"type":"number","minimum":0,"maximum":1},"y":{"type":"number","minimum":0,"maximum":1},"width":{"type":"number","exclusiveMinimum":0,"maximum":1},"height":{"type":"number","exclusiveMinimum":0,"maximum":1}},"required":["x","y","width","height"]})),("path",json!({"type":["string","null"],"maxLength":4096})),("positionX",json!({"type":"number","minimum":0,"maximum":100})),("positionY",json!({"type":"number","minimum":0,"maximum":100}))],&["gameId"]),
        tool("game_add","Add one local game directly from its root folder and executable, with a name and optional image file. Does not scan other libraries, launch a game or start an integration. The executable must be inside the selected root.",vec![("name",string(80)),("installPath",string(4096)),("executable",string(4096)),("imagePath",string(4096))],&["name","installPath","executable"]),
        tool("game_tags_list","List the shared game tag taxonomy without changing game metadata.",vec![],&[]),
        tool("game_tag_definitions_save","Edit the game taxonomy using exact expectedTags. Deleting saved tag IDs and their game assignments requires desktop approval. Poll operation_status or cancel with operation_cancel using the original operationId.",vec![("tags",json!({"type":"object","maxProperties":128,"propertyNames":{"type":"string","format":"game-id"},"additionalProperties":{"type":"string","minLength":1,"maxLength":48}})),("expectedTags",json!({"type":"object","maxProperties":128,"propertyNames":{"type":"string","format":"game-id"},"additionalProperties":{"type":"string","minLength":1,"maxLength":48}}))],&["tags","expectedTags"]),
        tool("game_tags_save","Replace one game's complete tag ID list using exact expectedTagIds for optimistic concurrency. Tag IDs use the generic game ID syntax; at most 32 unique IDs are allowed.",vec![("gameId",game_id()),("tagIds",json!({"type":"array","maxItems":32,"uniqueItems":true,"items":game_id()})),("expectedTagIds",json!({"type":"array","maxItems":32,"uniqueItems":true,"items":game_id()}))],&["gameId","tagIds","expectedTagIds"]),
        tool("game_save","Update metadata or selected installation for one already discovered game. This does not launch a game or start a provider.",vec![("gameId",game_id()),("name",string(128)),("installationId",string(256)),("executable",json!({"type":["string","null"],"maxLength":4096}))],&["gameId"]),
        tool("game_rescan","Refresh only one discovered game's registered installations, artwork and platform metadata. Preserves existing tags and user artwork. Does not scan other games or launch anything.",vec![("gameId",game_id())],&["gameId"]),
        tool("game_remove","Request desktop approval to remove one game registration and its installations from Cockpit. Use the libraryRevision from games_list as expectedRevision. Poll operation_status or cancel with operation_cancel using the original operationId.",vec![("gameId",game_id()),("expectedRevision",integer(0,9007199254740990))],&["gameId","expectedRevision"]),
        tool("game_installation_select","Select one discovered installation for a registered game without launching it.",vec![("gameId",game_id()),("installationId",string(256))],&["gameId","installationId"]),
        tool("game_vehicles_list","Search/page one game's retained native aircraft/car catalogue without selecting a vehicle, registering resources or starting a provider. Includes current native vehicle context and a catalogue/setup stamp; these metadata do not prove current live readiness.",fields(vec![("gameId",game_id()),("search",json!({"type":"string","maxLength":200}))],page()),&["gameId"]),
        tool("game_telemetry_inspect","Read bounded telemetry values and canonical channel metadata from one game. Subscribe to games.telemetry for capture and expiry invalidations. X-Plane inspection requests its selected datarefs from the existing source.",fields(vec![("gameId",string(64)),("search",json!({"type":"string","maxLength":200})),("group",json!({"type":"string","maxLength":256}))],page()),&[]),
        tool("game_process_monitor_enable","Request Cockpit approval to monitor the currently observed X-Plane or Assetto process. Once approved, Windows may show separate consent for a temporary helper. Inspect games_list for monitoring progress.",vec![("gameId",game_id())],&["gameId"]),
        tool("game_process_monitor_cancel","Cancel pending permission or stop process monitoring for this X-Plane or Assetto integration. This withdraws its telemetry authority and closes its temporary helper.",vec![("gameId",game_id())],&["gameId"]),
        tool("game_integration_check","Check the selected installation using the native integration workflow. DCS can inspect an explicit Saved Games folder. Assetto verification may start a bounded job. Observe games.jobs and games.detail for its result.",vec![("gameId",game_id()),("userFolder",string(4096))],&["gameId"]),
        tool("game_integration_setup","Set up or repair the integration for the selected installation. Use provider-specific connection overrides and a DCS Saved Games folder when required. Observe games.jobs and games.detail for progress.",vec![("gameId",game_id()),("userFolder",string(4096)),("connection",object())],&["gameId"]),
        tool("game_integration_cancel","Cancel the exact integration setup or verification job. Pass its run ID from games.jobs as jobId and observe games.jobs for the outcome.",vec![("gameId",game_id()),("jobId",string(36))],&["gameId","jobId"]),
        tool("game_integration_remove","Request desktop approval to remove the integration from the selected installation. Approved DCS removal queues a native job for the exact managed Saved Games folder. Inspect games.jobs for its outcome.",vec![("gameId",game_id()),("userFolder",string(4096))],&["gameId"]),
        tool("game_integration_recover","Recover interrupted DCS integration setup using the retained native recovery record. DCS must be closed.",vec![("gameId",game_id())],&["gameId"]),
        tool("game_aircraft_resource","Explicitly register an installed DCS aircraft catalogue as an authoring resource in native inventory. This changes catalogue discovery but does not activate a game/provider/profile. Uses native installed catalogue validation; accepts no filesystem path.",vec![("vehicleId",string(128))],&["vehicleId"]),
        tool("companions_list","List retained companion resources with exact identities and connection state from the native inventory.",page(),&[]),
        tool("mcp_settings_get","Read this running Cockpit MCP server's public configuration, credential metadata and exact settingsRevision. Bearer tokens and hashes are excluded.",vec![],&[]),
        tool("desktop_autostart_get","Read Cockpit's OS sign-in registration and its opaque fingerprint.",vec![],&[]),
        tool("desktop_autostart_set","Change whether Cockpit starts at OS sign-in. Use the exact fingerprint from desktop_autostart_get. Success requires verified native registration.",vec![("enabled",json!({"type":"boolean"})),("expectedRegistrationHash",json!({"type":"string","minLength":71,"maxLength":71,"pattern":"^sha256:[a-f0-9]{64}$"}))],&["enabled","expectedRegistrationHash"]),
        tool("assistant_ollama_models","List model names from the Ollama service on the specified loopback port.",vec![("port",integer(1024,65535))],&["port"]),
        tool("assistant_ollama_settings_get","Read saved machine-local Ollama enablement, port, model and settings revision.",vec![],&[]),
        tool("assistant_ollama_settings_save","Save Ollama enablement, port and model at the exact revision. Test a new enabled connection with assistant_ollama_probe before saving. Changing settings stops the old assistant turn.",vec![("expectedRevision",integer(0,9007199254740991)),("enabled",json!({"type":"boolean"})),("port",integer(1024,65535)),("model",json!({"type":"string","maxLength":128}))],&["expectedRevision","enabled","port","model"]),
        tool("assistant_ollama_probe","Verify one Ollama model using a synthetic streaming tool call. This may load the model. The probe sends no Cockpit context and cannot execute Cockpit tools.",vec![("port",integer(1024,65535)),("model",string(128))],&["port","model"]),
        tool("assistant_api_connection_get","Read the machine-local API connection endpoint, model, and revision from Cockpit settings.",vec![],&[]),
        tool("assistant_api_connection_remove","Request desktop approval to remove the saved API connection and its protected key at the exact revision. Poll operation_status or cancel with operation_cancel using the original operationId.",vec![("expectedRevision",integer(1,9007199254740991))],&["expectedRevision"]),
        tool("assistant_api_connection_enroll","Request desktop enrollment of an API connection at the exact saved revision. The trusted review collects a fresh API key and tests the displayed endpoint and model before saving. Poll operation_status or cancel with operation_cancel using the original operationId.",vec![("expectedRevision",integer(0,9007199254740991)),("endpoint",string(2048)),("model",string(128))],&["expectedRevision","endpoint","model"]),
        tool("assistant_provider_get","Read the selected assistant provider, its readiness and safe connection metadata.",vec![],&[]),
        tool("assistant_provider_select","Select a desktop assistant provider or turn the assistant off at the exact selection revision. This retires the prior desktop run. An unconfigured provider returns ready=false. Inference requires a ready connection and an explicit Ask.",vec![("expectedRevision",integer(0,9007199254740991)),("provider",choice(&["off","ollama","chatCompletions"]))],&["expectedRevision","provider"]),
        tool("assistant_turn_start","Start one assistant turn for the exact selected provider revision. Omit conversationId for a fresh conversation or pass the returned ID to continue with retained plain-text context. The prompt is UTF-8 text up to 8192 bytes. Poll assistant_turn_status or stop using the returned requestId.",fields(assistant_conversation_fields(),vec![("prompt",json!({"type":"string","maxLength":8192}))]),&["selectionRevision","expectedRevision","prompt"]),
        tool("assistant_turn_status","Read lifecycle, retained output and up to four live progress events for one owned assistant turn. Start with afterSequence omitted or zero and pass progress.nextSequence for the next page. hasMore signals more retained events; gap signals older events aged out, and truncated signals that the turn reached its progress budget. Text is cumulative within its round.",vec![("requestId",uuid()),("afterSequence",integer(0,9007199254740991))],&["requestId"]),
        tool("assistant_turn_stop","Urgently stop one assistant turn owned by this authenticated client.",vec![("requestId",uuid())],&["requestId"]),
        tool("assistant_conversation_get","Read up to twelve retained turns of an owned conversation for the exact currently enabled provider revisions. Use each requestId with assistant_turn_status for live progress and native receipts.",assistant_conversation_fields(),&["conversationId","selectionRevision","expectedRevision"]),
        tool("assistant_conversation_clear","Stop an owned conversation's exact turn and forget its context and progress. Native effect receipts remain available by requestId. The exact conversationId and revisions make retries idempotent while those requests are retained.",assistant_conversation_fields(),&["conversationId","selectionRevision","expectedRevision"]),
        tool("assistant_api_connection_probe","Verify the exact saved API connection with a synthetic streamed function call. The request uses the configured credential and may incur provider usage. The test sends no Cockpit context and executes no tool.",vec![("expectedRevision",integer(1,9007199254740991))],&["expectedRevision"]),
        tool("assistant_api_connection_probe_draft","Request a trusted desktop test of an unsaved endpoint and model at the exact saved connection revision. Enter the one-use API key in the Cockpit review. The synthetic streamed function call sends no Cockpit context and leaves saved settings unchanged. Poll operation_status using the original operationId.",vec![("expectedRevision",integer(0,9007199254740991)),("endpoint",string(2048)),("model",string(128))],&["expectedRevision","endpoint","model"]),
        tool("mcp_settings_update","Request desktop approval to save local MCP enablement and port at exact expectedSettingsRevision. A port change requires reconnecting at the approved port.",vec![("enabled",json!({"type":"boolean"})),("port",integer(1024,65535)),("expectedSettingsRevision",integer(0,9007199254740991))],&["enabled","port","expectedSettingsRevision"]),
        tool("mcp_credential_create","Request desktop approval to create a named read/write credential at the exact settings revision. After approval, show its token in the desktop AI integration settings.",vec![("name",string(80)),("scope",choice(&["read","write"])),("expectedSettingsRevision",integer(0,9007199254740991))],&["name","scope","expectedSettingsRevision"]),
        tool("mcp_credential_rotate","Request desktop approval to replace a credential at exact expectedSettingsRevision while retaining its name and scope. After approval, show the replacement token in the desktop AI integration settings.",vec![("id",string(36)),("expectedSettingsRevision",integer(0,9007199254740991))],&["id","expectedSettingsRevision"]),
        tool("mcp_credential_revoke","Request desktop approval to revoke one credential at exact expectedSettingsRevision. Approval removes that credential's access.",vec![("id",string(36)),("expectedSettingsRevision",integer(0,9007199254740991))],&["id","expectedSettingsRevision"]),
        tool("companion_listener_get","Read native listener configuration, configured/live state, errors and exact settingsRevision. Subscribe to companion.listener for committed configuration and lifecycle changes.",vec![],&[]),
        tool("companion_listener_save","Request desktop approval to enable or disable the companion listener at the exact expectedSettingsRevision. Enable requires address IP, port, advertisedHost and discovery. The approved setting is saved before starting or stopping the listener. Bind failures retain configured intent and return the live error. Poll operation_status or cancel using the original operationId.",vec![("enabled",json!({"type":"boolean"})),("expectedSettingsRevision",integer(0,9007199254740991)),("address",string(64)),("port",integer(1024,65535)),("advertisedHost",string(253)),("discovery",json!({"type":"boolean"}))],&["enabled","expectedSettingsRevision"]),
        tool("companion_panels_list","List retained verified companion panel publications and compatibility; publication hashes are immutable authoring metadata.",page(),&[]),
        tool("designer_workspace_read","Read the native designer workspace as UTF-8 JSON in 48 KiB base64 chunks. Preserve revision and workspaceHash; pass expectedHash for later offsets to reject concurrent edits. Null JSON means no saved workspace. Drafts, source revisions and verified publications share one native SQLite authority.",vec![("offset",integer(0,67108864)),("expectedHash",string(71))],&[]),
        tool("designer_workspace_begin","Begin a bounded designer snapshot upload. Read current workspace first; edit its plain sources/drafts/publications. Provide byte length and sha256 hash of the complete UTF-8 JSON. Nothing is persisted until commit; uploads expire after ten minutes.",vec![("expectedRevision",integer(0,9007199254740991)),("expectedLibraryRevision",integer(0,9007199254740991)),("totalBytes",integer(1,67108864)),("workspaceHash",string(71))],&["expectedRevision","expectedLibraryRevision","totalBytes","workspaceHash"]),
        tool("designer_workspace_chunk","Append at most 48 KiB of UTF-8 JSON bytes, base64 encoded, to your exact uploadId at the acknowledged byte offset.",vec![("uploadId",string(36)),("offset",integer(0,67108864)),("base64",string(65536))],&["uploadId","offset","base64"]),
        tool("designer_workspace_commit","Validate and atomically save the complete designer workspace plus immutable shared widget sources at expectedRevision. Rejected or busy writes preserve current data and keep the upload for retry. Saving authoring data does not assign or activate outputs.",vec![("uploadId",string(36))],&["uploadId"]),
        tool("designer_workspace_abort","Discard your incomplete designer upload without changing saved state.",vec![("uploadId",string(36))],&["uploadId"]),
        tool("widgets_list","List generic widget sources in the shared Cockpit Widgets library. Returns the latest source revision; Toggle is the sole built-in seed.",page(),&[]),
        tool("widget_get","Read the current plain widget source by ID. Artwork, states, signal expressions and effects compile into finished pixels.",vec![("id",string(64))],&["id"]),
        tool("widget_save","Save one current widget source in place. Read cockpit://guide/widgets. Send {definitions:[source]} and the exact expectedRevision from widgets_list/widget_get. Sources have no format or revision fields. Native admission checks the complete source. This does not compile, publish, assign or activate a panel.",vec![("bundle",object()),("expectedRevision",integer(0,9007199254740990))],&["bundle","expectedRevision"]),
        tool("companion_inspect","Inspect a retained companion panel's typed ports using an exact native resource identity and immutable publication hash.",fields(vec![("resourceId",string(36)),("publicationHash",string(71))],page()),&["resourceId","publicationHash"]),
        tool("profile_prepare_changes","Prepare and compile an ephemeral draft without saving, selecting or activating. Supply either profileId plus expectedRevision and typed edits; a full document plus explicit null/numeric expectedRevision; or name plus expectedRevision:null for a new graph. Local assignments remain separate. Returns draftId, deterministic diff, validation and native compiler diagnostics. Read cockpit://schemas/profile and cockpit://guide/configuration first.",vec![("profileId",string(36)),("expectedRevision",nullable_revision()),("name",string(80)),("document",schema::reference("ProfileDocument")),("edits",json!({"type":"array","maxItems":256,"items":schema::reference("Edit")})),("assignments",json!({"type":"array","maxItems":64,"items":schema::reference("LocalAssignment")}))],&["expectedRevision"]),
        tool("profile_save_prepared","Atomically persist the exact prepared document and local assignments with its captured expectedRevision. A save never applies or reapplies outputs. Drafts expire after 30 minutes and belong to this client.",vec![("draftId",string(36))],&["draftId"]),
        tool("profile_prepared_discard","Discard this client's exact prepared profile draft. This leaves saved profiles and running outputs unchanged. If Save already started, inspect its result before discarding.",vec![("draftId",json!({"type":"string","format":"uuid","minLength":36,"maxLength":36}))],&["draftId"]),
        tool("compilation_inspect","Page diagnostics or compiled trace from a recent native preview. Cached previews never authorize Apply; fresh native admission is mandatory.",fields(vec![("compilationId",string(36)),("section",choice(&["diagnostics","nodes","order","sources","sinks","branches","controllers","visibility"]))],page()),&["compilationId","section"]),
        tool("profile_apply","Explicitly activate one exact saved revision. Requires observed expectedActiveOwner (including explicit null) and fresh native resource admission. operationId also identifies activation progress. Save remains separate.",vec![("id",string(36)),("expectedRevision",revision()),("expectedActiveOwner",owner()),("gameId",game_id())],&["id","expectedRevision","expectedActiveOwner"]),
        tool("activation_status","Inspect exact native activation progress, cancellation capability and outcome without waiting for admission locks.",vec![("activationId",string(36))],&["activationId"]),
        tool("activation_current","Inspect current native activation or automatic switch progress. Null means no retained current operation.",vec![],&[]),
        tool("activation_cancel","Cancel an exact pending native activation. Its epoch fence cannot deactivate a newer applied owner. Cleanup is never cancelled.",vec![("activationId",string(36))],&["activationId"]),
        tool("profile_stop","Explicitly stop and neutralize native profile outputs. Emergency cleanup stays available when preparation fails or another operation is pending.",vec![],&[]),
        tool("profile_recover","Explicitly retry cleanup of retained native ownership/recovery receipts. Does not replay a saved graph or activate outputs.",vec![],&[]),
        tool("profile_input_learn_start","Start a passive capture on the exact current physical resource. Use the returned learnId to inspect or cancel. This never edits a profile or starts outputs.",vec![("resourceId",string(4096)),("generation",json!({"type":"string","maxLength":20,"pattern":"^(0|[1-9][0-9]*)$"})),("capabilityRevision",json!({"type":"string","pattern":"^sha256:[a-f0-9]{64}$"}))],&["resourceId","generation","capabilityRevision"]),
        tool("profile_input_learn_status","Read the exact passive input-learning capture after a profiles.learning update.",vec![("learnId",json!({"type":"string","format":"uuid","minLength":36,"maxLength":36}))],&["learnId"]),
        tool("profile_input_learn_cancel","Cancel the exact passive input-learning capture and withdraw its candidates.",vec![("learnId",json!({"type":"string","format":"uuid","minLength":36,"maxLength":36}))],&["learnId"]),
        tool("profile_retired_recovery_status","Read retained output and provisioning cleanup status without starting recovery.",vec![],&[]),
        tool("profile_retired_recovery_recover","Recover one exact confirmed retained output reference from profile_retired_recovery_status.",vec![("reference",recovery_reference(false))],&["reference"]),
        tool("profile_retired_recovery_acknowledge","Request desktop approval to acknowledge one exact uncertain output record without sending output. Poll operation_status or cancel with operation_cancel using the original operationId.",vec![("reference",recovery_reference(false))],&["reference"]),
        tool("profile_retired_recovery_provision_recover","Start native provisioning recovery for one exact retained reference.",vec![("reference",recovery_reference(true))],&["reference"]),
        tool("profile_retired_recovery_provision_cancel","Cancel the exact native provisioning recovery job.",vec![("jobId",string(36))],&["jobId"]),
        tool("controller_visibility_processes","Page running executables for a physical controller visibility preference.",vec![("sourceId",string(80)),("offset",integer(0,256))],&["sourceId"]),
        tool("controller_visibility_inspect","Inspect native visibility capability and current HidHide rules for the source.",vec![("sourceId",string(80))],&["sourceId"]),
        tool("controller_visibility_save","Save one physical controller's local visibility preference without applying hiding.",vec![("sourceId",string(80)),("intent",visibility_intent())],&["sourceId","intent"]),
        tool("controller_visibility_restore","Restore the exact recorded visibility session or stop its exact active job. This can stop profile output. Supply the observed profile owner or explicit null.",vec![("sourceId",string(80)),("jobId",string(36)),("sessionId",string(36)),("expectedActiveOwner",owner())],&["sourceId","expectedActiveOwner"]),
        tool("controller_visibility_status","Read saved visibility and inspected HidHide evidence for the exact physical controller without changing policy.",vec![("sourceId",string(80))],&["sourceId"]),
        tool("profile_desktop_status","Inspect native keyboard and mouse output readiness, focus/rearm state and recovery diagnostics. This read excludes native application identities and never acquires outputs.",vec![],&[]),
        desktop_preview_catalogue::desktop_preview(),
        tool("profile_debug_controller_status","Read volatile values of a debug controller for the exact applied profile owner.",vec![("owner",owner()),("nodeId",string(80))],&["owner","nodeId"]),
        tool("profile_debug_controller_input","Atomically drive authored debug controls in the exact running profile. Values persist until another update or Stop. Each stream uses strictly increasing canonical decimal sequences; exact retries are harmless. This streaming mutation uses streamId/sequence instead of operationId, with sixteen streams per controller and bounded backpressure.",vec![("owner",owner()),("nodeId",string(80)),("streamId",json!({"type":"string","format":"uuid","minLength":36,"maxLength":36})),("sequence",json!({"type":"string","minLength":1,"maxLength":20,"pattern":"^[1-9][0-9]*$"})),("changes",json!({"type":"array","minItems":1,"maxItems":128,"items":{"type":"object","additionalProperties":false,"properties":{"portId":string(80),"value":{"type":["boolean","integer"]}},"required":["portId","value"]}}))],&["owner","nodeId","streamId","sequence","changes"]),
        tool("applied_ports_inspect","Inspect actual declared-port samples for an exact applied owner. Saved/selected profile state cannot impersonate an applied runtime.",fields(vec![("owner",owner()),("nodeId",string(80))],page()),&["owner"]),
        tool("applied_topology_inspect","Page immutable nodes or edges from an exact native applied owner.",fields(vec![("owner",owner()),("section",choice(&["nodes","edges"]))],page()),&["owner","section"]),
        tool("system_inventory","Read a committed system inventory snapshot. Use refresh:true on the first page for an explicit native inspection, and observedAt to page the captured snapshot.",vec![("offset",integer(0,4096)),("limit",integer(1,32)),("observedAt",integer(1,u64::MAX)),("refresh",json!({"type":"boolean"}))],&[]),
        tool("optional_driver_utility_preview","Review availability and the exact installed vJoy or HidHide configuration utility. Returns the current owner and a fingerprint for approval.",vec![("id",choice(&["vjoy","hidhide"]))],&["id"]),
        tool("optional_dependencies_list","Review the pinned vJoy and HidHide installers and inspect installed driver versions. Returns package fingerprints, driver-state revision and current owner without running setup.",vec![],&[]),
        tool("optional_dependency_install","Request desktop approval to start a tracked installation of the reviewed bundled vJoy or HidHide driver. Windows asks the operator for elevation. Get the job ID from operation_status, then poll optional_dependency_job for the installer outcome.",vec![("id",choice(&["vjoy","hidhide"])),("expectedManifestHash",json!({"type":"string","pattern":"^sha256:[a-f0-9]{64}$"})),("expectedSystemRevision",json!({"type":"string","pattern":"^sha256:[a-f0-9]{64}$"})),("expectedActiveOwner",owner())],&["id","expectedManifestHash","expectedSystemRevision","expectedActiveOwner"]),
        tool("optional_dependency_job","Read a retained optional driver installer job and, after it ends, inspect current installed driver state.",vec![("jobId",json!({"type":"string","format":"uuid","minLength":36,"maxLength":36}))],&["jobId"]),
        tool("optional_driver_utility_open","Request desktop approval to open the reviewed vJoy or HidHide configuration utility. Windows may ask the operator for elevation. Reinspect driver state after making changes in the utility.",vec![("id",choice(&["vjoy","hidhide"])),("expectedUtilityHash",json!({"type":"string","pattern":"^sha256:[a-f0-9]{64}$"})),("expectedActiveOwner",owner())],&["id","expectedUtilityHash","expectedActiveOwner"]),
        tool("gateways_list","Discover supported gateway identities and ports without opening endpoints. Use the exact gatewayId for every subsequent operation.",page(),&[]),
        tool("gateway_inspect","Read one connected/discovered gateway state and typed module capabilities.",vec![("gatewayId",string(100))],&["gatewayId"]),
        tool("debug_devices_get","Read advertised presets, simulated devices, and available module samples from one connected Pico debug gateway.",vec![("gatewayId",string(100))],&["gatewayId"]),
        tool("debug_device_change","Make one typed change to a Pico debug device. Use its current boot and exact owner from profile_status. Raw input claims a five-second lease. Use keepalive with a new operationId to hold inputs longer, or neutral to reset and release. Wait for each input result before sending the next.",vec![("gatewayId",string(100)),("expectedActiveOwner",owner()),("change",super::debug_device::change_schema())],&["gatewayId","expectedActiveOwner","change"]),
        tool("gateway_session","Connect or disconnect an exact observed gateway through shared native profile admission. Independent setup cannot take over an applied profile.",vec![("gatewayId",string(100)),("action",choice(&["connect","disconnect"])),("expectedActiveOwner",owner())],&["gatewayId","action","expectedActiveOwner"]),
        tool("gateway_config_read","Read the complete native module configuration and its current boot/route state before opening a setup session.",vec![("gatewayId",string(100)),("moduleId",string(80))],&["gatewayId","moduleId"]),
        tool("gateway_config_change","Perform a typed CAN module setup action through the native claim and route. Reset and discard request desktop approval for the current draft. Poll or cancel using the original operationId. Apply requires a complete config.",vec![("gatewayId",string(100)),("moduleId",string(80)),("action",choice(&["claim","release","apply","apply_save","save","discard","reset"])),("config",schema::runtime_config()),("expectedActiveOwner",owner())],&["gatewayId","moduleId","action","expectedActiveOwner"]),
        tool("usb_modules_list","List bounded direct USB module identities, connection state and admissibility without changing setup ownership.",vec![("offset",integer(0,128)),("limit",integer(1,32))],&[]),
        tool("usb_module_inspect","Inspect one exact native USB module key and its current route token.",vec![("key",string(256))],&["key"]),
        tool("usb_module_session","Connect/disconnect a currently observed direct USB endpoint. Connect requires its discovered port and key; native admission checks exact profile ownership.",vec![("key",string(256)),("port",string(256)),("action",choice(&["connect","disconnect"])),("expectedActiveOwner",owner())],&["key","action","expectedActiveOwner"]),
        tool("usb_module_config_read","Read configuration using an exact current native USB route token.",vec![("key",string(256)),("route",object())],&["key","route"]),
        tool("usb_module_config_change","Perform a typed direct USB module setup action with its exact native route, client claim and profile owner. Reset and discard request desktop approval for the current draft. Poll or cancel using the original operationId.",vec![("key",string(256)),("route",object()),("action",choice(&["claim","release","apply","apply_save","save","discard","reset"])),("config",schema::runtime_config()),("expectedActiveOwner",owner())],&["key","route","action","expectedActiveOwner"]),
        tool("device_config_prepare","Read one exact gateway/USB module configuration, validate a complete candidate with the native config encoder, and return a deterministic reviewable diff. Performs no claim, apply or save. Gateway selectors are gatewayId+moduleId; USB selectors are key+current route. The resulting baseline is review context; explicit setup rechecks native ownership, boot and route, and firmware semantic acceptance remains an Apply result.",vec![("transport",choice(&["gateway","usb"])),("gatewayId",string(100)),("moduleId",string(80)),("key",string(256)),("route",object()),("config",schema::runtime_config())],&["transport","config"]),
        tool("local_settings_get","Read revisioned machine-local game-provider, desktop or automatic-selection preferences. Path-bearing provider preferences never enter a portable profile.",vec![("scope",scope()),("gameId",game_id())],&["scope"]),
        tool("local_settings_save","Save typed machine-local preferences with the exact settings revision and observed active owner. Desktop output settings require desktop approval. Poll or cancel using the original operationId. Read the workflow resource for each settings scope.",vec![("scope",scope()),("gameId",game_id()),("expectedSettingsRevision",string(128)),("expectedActiveOwner",owner()),("settings",object())],&["scope","expectedSettingsRevision","expectedActiveOwner","settings"]),
    ];
    tools.extend(companion::catalogue());
    tools.extend(activity_catalogue());
    tools.extend(hid_catalogue::catalogue());
    tools.extend(vjoy_debug_catalogue::catalogue());
    tools.extend(super::designer_compiler::catalogue());
    tools.extend(super::designer_editor::catalogue());
    tools.extend(super::profile_editor::catalogue());
    tools.extend(super::designer_try::catalogue());
    tools.extend(super::hid_query::catalogue());
    for tool in &mut tools {
        let policy = tool["name"].as_str().and_then(super::effects::policy);
        tool["_meta"] = json!({"opensimgear.org/effect":policy});
    }
    tools
}

fn activity_catalogue() -> Vec<Value> {
    let strings = || json!({"type":"array","maxItems":64,"uniqueItems":true,"items":string(96)});
    vec![
        tool("activity_list","Search and page the retained native activity log. Filters combine search, category, level, event type, entity and UTC millisecond range; newest events come first. Reuse returned throughId for stable paging while capture continues. Use committedOnly after an activity.log notification to read without flushing the writer.",vec![("committedOnly",json!({"type":"boolean"})),("search",json!({"type":"string","maxLength":500})),("categories",strings()),("levels",strings()),("eventTypes",strings()),("entityId",string(256)),("since",integer(0,9007199254740991)),("until",integer(0,9007199254740991)),("throughId",integer(1,9007199254740991)),("offset",integer(0,1000000)),("limit",integer(1,200))],&[]),
        tool("activity_clear","Request desktop approval to clear currently retained native activity events. Newer events are preserved.",vec![],&[]),
        tool("activity_settings_get","Read native activity retention settings.",vec![],&[]),
        tool("activity_settings_save","Save Activity retention in days. Shortening the period requires desktop approval because expired events are removed.",vec![("retentionDays",integer(1,3650))],&["retentionDays"]),
    ]
}

pub fn is_streaming(name:&str)->bool {matches!(name,"profile_debug_controller_input"|"workspace_client_renew"|"controller_hid_replay_upload_chunk"|"designer_compile_upload_chunk"|"designer_editor_upload_chunk"|"operation_cancel"|"assistant_turn_stop"|"assistant_conversation_clear")}

pub fn is_mutation(name: &str) -> bool {
    if matches!(name,"controller_vjoy_debug_open"|"controller_vjoy_debug_close"|"controller_vjoy_debug_record_start"|"controller_vjoy_debug_record_stop") { return true; }
    if matches!(name,"controller_hid_open"|"controller_hid_get"|"controller_hid_close"|"controller_hid_record_start"|"controller_hid_record_stop"|"controller_hid_record_discard"|
        "controller_hid_replay_upload_start"|"controller_hid_replay_upload_cancel"|"controller_hid_replay_upload_finish"|"controller_hid_replay_close") { return true; }
    if is_streaming(name) { return true; }
    matches!(name,"activity_clear"|"activity_settings_save") || super::companion_controls::mutation(name)
        || matches!(
            name,
            "assistant_turn_start"
                | "storage_create"
                | "controller_update"
                | "controller_reassign"
                | "controller_forget"
                | "gateway_module_forget"
                | "device_action_invoke"
                | "gateway_controller_change"
                | "gateway_layout_apply"
                | "storage_cancel_create"
                | "storage_remove"
                | "storage_restore"
                | "storage_restart"
                | "profile_create"
                | "ui_preferences_save"
                | "device_history_remove"
                | "gateway_history_remove"
                | "devices_cleanup_apply"
                | "widget_save"
                | "mcp_settings_update"
                | "desktop_autostart_set"
                | "assistant_ollama_probe"
                | "assistant_api_connection_probe"
                | "assistant_api_connection_remove"
                | "assistant_api_connection_enroll"
                | "assistant_api_connection_probe_draft"
                | "assistant_provider_select"
                | "assistant_ollama_settings_save"
                | "mcp_credential_create"
                | "mcp_credential_rotate"
                | "mcp_credential_revoke"
                | "companion_listener_save"
                | "designer_workspace_begin"
                | "designer_workspace_chunk"
                | "designer_workspace_commit"
                | "designer_workspace_abort"
                | "designer_compile_upload_begin"
                | "designer_compile_start"
                | "designer_compile_cancel"
                | "designer_try_begin"
                | "designer_try_step"
                | "designer_try_end"
                | "designer_editor_attach"
                | "designer_editor_open"
                | "designer_editor_release"
                | "designer_editor_edit"
                | "designer_editor_discard"
                | "designer_editor_prepare_save"
                | "designer_editor_save"
                | "designer_editor_upload_begin"
                | "profile_duplicate"
                | "profile_rename"
                | "profile_reset"
                | "optional_driver_utility_open"
                | "optional_dependency_install"
                | "profile_select"
                | "profile_delete"
                | "profile_import"
                | "profile_virtual_slot_set"
                | "profile_save_prepared"
                | "profile_prepared_discard"
                | "profile_editor_attach"
                | "profile_editor_begin"
                | "profile_editor_release"
                | "profile_editor_change"
                | "profile_editor_history"
                | "profile_editor_discard"
                | "profile_editor_save"
                | "profile_apply"
                | "game_launch"
                | "activation_cancel"
                | "profile_stop"
                | "profile_recover"
                | "profile_input_learn_start"
                | "profile_input_learn_cancel"
                | "profile_retired_recovery_recover"
                | "profile_retired_recovery_acknowledge"
                | "profile_retired_recovery_provision_recover"
                | "profile_retired_recovery_provision_cancel"
                | "controller_visibility_save"
                | "controller_visibility_restore"
                | "game_discovery_apply"
                | "game_discovery_start"
                | "game_background_save"
                | "game_save"
                | "game_rescan"
                | "game_add"
                | "game_tag_definitions_save"
                | "game_tags_save"
                | "game_remove"
                | "game_installation_select"
                | "game_process_monitor_enable"
                | "game_process_monitor_cancel"
                | "game_integration_check"
                | "game_integration_setup"
                | "game_integration_cancel"
                | "game_integration_remove"
                | "game_integration_recover"
                | "gateway_session"
                | "debug_device_change"
                | "gateway_config_change"
                | "usb_module_session"
                | "usb_module_config_change"
                | "local_settings_save"
                | "game_aircraft_resource"
        )
}

pub fn result_schema() -> Value {
    json!({"type":"object","additionalProperties":false,"properties":{"ok":{"type":"boolean"},"data":{},"operationId":{"type":"string"},"error":{"type":"object","additionalProperties":false,"properties":{"code":{"type":"string"},"message":{"type":"string"},"retryable":{"type":"boolean"},"guidance":{"type":"string"}},"required":["code","message","retryable","guidance"]}},"required":["ok"]})
}
pub fn resources() -> Vec<Value> {
    [
        ("cockpit://guide/configuration","Cockpit configuration workflow","Saved, prepared and applied state; tool sequencing; revision and ownership rules."),
        ("cockpit://schemas/profile","Portable profile contract","Canonical empty profile and typed edits; the native parser rejects unknown nested fields."),
        ("cockpit://schemas/local-assignment","Local assignment contract","Exact native source and port pins, stored separately from portable graphs."),
        ("cockpit://schemas/task-results","Task result contract","Structured success/error results and retry/reconciliation semantics."),
        ("cockpit://status","Current Cockpit profile status","Live selected/saved/applied native status, owner and recovery state."),
        ("cockpit://guide/widgets","Portable widget creation","Shared widget library, source format, immutable revisions, examples and save workflow."),
    ].into_iter().map(|(uri,name,description)|json!({"uri":uri,"name":name,"description":description,"mimeType":"application/json"})).collect()
}
pub fn workflow() -> Value {
    json!({"schemaVersion":1,"workflow":["Inspect profile_status, profiles_list, resources_list and the exact resource ports. Read installed game/provider and retained companion metadata as needed.","Read profile_get for an existing document, local assignments and saved revision. Never confuse selection or a saved draft with the applied snapshot.","Call profile_prepare_changes with explicit expectedRevision and full document or typed edits. It compiles a bounded ephemeral draft and returns a deterministic diff without writing or activating.","Read compilation_inspect diagnostics and repair blocking authoring mistakes. Hardware/offline readiness remains visible in the native report.","Call profile_save_prepared with draftId and a fresh operationId. One atomic native transaction persists the graph and local assignments without reapplying the running revision.","Activation is a separate explicit profile_apply with saved revision and exact observed expectedActiveOwner or null. Poll activation_status using its operationId; cancellation only revokes that activation.","Use profile_stop for emergency cleanup and profile_recover for retained native recovery. Neither operation replays a graph."],"retry":{"identity":"Canonical operationId UUID plus authenticated client identity.","sameArguments":"Replay returns the retained result or pending status without executing again.","changedArguments":"An operation_conflict is returned; use a fresh identity for a changed request.","retention":"128 ordinary operation receipts per client for 16 external clients. The urgent quota retains 16 receipts per requester for up to 64 external clients. The active assistant run has both per-requester quotas. A running server retains receipt identities without eviction to admit new writes.","restart":"Protected operation summaries survive restart. Ordinary operation results and prepared drafts are process-local. Reconcile native state before issuing a new operation identity."},"drafts":{"lifetimeMinutes":30,"maximum":16,"memoryBudgetBytes":MAX_DRAFT_BYTES},"localSettings":{"game-provider":{"selector":"gameId required","settings":"{connection, userFolder?, aircraftModule?}; game-specific native strict validation and current provider setup revision apply."},"desktop":{"settings":"{enabled:boolean, scope:{kind:'application'|'desktop-wide'}}; native captured application identities cannot be invented."},"selection-mode":{"settings":"{mode:'manual'|'automatic'}"},"game-rule":{"selector":"gameId required","settings":"{profileId,priority,enabled} or {remove:true}"},"game-preference":{"selector":"gameId required","settings":"{profileId} or {remove:true}"}},"bounds":{"requestBytes":MAX_REQUEST,"replyBytes":MAX_REPLY,"pageLimit":64},"security":"Loopback authenticated clients only. Reads never acquire outputs. Writes require server enablement and shared native ownership/admission. Discover typed companion publication, designer and firmware operations in tools/list. Each retains its native target, revision and job guards. Game launch requires a trusted desktop decision for the observed profile choices and active owner. Review advertised CAN and USB actions with device_actions_list and device_actions_state. device_action_invoke requires desktop approval and exact route and catalogue evidence."})
}
pub fn profile_schema() -> Value {
    let examples = schema::examples();
    json!({"schemaVersion":osg_profiles::PROFILE_SCHEMA_VERSION,"maximumDocumentBytes":osg_profiles::MAX_PROFILE_BYTES,"contract":"ProfileDocument uses camelCase fields and deny_unknown_fields recursively. jsonSchema defines complete native wire shapes, including tagged processing operations, signal contracts, desktop actions and all typed edits. Native parse_draft and compiler remain authoritative for graph identities, contracts, quantity semantics and cross-field bounds. Portable documents contain no machine-local source pins, executable paths, process identities, claims or output owners.","jsonSchema":schema::document(),"emptyExample":osg_profiles::default_document(),"typedEdits":[
        {"kind":"set_name","name":"New profile name"},{"kind":"set_eligibility","eligibility":{"gameIds":["dcs"]}},
        {"kind":"upsert_resource","resource":examples["resource"]},{"kind":"remove_resource","id":"button-source"},
        {"kind":"upsert_binding","binding":examples["binding"]},{"kind":"remove_binding","id":"button-to-not"},
        {"kind":"upsert_processing_node","node":examples["processingNode"]},{"kind":"remove_processing_node","id":"invert-button"},
        {"kind":"replace_virtual_outputs","outputs":[examples["virtualOutput"]]},{"kind":"replace_desktop_outputs","outputs":[examples["desktopOutput"]]},
        {"kind":"replace_visibility","visibility":[examples["visibility"]]},{"kind":"replace_overrides","overrides":[examples["override"]]},
        {"kind":"replace_companion_assignments","assignments":[examples["companionAssignment"]]},{"kind":"replace_vehicle_tabs","tabs":[examples["vehicleTab"]]},
        {"kind":"replace_editor","editor":osg_profiles::default_document().editor}
    ],"authoring":"Copy exact typed port contracts from resource_inspect. Examples demonstrate shapes; native capability IDs and hashes must come from discovery. Removing a node leaves bindings visible for explicit repair and compiler diagnostics."})
}
pub fn assignment_schema() -> Value {
    json!({"schemaVersion":1,"contract":"LocalAssignment is stored beside a portable profile. Its native parser rejects unknown fields and validates exact graph/port membership.","example":[{"resourceId":"logical-profile-resource","sourceId":"native-resource-uuid","ports":[{"profilePortId":"logical-port","observedPortId":"exact-native-port-id","expectedContractHash":"sha256:exact-native-contract-hash"}]}],"bounds":{"assignments":64,"totalPorts":1024},"guidance":"Read resource_inspect and use its resource.id, descriptor.id and contractHash. A retained offline descriptor is authoring metadata; Apply recaptures native availability and ownership."})
}

/// Small validator for our explicit schemas. Native serde/graph parsers remain
/// authoritative for nested domain documents and opaque native route tokens.
pub(super) fn validate(schema: &Value, value: &Value, path: &str) -> Result<(), String> {
    validate_at(schema, schema, value, path, 0)
}
fn validate_at(
    root: &Value,
    schema: &Value,
    value: &Value,
    path: &str,
    depth: usize,
) -> Result<(), String> {
    if depth > 64 {
        return Err(format!("{path} exceeds its nested schema budget."));
    }
    if let Some(reference) = schema["$ref"].as_str() {
        let key = reference
            .strip_prefix("#/$defs/")
            .ok_or("Invalid internal schema reference.")?;
        let target = root["$defs"]
            .get(key)
            .ok_or("Missing internal schema definition.")?;
        return validate_at(root, target, value, path, depth + 1);
    }
    for keyword in ["oneOf", "anyOf"] {
        if let Some(variants) = schema[keyword].as_array() {
            let matches = variants
                .iter()
                .filter(|variant| validate_at(root, variant, value, path, depth + 1).is_ok())
                .count();
            if matches == 0 || keyword == "oneOf" && matches != 1 {
                return Err(format!("{path} does not match a supported typed schema variant. Inspect the advertised $defs and exact discriminator/required fields."));
            }
        }
    }
    if let Some(expected) = schema.get("const") {
        if expected != value {
            return Err(format!("{path} must equal {expected}."));
        }
    }
    let types = schema
        .get("type")
        .map(|ty| ty.as_array().cloned().unwrap_or_else(|| vec![ty.clone()]))
        .unwrap_or_default();
    if !types.is_empty()
        && !types.iter().any(|ty| match ty.as_str() {
            Some("object") => value.is_object(),
            Some("array") => value.is_array(),
            Some("string") => value.is_string(),
            Some("integer") => value.as_u64().is_some() || value.as_i64().is_some(),
            Some("number") => value.is_number(),
            Some("boolean") => value.is_boolean(),
            Some("null") => value.is_null(),
            _ => false,
        })
    {
        return Err(format!("{path} has an invalid type."));
    }
    if let Some(options) = schema["enum"].as_array() {
        if !options.contains(value) {
            return Err(format!("{path} must be one of the advertised values."));
        }
    }
    if let Some(text) = value.as_str() {
        let length = text.chars().count() as u64;
        if schema["minLength"].as_u64().is_some_and(|min| length < min)
            || schema["maxLength"].as_u64().is_some_and(|max| length > max)
            || schema.get("pattern").is_some() && text.chars().any(char::is_control)
        {
            return Err(format!("{path} must be bounded printable text."));
        }
        if schema["format"] == "game-id" && !osg_profiles::activation::valid_game_id(text) {
            return Err(format!("{path} must be a valid game identity."));
        }
    }
    if value.is_number() {
        let number = value.as_f64().unwrap_or(f64::NAN);
        if schema["minimum"].as_f64().is_some_and(|min| number < min)
            || schema["maximum"].as_f64().is_some_and(|max| number > max)
        {
            return Err(format!("{path} exceeds its numeric bounds."));
        }
    }
    if let Some(items) = value.as_array() {
        if schema["maxItems"]
            .as_u64()
            .is_some_and(|max| items.len() as u64 > max)
            || schema["minItems"]
                .as_u64()
                .is_some_and(|min| (items.len() as u64) < min)
        {
            return Err(format!("{path} exceeds its item budget."));
        }
        if schema["uniqueItems"] == true {
            for (index, item) in items.iter().enumerate() {
                if items[..index].contains(item) {
                    return Err(format!("{path} must not contain duplicate items."));
                }
            }
        }
        for (index, item) in items.iter().enumerate() {
            let prefix = schema["prefixItems"]
                .as_array()
                .and_then(|prefix| prefix.get(index));
            if let Some(item_schema) = prefix.or_else(|| schema.get("items")) {
                if item_schema == false {
                    return Err(format!("{path}[{index}] is not a declared tuple element."));
                }
                validate_at(
                    root,
                    item_schema,
                    item,
                    &format!("{path}[{index}]"),
                    depth + 1,
                )?;
            }
        }
    }
    if let Some(object) = value.as_object() {
        if schema["maxProperties"].as_u64().is_some_and(|max| object.len() as u64 > max)
            || schema["minProperties"].as_u64().is_some_and(|min| (object.len() as u64) < min)
        {
            return Err(format!("{path} exceeds its property budget."));
        }
        let properties = schema["properties"].as_object();
        if let Some(key_schema) = schema.get("propertyNames") {
            for key in object.keys() {
                validate_at(root, key_schema, &json!(key), &format!("{path} key"), depth + 1)?;
            }
        }
        if schema["additionalProperties"] == false {
            if let Some(key) = object
                .keys()
                .find(|key| properties.is_none_or(|props| !props.contains_key(*key)))
            {
                return Err(format!("Unknown {path}.{key} field."));
            }
        }
        if let Some(required) = schema["required"].as_array() {
            for key in required.iter().filter_map(Value::as_str) {
                if !object.contains_key(key) {
                    return Err(format!("{path}.{key} is required."));
                }
            }
        }
        for (key, value) in object {
            if let Some(schema) = properties.and_then(|props| props.get(key)) {
                validate_at(root, schema, value, &format!("{path}.{key}"), depth + 1)?;
            } else if schema["additionalProperties"].is_object() {
                validate_at(
                    root,
                    &schema["additionalProperties"],
                    value,
                    &format!("{path}.{key}"),
                    depth + 1,
                )?;
            }
        }
    }
    Ok(())
}
