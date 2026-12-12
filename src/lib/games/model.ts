export type GameProvider = 'dcs-bios' | 'assetto-corsa-rally' | 'assetto-corsa' | 'assetto-corsa-competizione' | 'assetto-corsa-evo' | 'x-plane';
export type GameId = string;
export type GameCrop = {x:number;y:number;width:number;height:number};
export type GameBackground = { crop?: GameCrop; image: string; positionX: number; positionY: number };
export type GameArtworkOption = {id:string;label:string;image:string};
export type GameTags = Record<string, string>;
export type GameIntegrationSetup = {
  state: 'checking' | 'unavailable' | 'not-installed' | 'setup-required' | 'setting-up' | 'ready' | 'needs-attention' | 'unsupported-platform';
  checkPreview?: { state: GameIntegrationSetup['state']; message: string; userFolder?: string;
    connection?: Record<string, unknown>; installed?: boolean; removable?: boolean; removalMessage?: string; repairable?: boolean; verified?: boolean };
  installed?: boolean; removable?: boolean; removalMessage?: string;
  message: string; userFolder?: string; candidates?: string[]; version?: string; cataloguePath?: string;
  connection?: Record<string, unknown>; progress?: string; recoveryNeeded?: boolean; repairable?: boolean;
  live?: 'waiting' | 'receiving' | 'stale'; liveMessage?: string; verified?: boolean;
  channels?: Record<string, { status: string; value?: unknown }>; optionalMaxRpm?: boolean;
  probeChannels?: Record<string, { status: 'available' | 'unknown' }>;
  aircraftExports?: { aircraft: string; detected: boolean; compatible: boolean; installed: boolean; path?: string | null; capability: string; message: string }[];
  providerSetupRevision?: string; catalogueRevision?: string | null; catalogueGeneration?: string; aircraftModule?: string | null;
  activeAircraftModule?: string | null; aircraftModuleAutomatic?: boolean;
};
export type GameIntegrationContext = {
  status: 'waiting-profile' | 'waiting-game' | 'setup-required' | 'ready' | 'unsupported-platform' | 'error';
  message: string; processVerified: boolean; contextSession: string | null;
  providerSetupRevision: string | null; catalogueRevision: string | null;
};
export type GameVehicle = { id: string; name: string };
export type GameVehicleSupport = { supported: boolean; kind: 'aircraft' | 'car'; vehicles?: GameVehicle[]; vehicleCount?: number; message?: string };
export type ProcessMonitorState = {state:'waiting'|'checking'|'starting'|'ready'|'needs-permission'|'failed'|'disabled';message:string;details?:string|null};
export type Game = { detailsRevision?:string; processMonitor?:ProcessMonitorState; id: GameId; name: string; tagIds?: string[]; provider?: GameProvider | null; background?: GameBackground | null; defaultBackground?: GameBackground | null; installed: boolean; executable?: string | null; manualPath?: string | null; installPath?: string | null; source?: string; integrationKey?: string; selectedInstallationId?: string; installations?: GameInstallation[]; launchSupported: boolean; processMonitoringSupported?: boolean; launchReason?: string | null; launchUnavailableReason?: string | null; integrationSetup?: GameIntegrationSetup; integrationContext?: GameIntegrationContext; vehicleSupport?: GameVehicleSupport; currentVehicle?: GameVehicle | null; vehicleStatus?: { status: 'ready' | 'waiting' | 'unavailable'; message: string } };
export type DetectedGame = { gameId: GameId; name: string };
export type GameLibrarySource = { client:string;appId:string;installPath:string;launcher?:string };
export type GameInstallation = { id: string; executable?: string; installPath: string; source: string; sources?: GameLibrarySource[]; available: boolean; executableCandidates: string[] };
export type GameDiscoveryEntry = {
  image?: string | null; tagIds?: string[]; tagSource?: string; id: string; action: 'add' | 'update' | 'remove'; selected: boolean; gameId?: string; installationId?: string; name: string; library: string; installPath: string; previousPath?: string; executableCandidates: string[]; executable?: string; updateKind?: 'add-installation' | 'replace-path'; integration?: string; message?: string };
export type GameDiscoveryObservation = {id:string;client:string;name:string;installPath:string;executableCandidates:string[];gameId?:string;kind?:string};
export type GameDiscovery = { scanId: string; status: 'idle' | 'scanning' | 'ready' | 'applied' | 'failed'; libraries: { id: string; name: string; status: 'queued' | 'scanning' | 'preparing' | 'complete' | 'unavailable' | 'failed'; found: number; message?: string }[]; entries: GameDiscoveryEntry[]; observations?:GameDiscoveryObservation[]; diagnostics: string[]; firstStart: boolean };
export type GameDiscoveryAction = { id: string; selected: boolean; executable?: string | null; replaceInstallationId?: string | null; gameId?: string };
export type GamesState = { artworkPending?: boolean; backgroundPreview?: {image:string}; tags?: GameTags; detectedGames?: DetectedGame[]; detectionErrors?: string[]; catalogue: Game[]; discovery?: GameDiscovery; addedGameId?: GameId; error?: string | null };
export type GameCommandName = 'game_process_monitor_enable' | 'game_process_monitor_cancel' | 'game_metadata_get' | 'game_artwork_list' | 'game_artwork_preview' | 'game_background_preview' | 'game_tag_definitions_save' | 'game_tags_save' | 'game_add' | 'game_save' | 'game_rescan' | 'game_remove' | 'game_background_save' | 'game_discovery_start' | 'game_discovery_apply' | 'game_get_state' | 'game_installation_select' | 'game_integration_check' | 'game_integration_setup' | 'game_integration_cancel' | 'game_integration_recover' | 'game_integration_remove' | 'game_integration_settings_save';
export type GameCommand = GameCommandName;
export type GameRequest = { command: GameCommandName; url?:string; imageData?:string; imagePath?:string; installPath?:string; crop?:GameCrop; tags?: GameTags; expectedTags?: GameTags; expectedTagIds?: string[]; tagIds?: string[]; gameId?: GameId; installationId?: string; name?: string; path?: string | null; paths?: string[]; scanId?: string; actions?: GameDiscoveryAction[]; positionX?: number; positionY?: number; executable?: string | null; userFolder?: string; connection?: Record<string, unknown>; expectedSetupRevision?: string; jobId?: string; aircraftModule?: string };

export function isGameId(value: unknown): value is GameId {
  return typeof value === 'string' && /^[a-z0-9][a-z0-9-]{0,95}$/.test(value);
}
export function gameHasIntegration(game: Game | undefined): boolean { return !!game?.provider; }
