import type { ProfileDesktopOutput } from '../../profile-desktop.ts';
import type { GameId } from '../../games';
export const PROFILE_SCHEMA_VERSION = 2;
export const MAX_PROFILE_BYTES = 524_288;
export const MAX_PROFILES = 32;
export const DEFAULT_PROFILE_ID = '00000000-0000-4000-8000-000000000001';
export type ProfileValue = boolean | number | string | null;
export type ProfileScalarSchema = { type: 'boolean' } | { type: 'rgb' }
  | { type: 'integer' | 'number'; min: number; max: number; unit: string | null }
  | { type: 'text'; maxBytes: number; encoding: 'utf8' | 'ascii'; characters?: string }
  | { type: 'enum'; values: string[] };
export type ProfileActionParameter = { id: string; name: string; schema: ProfileScalarSchema };
export type ProfileActionSemantics = 'setter' | 'one-shot';
export type ProfilePortContract = { delivery: 'state'; schema: ProfileScalarSchema; freshnessMs: number; fallback: ProfileValue }
  | { delivery: 'event'; schema: ProfileScalarSchema }
  | { delivery: 'invocation'; parameters: ProfileActionParameter[]; semantics: ProfileActionSemantics }
  | { delivery: 'action'; parameters: ProfileActionParameter[]; semantics: ProfileActionSemantics; endpoint: string; readable: boolean;
      display: { columns: number; rows: number; encoding: 'utf8' | 'ascii' } | null;
      ownership: { scope: 'endpoint'; maxLeaseMs: number; restorePolicy?: 'if-unchanged'; fallbackPolicy?: 'capture-at-claim' } | null };
export type ProfilePort = { id: string; name: string; direction: 'input' | 'output'; contract: ProfilePortContract };
export type ProfileControllerLayout = { buttons: string[]; axes: { portId: string; range: 'bipolar' | 'unipolar'; fallback: number }[]; hats: string[] };
export type ProfileRounding = 'none' | 'nearest' | 'floor' | 'ceil' | 'truncate';
export type ProfileComparison = 'greater' | 'greater-equal' | 'less' | 'less-equal' | 'equal' | 'not-equal';
export type ProfileBuiltin =
  | { kind: 'axis'; deadZone: number; invert: boolean; scale: number; curve: { input: number; output: number }[] }
  | { kind: 'merge' | 'chord' | 'gate' | 'toggle' }
  | { kind: 'tap'; edge: 'press' | 'release' }
  | { kind: 'repeat'; frequencyHz: number }
  | { kind: 'split'; positive: boolean }
  | { kind: 'button-axis'; range: 'bipolar' | 'unipolar'; pressed: number; released: number }
  | { kind: 'threshold'; press: number; release: number }
  | { kind: 'gesture'; gesture: 'tap' | 'hold' | 'double-tap'; holdUs: number; doubleUs: number; pulseUs: number }
  | { kind: 'pulse'; durationUs: number; repeatUs: number }
  | { kind: 'macro'; steps: { afterUs: number; pressed: boolean }[] };
export type ProfileResource = { id: string; name: string; kind: 'device' | 'companion' | 'game' | 'debug-controller'; required: boolean; ports: ProfilePort[] };
export type ProfileEndpoint = { nodeId: string; portId: string };
export type ProfileBinding = { id: string; from: ProfileEndpoint; to: ProfileEndpoint };
export type ProfileOperation = { kind: 'identity' | 'not' | 'invert' | 'gate' | 'any' | 'all' | 'event-to-state' }
  | {kind:'hat-direction';direction:'up'|'right'|'down'|'left';diagonals:boolean}
  | { kind: 'declare-quantity'; quantity: string; unit: string }
  | { kind: 'constant'; value: Exclude<ProfileValue, null> }
  | { kind: 'scale'; factor: number; offset: number }
  | { kind: 'clamp'; min: number; max: number }
  | { kind: 'range-map'; inputMin: number; inputMax: number; outputMin: number; outputMax: number; rounding: ProfileRounding }
  | { kind: 'unit-convert'; from: string; to: string; rounding: ProfileRounding; clamp?: boolean }
  | { kind: 'deadzone'; centerPercent: number; deadzonePercent: number; rounding: ProfileRounding }
  | { kind: 'curve'; points: { input: number; output: number }[]; rounding: ProfileRounding }
  | { kind: 'compare'; comparison: ProfileComparison; threshold: number }
  | { kind: 'hysteresis'; press: number; release: number; comparison: ProfileComparison }
  | { kind: 'priority'; order: string[] }
  | { kind: 'event-edge'; edge: 'rising' | 'falling' | 'change' }
  | { kind: 'select'; whenTrue: Exclude<ProfileValue, null>; whenFalse: Exclude<ProfileValue, null> }
  | { kind: 'format'; decimals: number; prefix: string; suffix: string; rounding: ProfileRounding; overflow: 'reject' | 'truncate' }
  | { kind: 'fallback'; unknown: Exclude<ProfileValue, null>; stale: Exclude<ProfileValue, null>; unavailable: Exclude<ProfileValue, null> }
  | { kind: 'action-pack' | 'set-on-change'; arguments: string[] }
  | { kind: 'builtin'; rule: ProfileBuiltin; inputs: string[] }
  | { kind: 'script'; source: string; parameters: Record<string, Exclude<ProfileValue, null>> };
