import { orthogonalSegments, profileWireHandleOnRoute, type WirePoint } from './wire-path.ts';
import {desktopOutputsValid} from '../../profile-desktop-blocks.ts';
import {debugControllerError} from '../../profile-debug-controller.ts';
import { desktopActionValid, desktopActionContract, desktopOutputScopeValid, type ProfileDesktopOutput } from '../../profile-desktop.ts';
import {
  PROFILE_SCHEMA_VERSION,
  MAX_PROFILE_BYTES,
  MAX_PROFILES,
  DEFAULT_PROFILE_ID,
  type ProfileValue,
  type ProfileScalarSchema,
  type ProfileActionParameter,
  type ProfilePort,
  type ProfileResource,
  type ProfileBinding,
  type ProfileOperation,
  type ProfileProcessingNode,
  type ProfileVirtualOutput,
  type ProfileEditorGroup,
  type ProfileWireRoute,
  type ProfileVehicleTab,
  type ProfileDocument,
  type ProfilePortExpectation,
  type ProfileLocalAssignment,
  type ProfileSession,
  type ProfileSummary,
  type ProfilePublicationReferences,
  type DeepReadonly,
} from './model.ts';

const object = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === 'object' && !Array.isArray(value);
const exact = (value: unknown, keys: string[]): value is Record<string, unknown> => object(value) && Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key));
const finite = (value: unknown): value is number => typeof value === 'number' && Number.isFinite(value);
export const whole = (value: unknown, min: number, max: number): value is number => finite(value) && Number.isSafeInteger(value) && value >= min && value <= max;
const text = (value: unknown, max = 80): value is string => typeof value === 'string' && value.length > 0 && value.trim() === value && [...value].length <= max && !/[\u0000-\u001f\u007f-\u009f]/.test(value);
const identifier = (value: unknown): value is string => typeof value === 'string' && /^[A-Za-z][A-Za-z0-9._-]{0,79}$/.test(value);
const uuid = (value: unknown): value is string => typeof value === 'string' && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(value);
const list = (value: unknown, max: number): value is unknown[] => Array.isArray(value) && value.length <= max;
const coordinate = (value: unknown) => finite(value) && Math.abs(value) <= 1_000_000;
export const clone = <T>(value: T): T => JSON.parse(JSON.stringify(value));
const labelKeys = ['id', 'name'];
const nodeLabel = (value: Record<string, unknown>) => identifier(value.id) && text(value.name);
const endpoint = (value: unknown) => exact(value, ['nodeId', 'portId']) && identifier(value.nodeId) && profilePortIdValid(value.portId);
const bytes = (value: string) => new TextEncoder().encode(value).length;
const boundedText = (value: unknown, max: number): value is string => typeof value === 'string' && value.length > 0 && bytes(value) <= max && !/[\u0000-\u001f\u007f-\u009f]/.test(value);
export const profilePortIdValid = (value: unknown): value is string => boundedText(value, 80);
const scalarValue = (value: unknown): value is Exclude<ProfileValue, null> => typeof value === 'boolean' || finite(value) || typeof value === 'string';
export function profileScalarValid(value: unknown): value is ProfileScalarSchema {
  if (!object(value)) return false;
  if (value.type === 'boolean' || value.type === 'rgb') return exact(value, ['type']);
  if (value.type === 'text') {
    const keys=['type','maxBytes','encoding',...(Object.hasOwn(value,'characters')?['characters']:[])];
    return exact(value, keys) && whole(value.maxBytes, 1, 4096) && ['utf8', 'ascii'].includes(String(value.encoding))
      && (!Object.hasOwn(value,'characters') || typeof value.characters==='string' && [...value.characters].length<=160
        && new Set([...value.characters]).size===[...value.characters].length && !/[\u0000-\u001f\u007f-\u009f]/.test(value.characters)
        && (value.encoding!=='ascii' || /^[\x00-\x7f]*$/.test(value.characters)));
  }
  if (value.type === 'enum') return exact(value, ['type', 'values']) && list(value.values, 64) && value.values.length > 0 && value.values.every(item => boundedText(item, 256)) && new Set(value.values).size === value.values.length;
  return ['integer', 'number'].includes(String(value.type)) && exact(value, ['type', 'min', 'max', 'unit']) && finite(value.min) && finite(value.max) && value.min <= value.max && (value.type !== 'integer' || Number.isSafeInteger(value.min) && Number.isSafeInteger(value.max)) && (value.unit === null || boundedText(value.unit, 128));
}
export function profileScalarAccepts(schema: ProfileScalarSchema, value: unknown): boolean {
  if (schema.type === 'boolean') return typeof value === 'boolean';
  if (schema.type === 'rgb') return typeof value === 'string' && /^[0-9a-f]{6}$/i.test(value);
  if (schema.type === 'enum') return typeof value === 'string' && schema.values.includes(value);
  if (schema.type === 'text') return typeof value === 'string' && bytes(value) <= schema.maxBytes && !/[\u0000-\u001f\u007f-\u009f]/.test(value) && (schema.encoding === 'utf8' || /^[\x00-\x7f]*$/.test(value)) && (schema.characters===undefined || [...value].every(character=>schema.characters!.includes(character)));
  return finite(value) && value >= schema.min && value <= schema.max && (schema.type !== 'integer' || Number.isSafeInteger(value));
}
export function profileContractError(value: unknown, direction: 'input' | 'output', provider = false): string {
  if (!object(value)) return 'Malformed signal contract.';
  if (value.delivery === 'state') return exact(value, ['delivery', 'schema', 'freshnessMs', 'fallback']) && profileScalarValid(value.schema) && whole(value.freshnessMs, 1, 600000) && (value.fallback === null || profileScalarAccepts(value.schema, value.fallback)) ? '' : 'Malformed state contract.';
  if (value.delivery === 'event') return exact(value, ['delivery', 'schema']) && profileScalarValid(value.schema) ? '' : 'Malformed event contract.';
  const invocation = value.delivery === 'invocation';
  if (invocation ? provider || direction !== 'output' || !exact(value, ['delivery', 'parameters', 'semantics']) : value.delivery !== 'action' || direction !== 'input' || !exact(value, ['delivery', 'parameters', 'semantics', 'endpoint', 'readable', 'display', 'ownership'])) return 'Malformed action or invocation contract.';
  if (!['setter', 'one-shot'].includes(String(value.semantics)) || !list(value.parameters, 4) || !value.parameters.every(p => exact(p, ['id', 'name', 'schema']) && boundedText(p.id, 80) && boundedText(p.name, 320) && profileScalarValid(p.schema)) || new Set(value.parameters.map(p => (p as ProfileActionParameter).id)).size !== value.parameters.length) return 'Malformed ordered action arguments.';
  if (invocation) return '';
  if (!boundedText(value.endpoint, 256) || typeof value.readable !== 'boolean') return 'Malformed action endpoint.';
  if (value.display !== null) {
    if (!exact(value.display, ['columns', 'rows', 'encoding']) || !whole(value.display.columns, 1, 63) || !whole(value.display.rows, 1, 4) || value.display.columns * value.display.rows > 63 || !['utf8', 'ascii'].includes(String(value.display.encoding))) return 'Malformed display constraints.';
    const schema = (value.parameters as ProfileActionParameter[])[0]?.schema;
    if (value.semantics !== 'setter' || !value.readable || value.parameters.length !== 1 || schema?.type !== 'text' || schema.maxBytes < value.display.columns * value.display.rows || schema.encoding !== value.display.encoding) return 'Display does not match its action argument.';
  }
  if (value.ownership !== null && (!object(value.ownership) || !exact(value.ownership, ['scope','maxLeaseMs',...(Object.hasOwn(value.ownership,'restorePolicy')?['restorePolicy']:[]),...(Object.hasOwn(value.ownership,'fallbackPolicy')?['fallbackPolicy']:[])]) || value.ownership.scope !== 'endpoint' || !whole(value.ownership.maxLeaseMs, 1, 60000) || Object.hasOwn(value.ownership,'restorePolicy') && value.ownership.restorePolicy !== 'if-unchanged' || Object.hasOwn(value.ownership,'fallbackPolicy') && (value.ownership.fallbackPolicy !== 'capture-at-claim' || value.ownership.restorePolicy !== 'if-unchanged'))) return 'Malformed ownership capability.';
  return '';
}
function port(value: unknown): boolean {
  return exact(value, ['id', 'name', 'direction', 'contract']) && profilePortIdValid(value.id) && text(value.name) && (value.direction === 'input' || value.direction === 'output') && profileContractError(value.contract, value.direction) === '';
}
function ports(value: unknown): value is ProfilePort[] {
  return list(value, 128) && value.every(port) && new Set(value.map(item => (item as ProfilePort).id)).size === value.length;
}
function desktopOutput(value:unknown):value is ProfileDesktopOutput {
  if(!exact(value,[...labelKeys,'required','ports','actions',...(object(value)&&Object.hasOwn(value,'scope')?['scope']:[])])||!nodeLabel(value)||typeof value.required!=='boolean'||Object.hasOwn(value,'scope')&&!desktopOutputScopeValid(value.scope)||!ports(value.ports)||value.ports.length===0||!list(value.actions,128)||value.actions.length!==value.ports.length)return false;
  const declared=value.ports;
  for(const definition of value.actions){
    if(!exact(definition,['portId','action'])||!profilePortIdValid(definition.portId)||!desktopActionValid(definition.action))return false;
    const port=declared.find(port=>port.id===definition.portId),expected=desktopActionContract(definition.action);
    if(!port||port.direction!=='input'||port.contract.delivery!==expected.delivery||!('schema'in port.contract)||!('schema'in expected))return false;
    const a=port.contract.schema,b=expected.schema;
    if(a.type!==b.type||b.type==='number'&&(a.type!=='number'||a.min!==b.min||a.max!==b.max||a.unit!==b.unit))return false;
    if(expected.delivery==='state'&&(port.contract.delivery!=='state'||port.contract.freshnessMs!==expected.freshnessMs||port.contract.fallback!==expected.fallback))return false;
  }
  return new Set(value.actions.map(definition=>(definition as {portId:string}).portId)).size===value.actions.length;
}
const names = (value: unknown, max = 128): value is string[] => list(value, max) && value.every(profilePortIdValid) && new Set(value).size === value.length;
const rounding = (value: unknown) => ['none', 'nearest', 'floor', 'ceil', 'truncate'].includes(String(value));
const comparison = (value: unknown) => ['greater', 'greater-equal', 'less', 'less-equal', 'equal', 'not-equal'].includes(String(value));
const coefficient = (value: unknown) => finite(value) && Math.abs(value) <= Number.MAX_SAFE_INTEGER;
function builtin(value: unknown): boolean {
  if (!object(value)) return false;
  if (['merge', 'chord', 'gate', 'toggle'].includes(String(value.kind))) return exact(value, ['kind']);
  if (value.kind === 'tap') return exact(value, ['kind', 'edge']) && ['press','release'].includes(String(value.edge));
  if (value.kind === 'repeat') return exact(value, ['kind', 'frequencyHz']) && finite(value.frequencyHz) && value.frequencyHz >= 0.1 && value.frequencyHz <= 60;
  if (value.kind === 'axis') return exact(value, ['kind', 'deadZone', 'invert', 'scale', 'curve']) && whole(value.deadZone, 0, 32766) && typeof value.invert === 'boolean' && whole(value.scale, 0, 4000) && list(value.curve, 32) && value.curve.every(p => exact(p, ['input', 'output']) && whole(p.input, -32768, 32767) && whole(p.output, -32768, 32767));
  if (value.kind === 'split') return exact(value, ['kind', 'positive']) && typeof value.positive === 'boolean';
  if (value.kind === 'button-axis') return exact(value, ['kind', 'range', 'pressed', 'released']) && ['bipolar', 'unipolar'].includes(String(value.range)) && whole(value.pressed, -32768, 32767) && whole(value.released, -32768, 32767);
  if (value.kind === 'threshold') return exact(value, ['kind', 'press', 'release']) && whole(value.press, -32768, 32767) && whole(value.release, -32768, 32767);
  if (value.kind === 'gesture') return exact(value, ['kind', 'gesture', 'holdUs', 'doubleUs', 'pulseUs']) && ['tap', 'hold', 'double-tap'].includes(String(value.gesture)) && whole(value.holdUs, 1000, 60000000) && whole(value.doubleUs, 1000, 60000000) && whole(value.pulseUs, 1000, 60000000);
  if (value.kind === 'pulse') return exact(value, ['kind', 'durationUs', 'repeatUs']) && whole(value.durationUs, 1000, 60000000) && whole(value.repeatUs, 0, 60000000);
  return value.kind === 'macro' && exact(value, ['kind', 'steps']) && list(value.steps, 16) && value.steps.every(p => exact(p, ['afterUs', 'pressed']) && whole(p.afterUs, 0, 60000000) && typeof p.pressed === 'boolean');
}
function operation(value: unknown): boolean {
  if (!object(value)) return false;
  const kind = value.kind;
  if (['identity', 'not', 'invert', 'gate', 'any', 'all', 'event-to-state'].includes(String(kind))) return exact(value, ['kind']);
  if (kind === 'declare-quantity') return exact(value, ['kind', 'quantity', 'unit']) && boundedText(value.quantity, 128) && value.quantity.trim() === value.quantity && boundedText(value.unit, 128) && value.unit.trim() === value.unit;
  if (kind === 'constant') return exact(value, ['kind', 'value']) && scalarValue(value.value);
  if (kind === 'scale') return exact(value, ['kind', 'factor', 'offset']) && coefficient(value.factor) && coefficient(value.offset);
  if (kind === 'clamp') return exact(value, ['kind', 'min', 'max']) && finite(value.min) && finite(value.max) && coefficient(value.min) && coefficient(value.max) && value.min <= value.max;
  if (kind === 'range-map') return exact(value, ['kind', 'inputMin', 'inputMax', 'outputMin', 'outputMax', 'rounding']) && [value.inputMin, value.inputMax, value.outputMin, value.outputMax].every(coefficient) && rounding(value.rounding);
  if (kind === 'unit-convert') return exact(value, ['kind', 'from', 'to', 'rounding', ...(Object.hasOwn(value, 'clamp') ? ['clamp'] : [])]) && boundedText(value.from, 128) && boundedText(value.to, 128) && rounding(value.rounding) && (!Object.hasOwn(value, 'clamp') || typeof value.clamp === 'boolean');
  if (kind === 'deadzone') return exact(value, ['kind', 'centerPercent', 'deadzonePercent', 'rounding']) && coefficient(value.centerPercent) && (value.centerPercent as number) >= 0 && (value.centerPercent as number) <= 100 && coefficient(value.deadzonePercent) && (value.deadzonePercent as number) >= 0 && (value.deadzonePercent as number) <= 100 && rounding(value.rounding);
  if (kind === 'curve') return exact(value, ['kind', 'points', 'rounding']) && list(value.points, 32) && value.points.length >= 2 && value.points.every(p => exact(p, ['input', 'output']) && coefficient(p.input) && coefficient(p.output)) && rounding(value.rounding);
  if (kind === 'compare') return exact(value, ['kind', 'comparison', 'threshold']) && comparison(value.comparison) && coefficient(value.threshold);
  if (kind === 'hysteresis') return exact(value, ['kind', 'comparison', 'press', 'release']) && comparison(value.comparison) && coefficient(value.press) && coefficient(value.release);
  if (kind === 'priority') return exact(value, ['kind', 'order']) && names(value.order, 8);
  if (kind === 'hat-direction') return exact(value,['kind','direction','diagonals'])&&['up','right','down','left'].includes(String(value.direction))&&typeof value.diagonals==='boolean';
  if (kind === 'event-edge') return exact(value, ['kind', 'edge']) && ['rising', 'falling', 'change'].includes(String(value.edge));
  if (kind === 'select') return exact(value, ['kind', 'whenTrue', 'whenFalse']) && scalarValue(value.whenTrue) && scalarValue(value.whenFalse);
  if (kind === 'format') return exact(value, ['kind', 'decimals', 'prefix', 'suffix', 'rounding', 'overflow']) && whole(value.decimals, 0, 6) && typeof value.prefix === 'string' && typeof value.suffix === 'string' && bytes(value.prefix) <= 64 && bytes(value.suffix) <= 64 && !/[\u0000-\u001f\u007f-\u009f]/.test(value.prefix + value.suffix) && rounding(value.rounding) && ['reject', 'truncate'].includes(String(value.overflow));
  if (kind === 'fallback') return exact(value, ['kind', 'unknown', 'stale', 'unavailable']) && [value.unknown, value.stale, value.unavailable].every(scalarValue);
  if (kind === 'action-pack' || kind === 'set-on-change') return exact(value, ['kind', 'arguments']) && names(value.arguments, 4);
  if (kind === 'builtin') return exact(value, ['kind', 'rule', 'inputs']) && names(value.inputs, 128) && builtin(value.rule);
  return kind === 'script' && exact(value, ['kind', 'source', 'parameters']) && typeof value.source === 'string' && bytes(value.source) > 0 && bytes(value.source) <= 16384 && object(value.parameters) && Object.keys(value.parameters).length <= 64 && bytes(JSON.stringify(value.parameters)) <= 4096 && Object.entries(value.parameters).every(([key, value]) => boundedText(key, 80) && scalarValue(value) && (typeof value !== 'number' || coefficient(value)));
}
function processingDraftValid(value:unknown,operation:unknown):boolean {
  if(!object(value)||!exact(value,['preset',...(Object.hasOwn(value,'configured')?['configured']:[])]))return false;
  if(typeof value.preset!=='string'||!['identity','declare-quantity','not','invert','scale','clamp','range-map','unit-convert','ratio-to-percent','deadzone','curve','compare','hysteresis','gate','any','all','priority','event-edge','event-to-state','select','format','fallback','toggle','pulse','tap','repeat','double-tap','macro','script'].includes(value.preset))return false;
  return !Object.hasOwn(value,'configured')||list(value.configured,32)&&value.configured.every(key=>typeof key==='string'&&key!=='kind'&&object(operation)&&Object.hasOwn(operation,key))&&new Set(value.configured).size===value.configured.length;
}

