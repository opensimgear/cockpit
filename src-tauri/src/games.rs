//! Current installation/provider metadata. Retired game data is never opened.
//! Unified ProfileSession is the only graph/runtime authoring and launch path.
use crate::game_discovery::Platform;
#[cfg(test)]
use std::fs;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
type CleanupIo = Arc<dyn Fn(Value) -> Value + Send + Sync>;
fn known(value: &Value, keys: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|object| object.keys().all(|key| keys.contains(&key.as_str())))
}
fn game_id(value:&Value)->Result<&str,String>{value.as_str().filter(|id|crate::game_installations::valid_game_id(id)).ok_or_else(||"Choose a discovered game.".into())}

/// Explicit paths prevent installation metadata from loading an old profile
/// library; current provider settings have their own SQLite owner.
pub(crate) struct Paths {
    pub installations: PathBuf,
    pub provider_setup: PathBuf,
    #[cfg(test)]
    pub recovery: PathBuf,
}
impl Paths {
    pub(crate) fn in_directory(root: &Path) -> Self {
        Self {
            installations: root.join("game-library.json"),
            provider_setup: root.join("games.integration-setup.json"),
            #[cfg(test)]
            recovery: root.join("games.recovery.json"),
        }
    }
}
struct Settings {
    saved: crate::game_installations::Settings,
    metadata_error: Option<String>,
    catalogue: Vec<Value>,
    error: Option<String>,
    added_game_id: Option<String>,
}
struct Inner {
    changes: Arc<crate::game_read_models::signals::Signal>,
    platform: Arc<dyn Platform>,
    installations: crate::game_installations::Store,
    setup: crate::game_integration_setup::GameIntegrationSetup,
    contexts: Mutex<crate::game_context::Broker>,
    vehicles: Mutex<crate::game_vehicles::Tracker>,
    dcs_vehicle_catalogues: Mutex<std::collections::BTreeSet<String>>,
    context_process_inventory: Mutex<Option<Arc<context_runtime::process_cache::Snapshot>>>,
    background_processes: Mutex<Option<activation_runtime::BackgroundScan>>,
    #[cfg(windows)]
    process_preferences: Option<crate::persistence::ui::Preferences>,
    activation: crate::game_activation::Observer,
    settings: Mutex<Settings>,
    discovery:Mutex<discovery_review::Review>,
    online_artwork: bool,
    artwork_owner: Option<crate::game_artwork::steam_online::Owner>,
    artwork_error: Mutex<Option<String>>,
    prepared_sources: prepared_sources::Source,
    #[cfg(test)]
    artwork_prepare_hook: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    #[cfg(test)]
    metadata_commit_pause: Mutex<Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
    closed: AtomicBool,
}
pub(crate) struct GamesRuntime {
    inner: Arc<Inner>,
    admission: Mutex<()>,
    observer: Mutex<Option<JoinHandle<()>>>,
    discovery_worker:Mutex<Option<JoinHandle<()>>>,
    activation_observer: Mutex<Option<JoinHandle<()>>>,
    prepared_sources_worker: Mutex<Option<JoinHandle<()>>>,
}
#[path = "games/integration_removal.rs"]
mod integration_removal;
pub(crate) use integration_removal::{IntegrationRemovalAdmission, IntegrationRemovalPlan, IntegrationRemovalRecheck};
#[path = "game_activation_runtime.rs"]
mod activation_runtime;
#[path = "games/context_sdk_watch.rs"]
mod context_sdk_watch;
#[path = "games/context_assetto_watch.rs"]
mod context_assetto_watch;
#[path = "games/context_dcs_watch.rs"]
mod context_dcs_watch;
#[path = "games/context_vehicle_catalogues.rs"]
mod context_vehicle_catalogues;
#[path = "game_context_runtime.rs"]
mod context_runtime;
#[path = "game_dcs_catalogues.rs"]
mod dcs_catalogues;
#[path = "profile_game_launch.rs"]
pub(crate) mod launch;
#[path = "game_metadata_api.rs"]
mod metadata_api;
#[path="games/metadata_read.rs"]
mod metadata_read;
mod process_monitor;
pub(crate) use process_monitor::ProcessMonitorTarget;
mod prepared_sources;
pub(crate) use prepared_sources::watch::Watch as ExactFileWatch;
mod read_model;
#[path = "games/artwork_options.rs"]
mod artwork_options;
#[path="activity/games.rs"]
mod activity_capture;
#[path="games/review/mod.rs"]
mod discovery_review;
pub(crate) use metadata_api::PreparedMetadata;
#[path = "game_telemetry_api.rs"]
mod telemetry_api;
pub(crate) use context_runtime::PreparedGame;