export type ProfileProcessingNode = { id: string; name: string; operation: ProfileOperation; inputs: ProfilePort[]; outputs: ProfilePort[]; draft?: { preset: string; configured?: string[] } };
export type ProfileVirtualOutput = { id: string; name: string; required: boolean; ports: ProfilePort[]; layout: ProfileControllerLayout };
export type ProfileEditorGroupBounds = { x: number; y: number; width: number; height: number };
export type ProfileEditorGroup = { id: string; name: string; members: string[]; bounds?: ProfileEditorGroupBounds };
export type ProfileWireStyle = 'smooth' | 'orthogonal';
export type ProfileWireRoute = { bindingId: string; points: { x: number; y: number }[]; handles?: { x: number; y: number }[]; automatic?: boolean };
export type ProfilePortGroup = 'outputs' | 'inputs' | 'actions';
export type ProfileVehicleTab = { id: string; gameId: string; vehicleId: string; vehicleName: string; nodeIds: string[] };
export type ProfileDocument = {
  schemaVersion: 2; id: string; name: string; revision: number; eligibility: { gameIds: string[] };
  resources: ProfileResource[]; bindings: ProfileBinding[]; processingNodes: ProfileProcessingNode[]; desktopOutputs?: ProfileDesktopOutput[];
  virtualOutputs: ProfileVirtualOutput[]; visibility: { resourceId: string; mode: 'visible' | 'hidden-while-active' }[];
  overrides: { resourceId: string; enabled: boolean }[];
  companionAssignments: { resourceId: string; panelId?: string; publicationHash: string }[];
  vehicleTabs?: ProfileVehicleTab[];
  editor: { positions: { nodeId: string; x: number; y: number }[]; viewport: { x: number; y: number; zoom: number }; groups?: ProfileEditorGroup[]; collapsedPortGroups?: { nodeId: string; group: ProfilePortGroup }[]; arrowStyle?: ProfileWireStyle; wireRoutes?: ProfileWireRoute[] };
};
export type ProfilePortExpectation = { profilePortId: string; observedPortId: string; expectedContractHash: string };
export type ProfileLocalAssignment = { resourceId: string; sourceId: string; ports: ProfilePortExpectation[] };
export type ProfileSelectionMode = 'manual' | 'automatic';
export type AppliedProfileSnapshot = { profileId: string; revision: number; semanticHash: string };
export type ProfileSession = {
  selectedProfileId: string; selectionMode: ProfileSelectionMode; state: 'stopped' | 'running' | 'degraded' | 'faulted' | 'recovery-needed' | 'transitioning' | 'awaiting-game';
  appliedSnapshot: AppliedProfileSnapshot | null; fault: string | null;
};
export type ProfileSummary = { id: string; name: string; revision: number; isDefault: boolean; semanticHash: string; gameIds?:string[] };
export type ProfilePublicationReferences = { schemaVersion: 1; libraryFingerprint: string; hashes: string[] };
export type ProfileCommand = 'profile_virtual_slots_get' | 'profile_virtual_slot_set' | 'profile_companion_references' | 'profile_list' | 'profile_get' | 'profile_create' | 'profile_rename' | 'profile_duplicate' | 'profile_delete' | 'profile_save' | 'profile_import' | 'profile_export' | 'profile_status' | 'profile_select' | 'profile_apply' | 'profile_stop' | 'profile_recover' | 'profile_selection_mode' | 'profile_reset' | 'profile_assignments_get' | 'profile_assignments_save' | 'profile_editor_save';
export type ProfileRequest =
  | {command:'profile_virtual_slots_get';id:string}
  | {command:'profile_virtual_slot_set';id:string;expectedRevision:number;nodeId:string;slot:number|null}
  | { command: 'profile_list' | 'profile_status' | 'profile_companion_references' }
  | { command: 'profile_get' | 'profile_export' | 'profile_assignments_get'; id: string }
  | { command: 'profile_assignments_save'; id: string; expectedRevision: number; assignments: ProfileLocalAssignment[] }
  | { command: 'profile_create'; name: string }
  | { command: 'profile_rename'; id: string; name: string; expectedRevision: number }
  | { command: 'profile_duplicate'; id: string; name?: string }
  | { command: 'profile_delete'; id: string; expectedRevision: number }
  | { command: 'profile_save'; document: ProfileDocument; expectedRevision: number }
  | { command: 'profile_editor_save'; document: ProfileDocument; expectedRevision: number | null; assignments: ProfileLocalAssignment[] }
  | { command: 'profile_import'; document: ProfileDocument; name?: string }
  | { command: 'profile_select'; id: string; selectionSource: ProfileSelectionMode }
  | { command: 'profile_apply'; id: string; expectedRevision: number; gameId?: GameId }
  | { command: 'profile_stop' | 'profile_recover' }
  | { command: 'profile_selection_mode'; mode: ProfileSelectionMode }
  | { command: 'profile_reset'; confirm: true };
export type ProfileSaveApplication = { state: 'saved' | 'inactive' | 'applied' | 'failed'; error: string | null };
export type ProfileResult = { publicationReferences?: ProfilePublicationReferences; document?: ProfileDocument; profiles?: ProfileSummary[]; session?: ProfileSession; profileSession?: import('../../profile-runtime').NativeProfileStatus; automatic?: import('../../profile-automatic').ProfileAutomaticStatus; deletedId?: string; diagnostics?: string[]; readOnly?: boolean; assignments?: ProfileLocalAssignment[]; saveApplication?: ProfileSaveApplication };
export type ProfileEditorSaveResult = { document: ProfileDocument; assignments: ProfileLocalAssignment[]; profiles: ProfileSummary[]; session: ProfileSession; saveApplication?: ProfileSaveApplication };
export type ProfileSend = (request: ProfileRequest) => Promise<ProfileResult>;
export type DeepReadonly<T> = T extends object ? { readonly [K in keyof T]: DeepReadonly<T[K]> } : T;
export type ProfileEditorState = { document: ProfileDocument; baseDocument: ProfileDocument; baseRevision: number };