function layout(value: unknown): boolean {
  return exact(value, ['buttons', 'axes', 'hats']) && names(value.buttons, 128) && names(value.hats, 4) && list(value.axes, 16) && value.axes.every(axis => exact(axis, ['portId', 'range', 'fallback']) && profilePortIdValid(axis.portId) && ['bipolar', 'unipolar'].includes(String(axis.range)) && whole(axis.fallback, axis.range === 'bipolar' ? -32768 : 0, 32767))
    && new Set([...(value.buttons as string[]), ...value.axes.map(axis => (axis as {portId: string}).portId), ...(value.hats as string[])]).size === value.buttons.length + value.axes.length + value.hats.length && value.buttons.length + value.axes.length + value.hats.length > 0;
}
export function profileAssignmentsError(value: unknown): string {
  if (!list(value, 64) || !value.every(a => exact(a, ['resourceId', 'sourceId', 'ports']) && identifier(a.resourceId) && boundedText(a.sourceId, 1024) && list(a.ports, 128) && a.ports.every(p => exact(p, ['profilePortId', 'observedPortId', 'expectedContractHash']) && profilePortIdValid(p.profilePortId) && boundedText(p.observedPortId, 256) && typeof p.expectedContractHash === 'string' && /^sha256:[0-9a-f]{64}$/.test(p.expectedContractHash)) && new Set(a.ports.map(p => (p as ProfilePortExpectation).profilePortId)).size === a.ports.length && new Set(a.ports.map(p => (p as ProfilePortExpectation).observedPortId)).size === a.ports.length) || new Set(value.map(a => (a as ProfileLocalAssignment).resourceId)).size !== value.length) return 'Use exact bounded local resource and port assignments.';
  return '';
}
/** Structural checks reject local assignments and unknown fields; native code validates graph semantics. */
function vehicleTabsError(
  value: unknown,
  gameIds: readonly string[],
  nodeIds: ReadonlySet<string>,
  desktops: ProfileDesktopOutput[],
): string {
  if (!list(value, 32) || !value.every(tab =>
    exact(tab, ['id', 'gameId', 'vehicleId', 'vehicleName', 'nodeIds']) &&
    identifier(tab.id) && identifier(tab.gameId) && boundedText(tab.vehicleId, 256) &&
    tab.vehicleId.trim() === tab.vehicleId && text(tab.vehicleName) &&
    list(tab.nodeIds, 338) && tab.nodeIds.every(identifier)
  )) return 'Use bounded vehicle tabs with a selected vehicle and known graph nodes.';

  const tabs = value as ProfileVehicleTab[];
  if (new Set(tabs.map(tab => tab.id)).size !== tabs.length ||
      new Set(tabs.map(tab => `${tab.gameId}\0${tab.vehicleId}`)).size !== tabs.length) {
    return 'Use each vehicle only once in a profile.';
  }

  const owners = new Map<string, string>();
  for (const tab of tabs) {
    if (gameIds.length !== 1 || !gameIds.includes(tab.gameId)) {
      return 'Vehicle tabs require their single selected game context.';
    }
    for (const nodeId of tab.nodeIds) {
      if (!nodeIds.has(nodeId) || owners.has(nodeId)) {
        return 'Vehicle tab node is unknown, duplicated or belongs to another tab.';
      }
      owners.set(nodeId, tab.id);
    }
  }

  const activeOutputs = (tabId?: string) =>
    desktops.filter(output => !owners.has(output.id) || owners.get(output.id) === tabId);
  if (!desktopOutputsValid(activeOutputs()) || tabs.some(tab => !desktopOutputsValid(activeOutputs(tab.id)))) {
    return 'Use one Keyboard block and one Mouse block with a shared output scope in each active vehicle combination.';
  }
  return '';
}