impl GamesRuntime {
    #[cfg(test)]
    pub(crate) fn set_artwork_prepare_hook(&self, hook: Option<Arc<dyn Fn() + Send + Sync>>) {
        *self.inner.artwork_prepare_hook.lock().unwrap_or_else(|p| p.into_inner()) = hook;
    }
    #[cfg(test)]
    pub(crate) fn committed_metadata_for_test(&self) -> Value {
        let settings = self.inner.settings.lock().unwrap_or_else(|p| p.into_inner());
        json!({"saved":settings.saved,"catalogue":settings.catalogue,
            "metadataError":settings.metadata_error,"error":settings.error,
            "addedGameId":settings.added_game_id})
    }
    pub(crate) fn local_provider_settings(&self, id: &str) -> (Value, String) {
        let key=self.inner.settings.lock().unwrap_or_else(|p|p.into_inner()).catalogue.iter().find(|game|game["id"]==id)
            .and_then(|game|game["integrationKey"].as_str()).unwrap_or(id).to_owned();
        self.inner.setup.provider_preferences_snapshot(&key)
    }
    pub(crate) fn new(panel:CleanupIo,paths:Paths,platform:Arc<dyn Platform>,preferences:crate::persistence::ui::Preferences)->Self {
        let _ = preferences.read("game-process-events");
        Self::construct(panel,paths,platform,true,Some(preferences))
    }
    fn construct(_panel: CleanupIo, paths: Paths, platform: Arc<dyn Platform>,auto_discovery:bool,
        #[cfg_attr(not(windows), allow(unused_variables))] process_preferences:Option<crate::persistence::ui::Preferences>) -> Self {
        let changes=Arc::new(crate::game_read_models::signals::Signal::default());
        let mut vehicles = crate::game_vehicles::Tracker::new(
            paths.installations.with_file_name("game-vehicles-v1.json"),
        );
        vehicles.watch_changes(changes.clone());
        crate::xplane::permissions::watch_changes(changes.clone());
        let installations = crate::game_installations::Store::new(paths.installations);
        let (saved, metadata_error) = match installations.load() {
            Ok(saved) => (saved.unwrap_or_default(), None),
            Err(error) => (Default::default(), Some(error)),
        };
        let first_start=auto_discovery && !saved.discovery_initialized && platform.integration_setup_supported();
        let error=metadata_error.clone();
        let catalogue = crate::game_discovery::merged_catalogue(platform.as_ref(), &saved);
        let (artwork_owner, artwork_error) = if auto_discovery {
            match crate::game_artwork::steam_online::Owner::new(installations.root()) {
                Ok(owner) => (Some(owner), None),
                Err(error) => (None, Some(error)),
            }
        } else { (None, None) };
        if let Some(owner)=&artwork_owner {owner.watch_changes(changes.clone());}
        let setup=crate::game_integration_setup::GameIntegrationSetup::new(paths.provider_setup,platform.integration_setup_supported());
        setup.watch_changes(changes.clone());
        let activation=crate::game_activation::Observer::default();activation.watch_changes(changes.clone());
        let runtime = Self {
            inner: Arc::new(Inner {
                changes:changes.clone(),
                online_artwork: auto_discovery,
                artwork_owner, artwork_error: Mutex::new(artwork_error),
                prepared_sources: Default::default(),
                #[cfg(test)]
                artwork_prepare_hook: Mutex::new(None),
                #[cfg(test)]
                metadata_commit_pause: Mutex::new(None),
                setup,
                platform,
                installations,
                contexts: Mutex::new({let mut value=crate::game_context::Broker::default();value.watch_changes(changes.clone());value}),
                vehicles: Mutex::new(vehicles),
                dcs_vehicle_catalogues: Mutex::new(Default::default()),
                context_process_inventory: Mutex::new(None),
                background_processes: Mutex::new(None),
                #[cfg(windows)]
                process_preferences,
                activation,
                settings: Mutex::new(Settings {
                    saved,
                    metadata_error,
                    catalogue,
                    error,
                    added_game_id: None,
                }),
                discovery:Mutex::new(discovery_review::Review::with_changes(changes)),
                closed: AtomicBool::new(false),
            }),
            admission: Mutex::new(()),
            observer: Mutex::new(None),
            discovery_worker:Mutex::new(None),
            activation_observer: Mutex::new(None),
            prepared_sources_worker: Mutex::new(None),
        };
        runtime.start_prepared_sources();
        runtime.start_context_observer();
        runtime.start_activation_observer();
        if first_start {let _=discovery_review::start(&runtime,&json!({"command":"game_discovery_start"}));}
        runtime.inner.prepare_online_artwork();
        runtime
    }
    pub(crate) fn telemetry_deadline(&self, now: Instant) -> Option<Instant> {
        let captures = self.inner.vehicles.lock().unwrap_or_else(|p| p.into_inner()).telemetry_deadlines();
        let mut earliest = None;
        for (observed, capture) in captures {
            earliest = earliest.into_iter().chain(capture.next_deadline(observed, now)).min();
        }
        earliest
    }
    pub(crate) fn resource_catalogue(&self) -> Vec<Value> {
        let catalogue = self
            .inner
            .settings
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .catalogue
            .clone();
        self.decorate_resource_catalogue(catalogue)
    }
    pub(crate) fn authoritative_resource_catalogue(&self) -> Result<Vec<Value>, String> {
        let catalogue = {
            let settings = self.inner.settings.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(error) = &settings.metadata_error {
                return Err(error.clone());
            }
            settings.catalogue.clone()
        };
        Ok(self.decorate_resource_catalogue(catalogue))
    }
    fn decorate_resource_catalogue(&self, mut catalogue: Vec<Value>) -> Vec<Value> {
        self.decorate_resource_fields(&mut catalogue,false);
        self.inner.prepared_sources.snapshot().decorate(&mut catalogue);
        catalogue
    }
    fn decorate_resource_fields(&self, catalogue:&mut [Value],summary:bool) {
        if summary {self.inner.setup.decorate_summary(catalogue);} else {self.inner.setup.decorate(catalogue);}
        for game in catalogue.iter_mut().filter(|game| game["provider"].is_string()) {
            if let Some(integration) = crate::game_discovery::integration_binding(game)
                .filter(|integration| crate::xplane::permissions::supports(integration)) {
                game["processMonitor"] = crate::xplane::permissions::status(integration);
            }
        }
        self.decorate_game_contexts(catalogue);
        {
            let vehicles = self
                .inner
                .vehicles
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            for game in catalogue.iter_mut() {
                if !game["provider"].is_string() {
                    continue;
                }
                if summary {vehicles.decorate_summary(game);} else {vehicles.decorate(game);}
            }
        }
        for game in catalogue.iter_mut().filter(|game| game["provider"].is_string()) {
            self.inner.setup.decorate_installed_cars(game);
            if summary {
                if let Some(values)=game["vehicleSupport"].get("vehicles").and_then(Value::as_array) {
                    let count=values.len();game["vehicleSupport"]["vehicleCount"]=json!(count);
                    game["vehicleSupport"].as_object_mut().map(|object|object.remove("vehicles"));
                }
            }
        }
        for game in catalogue.iter_mut() {
            game["profileContext"] = self
                .inner
                .activation
                .view_for(game);
        }
    }
    pub(crate) fn current_vehicle_id(&self, game_id: &str) -> Option<String> {
        self.inner
            .vehicles
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .current(game_id)
            .and_then(|vehicle| vehicle["id"].as_str().map(str::to_owned))
    }
    #[cfg(test)]
    pub(crate) fn set_test_vehicle(&self, game_id: &str, vehicle_id: Option<&str>) {
        self.inner
            .vehicles
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .set_test_vehicle(game_id, vehicle_id);
    }
    pub(crate) fn status(&self) -> Value {
        // Keep the revision and catalogue attached to one committed settings
        // snapshot so destructive clients can approve against what they saw.
        let (catalogue, library_revision, tags, added_game_id, metadata_error) = {
            let settings = self.inner.settings.lock().unwrap_or_else(|p| p.into_inner());
            (
                settings.catalogue.clone(),
                settings.saved.revision,
                settings.saved.tags.clone(),
                settings.added_game_id.clone(),
                settings.error.clone(),
            )
        };
        let catalogue = self.decorate_resource_catalogue(catalogue);
        // UI reads consume the background observer cache; they cannot provide a
        // second process observation or manufacture a live provider identity.
        let observed = self.inner.activation.snapshot();
        let detected=observed.as_ref().map(|items|items.iter().map(|item|{
            let game=catalogue.iter().find(|game|game["id"]==item.identity.game_id);
            json!({"gameId":item.identity.game_id,"name":game.map(|game|game["name"].clone()).unwrap_or_else(||json!(item.identity.game_id))})
        }).collect::<Vec<_>>()).unwrap_or_default();
        let errors = catalogue
            .iter()
            .filter_map(|game| {
                let context = &game["profileContext"];
                (context["status"] == "unavailable").then(|| {
                    context["message"]
                        .as_str()
                        .unwrap_or("Native process observation is unavailable.")
                        .to_owned()
                })
            })
            .collect::<Vec<_>>();
        let mut state=json!({"catalogue":catalogue,"libraryRevision":library_revision,"detectedGames":detected,"detectionErrors":errors,"tags":tags,"discovery":self.inner.discovery.lock().unwrap_or_else(|p|p.into_inner()).clone(),"addedGameId":added_game_id,"error":metadata_error});
        if self.inner.online_artwork && !self.inner.closed.load(Ordering::Acquire) {
            crate::game_artwork::steam_online::decorate(self.inner.installations.root(), &mut state);
        }
        if let Some(error) = self.inner.artwork_error.lock().unwrap_or_else(|p|p.into_inner()).as_ref() {
            state["artworkError"] = json!(error);
        }
        if let Some(error) = self.inner.prepared_sources.error() { state["artworkError"] = json!(error); }
        state
    }
    pub(crate) fn recovery_pending(&self)->bool{self.inner.setup.pending()}
    pub(crate) fn active(&self)->bool{self.inner.setup.busy()}
    pub(crate) fn guard_profile_takeover(&self)->Result<(),String>{
        if self.inner.closed.load(Ordering::Acquire){Err("The game metadata runtime has closed.".into())}else{Ok(())}
    }
    pub(crate) fn guard_request(&self,_request:&Value)->Result<(),String>{self.guard_profile_takeover()}
    pub(crate) fn request(&self,request:&Value)->Result<(),String> {
        let command=request["command"].as_str().ok_or("Choose a game operation.")?;
        if self.inner.closed.load(Ordering::Acquire){return Err("The game runtime has closed.".into());}
        if command=="game_discovery_start" {return discovery_review::start(self,request);}
        if matches!(command,"game_discovery_apply"|"game_save"|"game_rescan"|"game_remove"|"game_installation_select"|"game_tag_definitions_save"|"game_tags_save"|"game_background_save") {return self.metadata_request(request);}
        if command=="game_get_state" {
            if !known(request,&["command","clientId"]) {return Err("Unknown game status field.".into());}return Ok(());
        }
        if matches!(command, "game_process_monitor_enable" | "game_process_monitor_cancel") {
            return self.process_monitor_request(request);
        }
        if command.starts_with("game_integration_") {
            if command != "game_integration_cancel" {
                self.inner.guard_installation_metadata()?;
            }
            let id = game_id(&request["gameId"])?;
            let settings = self
                .inner
                .settings
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let game = settings
                .catalogue
                .iter()
                .find(|game| game["id"] == id)
                .cloned()
                .ok_or("Choose a current game installation.")?;
            drop(settings);
            let result = self
                .inner
                .setup
                .request(request, &game, self.inner.platform.clone());
            if result.is_ok() {
                self.inner.refresh_game_contexts(true);
            }
            return result;
        }
        Err("Unknown game operation.".into())
    }
    #[cfg(test)]
    pub(crate) fn test_runtime(panel:CleanupIo,paths:Paths,platform:Arc<dyn Platform>)->Self {
        let mut catalogue=platform.catalogue(&Default::default());
        for game in &mut catalogue {
            if game.get("integrationCompatible").is_none() && game["provider"].is_string() {game["integrationCompatible"]=json!(true);}
            if game.get("integrationKey").is_none() && crate::game_discovery::integration_provider(game["id"].as_str().unwrap_or("")).is_some_and(|provider|game["provider"]==provider) {game["integrationKey"]=game["id"].clone();}
        }
        let runtime=Self::construct(panel,paths,platform,false,None);
        if !catalogue.is_empty() {runtime.seed_test_catalogue(catalogue);}
        let observer_missing=runtime.activation_observer.lock().unwrap().is_none();
        if observer_missing {runtime.start_activation_observer();}
        runtime
    }
    #[cfg(test)]
    pub(crate) fn stage_test_discovery(
        &self,
        candidates: Vec<crate::game_library::Candidate>,
    ) -> Value {
        let saved = self
            .inner
            .settings
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .saved
            .clone();
        let review = discovery_review::Review {
            scan_id: uuid::Uuid::new_v4().to_string(),
            status: "ready".into(),
            entries: discovery_review::test_reconcile(&saved, candidates),
            revision: saved.revision,
            ..Default::default()
        };
        *self.inner.discovery.lock().unwrap_or_else(|p| p.into_inner()) = review.clone();
        serde_json::to_value(review).expect("test discovery review serializes")
    }
    #[cfg(test)]
    pub(crate) fn register_test_game(&self,name:&str,path:&str)->String {
        use crate::game_installations::{GameRecord,Installation,LibrarySource};
        use std::collections::BTreeMap;
        let executable=crate::game_discovery::validate_executable(path).unwrap().to_string_lossy().into_owned();
        let root=Path::new(&executable).parent().unwrap().to_string_lossy().into_owned();
        let id=format!("game-{}",uuid::Uuid::new_v4());let instance=format!("installation-{}",uuid::Uuid::new_v4());
        let mut settings=self.inner.settings.lock().unwrap_or_else(|p|p.into_inner());
        settings.saved.games.insert(id.clone(),GameRecord{name:name.into(),installations:BTreeMap::from([(instance.clone(),Installation{root:root.clone(),executable:Some(executable.clone()),executables:vec![executable],sources:vec![LibrarySource{client:"disk".into(),app_id:instance.clone(),install_path:root,launcher:None}]})]),selected_installation:Some(instance),integration:None,default_background:None});
        settings.saved.revision+=1;self.inner.installations.save(&settings.saved).unwrap();
        let catalogue=crate::game_discovery::merged_catalogue(self.inner.platform.as_ref(),&settings.saved);
        for game in catalogue {settings.catalogue.retain(|old|old["id"]!=game["id"]);settings.catalogue.push(game);}
        settings.added_game_id=Some(id.clone());drop(settings);
        self.inner.changes.mark_library_commit();id
    }
    #[cfg(test)]
    pub(crate) fn seed_test_catalogue(&self,catalogue:Vec<Value>) {
        let mut settings=self.inner.settings.lock().unwrap_or_else(|p|p.into_inner());settings.catalogue=catalogue;
        drop(settings);
        self.inner.changes.mark_library_commit();
        self.inner.prepare_online_artwork();
    }
    #[cfg(test)]
    pub(crate) fn stop_test_context_observer(&self) {
        self.inner.closed.store(true, Ordering::Release);
        self.inner.changes.context_wake.notify();
        if let Some(worker) = self.observer.lock().unwrap().take() {
            worker.join().unwrap();
        }
        self.inner.closed.store(false, Ordering::Release);
    }
    pub(crate) fn shutdown(&self) {
        let _admission = self.admission.lock().unwrap_or_else(|p| p.into_inner());
        self.inner.closed.store(true, Ordering::Release);
        self.inner.changes.context_wake.notify();
        self.inner.changes.activation_wake.notify();
        self.inner.prepared_sources.close(None);
        if let Some(owner) = &self.inner.artwork_owner { owner.shutdown(); }
        for worker in [&self.activation_observer, &self.observer, &self.discovery_worker, &self.prepared_sources_worker] {
            if let Some(worker) = worker.lock().unwrap_or_else(|p| p.into_inner()).take() {
                let _ = worker.join();
            }
        }
        self.inner.setup.shutdown();
    }
}
impl Drop for GamesRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Inner {
    fn guard_installation_metadata(&self) -> Result<(), String> {
        let settings = self.settings.lock().unwrap_or_else(|p| p.into_inner());
        match &settings.metadata_error {
            Some(error) => Err(format!(
                "Repair game installation metadata before selecting or launching a game: {error}"
            )),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
#[path = "games_tests.rs"]
mod tests;