function wirePoint(value: unknown): value is WirePoint {
  return exact(value, ['x', 'y']) && coordinate(value.x) && coordinate(value.y);
}

function validWireRoute(row: unknown, bindingIds: ReadonlySet<string>): boolean {
  if (!object(row) || Object.keys(row).some(key => !['bindingId', 'points', 'handles', 'automatic'].includes(key)) ||
      (Object.hasOwn(row, 'automatic') && typeof row.automatic !== 'boolean') ||
      !identifier(row.bindingId) || !bindingIds.has(row.bindingId)) return false;

  const { points } = row;
  if (!list(points, 128) || points.length < 2 || !points.every(wirePoint) || !orthogonalSegments(points)) return false;
  if (!Object.hasOwn(row, 'handles')) return true;

  const { handles } = row;
  if (!list(handles, 32) || !handles.every(wirePoint) || (row.automatic && handles.length)) return false;
  return new Set(handles.map(handle => `${handle.x}/${handle.y}`)).size === handles.length &&
    handles.every(handle => profileWireHandleOnRoute(handle, points));
}

export function profileDocumentError(value: unknown): string {
  let encoded: string;
  try { encoded = JSON.stringify(value); } catch { return 'Profile must be JSON data.'; }
  if (!encoded || new TextEncoder().encode(encoded).length > MAX_PROFILE_BYTES) return 'Use a profile no larger than 512 KiB.';
  if (!exact(value, ['schemaVersion', 'id', 'name', 'revision', 'eligibility', 'resources', 'bindings', 'processingNodes', 'virtualOutputs', 'visibility', 'overrides', 'companionAssignments', 'editor',...(object(value)&&Object.hasOwn(value,'desktopOutputs')?['desktopOutputs']:[]),...(object(value)&&Object.hasOwn(value,'vehicleTabs')?['vehicleTabs']:[])])) return 'Use the unified portable profile document without local assignments or legacy fields.';
  if (value.schemaVersion !== PROFILE_SCHEMA_VERSION || !uuid(value.id) || !text(value.name) || !whole(value.revision, 1, Number.MAX_SAFE_INTEGER)) return 'Choose a supported profile schema, canonical UUID, name and revision.';
  if (!exact(value.eligibility, ['gameIds']) || !list(value.eligibility.gameIds, 32) || !value.eligibility.gameIds.every(identifier) || new Set(value.eligibility.gameIds).size !== value.eligibility.gameIds.length) return 'Choose unique logical game identifiers.';
  if (!list(value.resources, 64) || !value.resources.every(row => exact(row, [...labelKeys, 'kind', 'required', 'ports']) && nodeLabel(row) && ['device', 'companion', 'game', 'debug-controller'].includes(String(row.kind)) && typeof row.required === 'boolean' && ports(row.ports))) return 'Use valid logical resources and typed ports.';
  for (const resource of value.resources as ProfileResource[]) if (resource.kind === 'debug-controller') { const error = debugControllerError(resource); if (error) return error; }
  if (!list(value.processingNodes, 256) || !value.processingNodes.every(row => exact(row, [...labelKeys, 'operation', 'inputs', 'outputs',...(object(row)&&Object.hasOwn(row,'draft')?['draft']:[])]) && nodeLabel(row) && operation(row.operation) && ports(row.inputs) && ports(row.outputs) && (!Object.hasOwn(row,'draft') || row.inputs.length>0 && processingDraftValid(row.draft,row.operation)) && ((row.operation as ProfileOperation).kind !== 'script' || row.inputs.length >= 1 && row.inputs.length <= 32 && row.outputs.length >= 1 && row.outputs.length <= 16))) return 'Use supported processing nodes and typed ports.';
  if (!list(value.virtualOutputs, 16) || !value.virtualOutputs.every(row => exact(row, [...labelKeys, 'required', 'ports', 'layout']) && nodeLabel(row) && typeof row.required === 'boolean' && ports(row.ports) && layout(row.layout))) return 'Use valid logical virtual outputs.';
  const desktops=Object.hasOwn(value,'desktopOutputs')?value.desktopOutputs:[];
  if(!list(desktops,Object.hasOwn(value,'vehicleTabs')?66:2)||!desktops.every(desktopOutput))return 'Use Keyboard and Mouse blocks with one exact typed action per input port.';
  if(!Object.hasOwn(value,'vehicleTabs')&&!desktopOutputsValid(desktops as ProfileDesktopOutput[]))return 'Use one Keyboard block and one Mouse block with a shared output scope.';
  if(value.processingNodes.length+desktops.reduce<number>((sum,row)=>sum+(row as ProfileDesktopOutput).actions.length,0)>256)return 'Desktop actions and processing nodes together support at most 256 definitions.';
  const nodes = [...value.resources, ...value.processingNodes, ...value.virtualOutputs,...desktops] as (ProfileResource | ProfileProcessingNode | ProfileVirtualOutput | ProfileDesktopOutput)[];
  const nodeIds = new Set(nodes.map(row => row.id));
  if (nodeIds.size !== nodes.length) return 'Graph node identifiers must be unique.';
  if (Object.hasOwn(value, 'vehicleTabs')) {
    const error = vehicleTabsError(value.vehicleTabs, value.eligibility.gameIds, nodeIds, desktops);
    if (error) return error;
  }
  if (nodes.reduce((sum, row) => sum + ('ports' in row ? row.ports.length : row.inputs.length + row.outputs.length), 0) > 1024) return 'Use at most 1024 graph ports.';
  if (!list(value.bindings, 512) || !value.bindings.every(row => exact(row, ['id', 'from', 'to']) && identifier(row.id) && endpoint(row.from) && endpoint(row.to)) || new Set(value.bindings.map(row => (row as ProfileBinding).id)).size !== value.bindings.length) return 'Use unique bindings with logical graph endpoints.';
  if (!list(value.visibility, 64) || !value.visibility.every(row => exact(row, ['resourceId', 'mode']) && identifier(row.resourceId) && ['visible', 'hidden-while-active'].includes(String(row.mode)))) return 'Use logical visibility policies.';
  if (!list(value.overrides, 64) || !value.overrides.every(row => exact(row, ['resourceId', 'enabled']) && identifier(row.resourceId) && typeof row.enabled === 'boolean')) return 'Use bounded logical runtime overrides.';
  if (!list(value.companionAssignments, 64) || !value.companionAssignments.every(row => exact(row, ['resourceId', 'publicationHash',...(object(row)&&Object.hasOwn(row,'panelId')?['panelId']:[])]) && identifier(row.resourceId) && (!Object.hasOwn(row,'panelId')||typeof row.panelId==='string'&&/^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$/.test(row.panelId)) && typeof row.publicationHash === 'string' && /^sha256:[0-9a-f]{64}$/.test(row.publicationHash))) return 'Use logical companion panel assignments.';
  if (!object(value.editor) || !Object.hasOwn(value.editor, 'positions') || !Object.hasOwn(value.editor, 'viewport') || Object.keys(value.editor).some(key => !['positions', 'viewport', 'groups', 'collapsedPortGroups', 'arrowStyle', 'wireRoutes'].includes(key)) || !list(value.editor.positions, 336) || !value.editor.positions.every(row => exact(row, ['nodeId', 'x', 'y']) && identifier(row.nodeId) && nodeIds.has(row.nodeId) && coordinate(row.x) && coordinate(row.y)) || new Set(value.editor.positions.map(row => (row as {nodeId:string}).nodeId)).size !== value.editor.positions.length || !exact(value.editor.viewport, ['x', 'y', 'zoom']) || !coordinate(value.editor.viewport.x) || !coordinate(value.editor.viewport.y) || !finite(value.editor.viewport.zoom) || value.editor.viewport.zoom < 0.1 || value.editor.viewport.zoom > 4) return 'Use bounded editor positions and viewport.';
  if (Object.hasOwn(value.editor,'arrowStyle') && value.editor.arrowStyle !== 'smooth' && value.editor.arrowStyle !== 'orthogonal') return 'Choose smooth or orthogonal arrows.';
  const wireRoutes = Object.hasOwn(value.editor,'wireRoutes') ? value.editor.wireRoutes : [];
  const bindingIds = new Set((value.bindings as ProfileBinding[]).map(binding=>binding.id));
  if (!list(wireRoutes, 512) || !wireRoutes.every(row => validWireRoute(row, bindingIds)) ||
      new Set(wireRoutes.map(row => (row as ProfileWireRoute).bindingId)).size !== wireRoutes.length) {
    return 'Use unique bounded orthogonal paths and reroute points for existing connections.';
  }
  const groups = Object.hasOwn(value.editor, 'groups') ? value.editor.groups : [];
  if (!list(groups, 32) || !Array.from(groups).every(row => object(row) && ['id', 'name', 'members'].every(key => Object.hasOwn(row,key)) && Object.keys(row).every(key => ['id','name','members','bounds'].includes(key)) && identifier(row.id) && text(row.name) && list(row.members, 336) && Array.from(row.members).every(member => identifier(member) && nodeIds.has(member)) && (!Object.hasOwn(row,'bounds') || exact(row.bounds,['x','y','width','height']) && coordinate(row.bounds.x) && coordinate(row.bounds.y) && finite(row.bounds.width) && finite(row.bounds.height) && row.bounds.width >= 328 && row.bounds.height >= 300 && row.bounds.width <= 2_001_000 && row.bounds.height <= 2_001_000)) || new Set(groups.map(row => (row as ProfileEditorGroup).id)).size !== groups.length) return 'Use at most 32 named editor groups with bounded frames and existing block members.';
  const framedGroups = groups.filter(row => (row as ProfileEditorGroup).bounds).map(row => (row as ProfileEditorGroup).bounds!);
  if (framedGroups.some((bounds,index) => framedGroups.slice(index+1).some(other => bounds.x < other.x+other.width && bounds.x+bounds.width > other.x && bounds.y < other.y+other.height && bounds.y+bounds.height > other.y))) return 'Editor groups cannot overlap.';
  const members = groups.flatMap(row => (row as ProfileEditorGroup).members);
  if (new Set(members).size !== members.length) return 'Each block can belong to only one editor group.';
  const collapsed = Object.hasOwn(value.editor, 'collapsedPortGroups') ? value.editor.collapsedPortGroups : [];
  if (!list(collapsed, 1008) || !Array.from(collapsed).every(row => exact(row, ['nodeId', 'group']) && identifier(row.nodeId) && nodeIds.has(row.nodeId) && typeof row.group === 'string' && ['outputs', 'inputs', 'actions'].includes(row.group)) || new Set(collapsed.map(row => { const pair=row as {nodeId:string;group:string}; return `${pair.nodeId}/${pair.group}`; })).size !== collapsed.length) return 'Use unique collapsed port categories for existing blocks.';
  return '';
}
function freeze<T>(value: T): DeepReadonly<T> {
  if (value && typeof value === 'object') { for (const child of Object.values(value)) freeze(child); Object.freeze(value); }
  return value as DeepReadonly<T>;
}
export function validProfileSummaries(value: unknown): value is ProfileSummary[] {
  return list(value, MAX_PROFILES) && value.length > 0 && value.every(summary => exact(summary, ['id', 'name', 'revision', 'isDefault', 'semanticHash',...(object(summary)&&Object.hasOwn(summary,'gameIds')?['gameIds']:[])]) && uuid(summary.id) && text(summary.name) && whole(summary.revision, 1, Number.MAX_SAFE_INTEGER) && summary.isDefault === (summary.id === DEFAULT_PROFILE_ID) && typeof summary.semanticHash === 'string' && /^sha256:[0-9a-f]{64}$/.test(summary.semanticHash) && (!Object.hasOwn(summary,'gameIds')||list(summary.gameIds,32)&&summary.gameIds.every(identifier)&&new Set(summary.gameIds).size===summary.gameIds.length)) && new Set(value.map(summary => (summary as ProfileSummary).id)).size === value.length && value.some(summary => (summary as ProfileSummary).id === DEFAULT_PROFILE_ID);
}
/** Saved display metadata only; it cannot substitute for an applied snapshot. */
export function captureProfileSummaries(value: unknown): DeepReadonly<ProfileSummary[]> {
  if (!validProfileSummaries(value)) throw new Error('Native saved profile summaries are malformed. Refresh the profile list.');
  return freeze(clone(value));
}
/** This immutable library projection is metadata, never permission to prune. */
export function captureProfilePublicationReferences(value: unknown): DeepReadonly<ProfilePublicationReferences> {
  const digest = (value: unknown): value is string => typeof value === 'string' && /^sha256:[0-9a-f]{64}$/.test(value);
  if (!exact(value, ['schemaVersion', 'libraryFingerprint', 'hashes']) || value.schemaVersion !== 1 || !digest(value.libraryFingerprint)
    || !list(value.hashes, MAX_PROFILES * 64) || !value.hashes.every(digest) || value.hashes.some((hash, index, hashes) => index > 0 && String(hashes[index - 1]) >= String(hash)))
    throw new Error('Native profile publication references are unavailable or malformed. Preserve retained snapshots.');
  return freeze(clone(value as ProfilePublicationReferences));
}
/** Local pins are separate from portable JSON and complete for every assigned resource. */
export function profileDocumentAssignmentsError(document: ProfileDocument, assignments: unknown): string {
  const error = profileAssignmentsError(assignments);
  if (error) return error;
  for (const assignment of assignments as ProfileLocalAssignment[]) {
    const resource = document.resources.find(resource => resource.id === assignment.resourceId);
    if (!resource || resource.ports.length !== assignment.ports.length || !resource.ports.every(port => assignment.ports.some(expected => expected.profilePortId === port.id))) return 'Local assignments must pin every declared port of an existing logical resource exactly.';
  }
  return '';
}
/** Capture native session state without sharing mutable document or transport objects. */
export function captureProfileSession(session: ProfileSession): DeepReadonly<ProfileSession> {
  return freeze(clone(session));
}
