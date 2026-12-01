import {
  createBehaviorState, nextBehaviorDeadline, reduceBehavior,
  type BehaviorFeedback, type BehaviorState, type Scalar,
} from '../../../packages/widget-runtime/src/behavior.ts';
import {
  validateCompiledArtifact, type CompiledWidgetArtifact, type CompiledWidgetBundle,
} from '../../../packages/widget-runtime/src/artifact.ts';
import {
  bundleForWidget, panelControlValue, panelFeedbackEvents, validateCompiledPanelDocument,
  type CompiledPanelPublication,
} from '../../../packages/widget-runtime/src/panel.ts';

type Entry = { id: string; artifact: CompiledWidgetArtifact };
type TrySnapshot = { version: 1; kind: 'widget' | 'panel'; pageId?: string; nowMs: number; widgets: Record<string, BehaviorState> };
type TryEvent =
  | { kind: 'input'; widgetId?: string; event: string; updates?: Record<string, Scalar> }
  | { kind: 'feedback'; widgetId?: string; channelId: string; sample: BehaviorFeedback }
  | { kind: 'page'; pageId: string };
type TryTask = { kind: 'begin'; artifact: unknown; pageId?: string } |
  { kind: 'step'; artifact: unknown; snapshot: unknown; events: TryEvent[]; advanceMs: number };

const MAX_ADVANCE_MS = 10_000;
const MAX_EVENTS = 128;
const MAX_TRACE = 256;
const MAX_OUTPUTS = 256;
const MAX_WIDGETS = 128;
const MAX_DEADLINES = 256;

function ensure(value: unknown, message: string): asserts value { if (!value) throw new Error(message); }
function plain(value: unknown, required: string[], optional: string[] = []): Record<string, any> {
  ensure(value !== null && typeof value === 'object' && !Array.isArray(value) && Object.getPrototypeOf(value) === Object.prototype, 'Expected a plain try task object.');
  const record = value as Record<string, any>;
  ensure(required.every(key => Object.hasOwn(record, key)) && Object.keys(record).every(key => required.includes(key) || optional.includes(key)), 'Unexpected or missing try task field.');
  return record;
}
function scalar(value: unknown): asserts value is Scalar {
  ensure(typeof value === 'boolean' || typeof value === 'string' && value.length <= 120 && !/[\u0000-\u001f]/.test(value) || typeof value === 'number' && Number.isFinite(value) && Math.abs(value) <= 1e9, 'Invalid try input scalar.');
}
function clone<T>(value: T): T { return JSON.parse(JSON.stringify(value)) as T; }
function validateArtifact(artifact: unknown): { kind: 'widget'; entries: Entry[] } | { kind: 'panel'; publication: CompiledPanelPublication; entries: Entry[] } {
  const candidate = artifact as Record<string, any>;
  if (candidate?.document?.presentation?.widgets) {
    const checked = validateCompiledPanelDocument(candidate.document);
    ensure(checked.ok, checked.ok ? '' : checked.error);
    const publication = { ...candidate, document: checked.value } as CompiledPanelPublication;
    const entries = checked.value.presentation.widgets.map(widget => ({ id: widget.id, artifact: checked.value.presentation.artifacts.find(item => item.hash === widget.artifactHash)!.artifact }));
    ensure(entries.length <= MAX_WIDGETS, 'Try panel exceeds its widget limit.');
    return { kind: 'panel', publication, entries };
  }
  const bundle = candidate?.artifact ? candidate as unknown as CompiledWidgetBundle : { artifact: candidate } as unknown as CompiledWidgetBundle;
  const checked = validateCompiledArtifact(bundle.artifact);
  ensure(checked.ok, checked.ok ? '' : checked.error);
  return { kind: 'widget', entries: [{ id: checked.value.id, artifact: checked.value }] };
}
function parseTask(value: unknown): TryTask {
  const task = value as Record<string, any>;
  ensure(task && typeof task === 'object' && !Array.isArray(task), 'Invalid try task.');
  if (task.kind === 'begin') {
    plain(task, ['kind', 'artifact'], ['pageId']);
    ensure(task.pageId === undefined || typeof task.pageId === 'string', 'Invalid try page ID.');
    return task as TryTask;
  }
  plain(task, ['kind', 'artifact', 'snapshot', 'events', 'advanceMs']);
  ensure(task.kind === 'step' && Array.isArray(task.events) && task.events.length <= MAX_EVENTS, 'Invalid try step.');
  ensure(Number.isSafeInteger(task.advanceMs) && task.advanceMs >= 0 && task.advanceMs <= MAX_ADVANCE_MS, 'Try time advance must be between zero and ten seconds.');
  return task as TryTask;
}
function initialSnapshot(kind: 'widget' | 'panel', entries: Entry[], pageId?: string): TrySnapshot {
  return { version: 1, kind, ...(pageId === undefined ? {} : { pageId }), nowMs: 0,
    widgets: Object.fromEntries(entries.map(entry => [entry.id, createBehaviorState(entry.artifact.behavior)])) };
}
function snapshot(value: unknown, kind: 'widget' | 'panel', entries: Entry[]): TrySnapshot {
  const item = plain(value, ['version', 'kind', 'nowMs', 'widgets'], ['pageId']);
  ensure(item.version === 1 && item.kind === kind && Number.isSafeInteger(item.nowMs) && item.nowMs >= 0, 'Invalid try snapshot.');
  ensure(kind === 'widget' ? item.pageId === undefined : typeof item.pageId === 'string', 'Invalid try snapshot page.');
  const ids = entries.map(entry => entry.id);
  plain(item.widgets, ids);
  ensure(Object.keys(item.widgets).length === ids.length, 'Try snapshot widgets do not match the compiled artifact.');
  return item as TrySnapshot;
}
function checkBehaviorResult(result: ReturnType<typeof reduceBehavior>): BehaviorState {
  ensure(!result.error, result.error ?? 'Invalid behavior input.');
  return result.state;
}
function feedbackSample(value: unknown): BehaviorFeedback {
  const sample = plain(value, ['status'], ['value', 'sourceAgeMs', 'provenance', 'sourceKind']);
  ensure(['fresh', 'unknown', 'stale', 'disconnected'].includes(sample.status), 'Invalid try feedback status.');
  ensure(sample.provenance === undefined || ['requested', 'local', 'host-accepted', 'host-submitted', 'game-confirmed'].includes(sample.provenance), 'Invalid try feedback provenance.');
  ensure(sample.sourceKind === undefined || ['simulator', 'host', 'script'].includes(sample.sourceKind), 'Invalid try feedback source kind.');
  if (sample.value !== undefined) scalar(sample.value);
  return sample as BehaviorFeedback;
}
function emptyResult(states: Record<string, BehaviorState>) {
  const regions: Record<string, Record<string, string>> = {};
  let count = 0;
  for (const [id, state] of Object.entries(states)) {
    const remaining = Math.max(0, 128 - count), selected = Object.entries(state.regions).slice(0, remaining);
    if (selected.length) regions[id] = Object.fromEntries(selected);
    count += selected.length;
    if (count === 128) break;
  }
  return { requestedOutputs: [] as Record<string, unknown>[], requestedOutputsTruncated: false, regions, regionsTruncated: Object.values(states).reduce((sum, state) => sum + Object.keys(state.regions).length, 0) > count, trace: [] as Record<string, unknown>[], traceTruncated: false };
}

/** Executes a bounded, data-only simulation. It never invokes a device or host API. */
export async function executeTryTask(taskValue: unknown): Promise<{ snapshot: unknown; result: unknown }> {
  const task = parseTask(taskValue), compiled = validateArtifact(task.artifact);
  const pageIds = compiled.kind === 'panel' ? compiled.publication.document.ui.pages.map(page => page.id) : [];
  if (task.kind === 'begin') {
    ensure(compiled.kind === 'panel' || task.pageId === undefined, 'Widget try tasks do not accept a page ID.');
    const pageId = task.pageId ?? pageIds[0];
    ensure(compiled.kind === 'widget' || pageIds.includes(pageId), 'Unknown try page.');
    const state = initialSnapshot(compiled.kind, compiled.entries, pageId);
    return { snapshot: state, result: emptyResult(state.widgets) };
  }

  const previous = snapshot(task.snapshot, compiled.kind, compiled.entries);
  const working = clone(previous), requestedOutputs: Record<string, unknown>[] = [], trace: Record<string, unknown>[] = [];
  let traceTruncated = false, requestedOutputsTruncated = false;
  const byId = new Map(compiled.entries.map(entry => [entry.id, entry]));
  const addTrace = (widgetId: string, items: { event: string; atMs: number; region: string; transition: string; from: string; to: string }[]) => {
    for (const item of items) { if (trace.length < MAX_TRACE) trace.push({ widgetId, ...item }); else traceTruncated = true; }
  };
  const addOutput = (entry: Entry, portId: string, value: Scalar) => {
    if (requestedOutputs.length >= MAX_OUTPUTS) { requestedOutputsTruncated = true; return; }
    if (compiled.kind === 'panel') requestedOutputs.push({ widgetId: entry.id, ...panelControlValue(compiled.publication, entry.id, portId, value) });
    else requestedOutputs.push({ widgetId: entry.id, portId, value });
  };
    const targetTime = previous.nowMs + task.advanceMs;
    ensure(Number.isSafeInteger(targetTime), 'Try clock overflow.');
    for (const entry of compiled.entries) {
      if (compiled.kind === 'panel' && compiled.publication.document.presentation.widgets.find(widget => widget.id === entry.id)?.pageId !== working.pageId) continue;
      let state = working.widgets[entry.id], deadlineCount = 0;
      while (true) {
        const deadline = nextBehaviorDeadline(entry.artifact.behavior, state);
        if (deadline === undefined || deadline > targetTime) break;
        ensure(++deadlineCount <= MAX_DEADLINES, 'Try deadline work exceeded.');
        const tick = reduceBehavior(entry.artifact.behavior, state, { type: 'tick', nowMs: deadline });
        state = checkBehaviorResult(tick); addTrace(entry.id, tick.trace);
        for (const effect of tick.effects) if (effect.type === 'emit') addOutput(entry, effect.port, effect.value);
      }
      if (state.nowMs !== targetTime) {
        const tick = reduceBehavior(entry.artifact.behavior, state, { type: 'tick', nowMs: targetTime });
        state = checkBehaviorResult(tick); addTrace(entry.id, tick.trace);
        for (const effect of tick.effects) if (effect.type === 'emit') addOutput(entry, effect.port, effect.value);
      }
      working.widgets[entry.id] = state;
    }
    working.nowMs = targetTime;

    for (const raw of task.events) {
      const event = raw as Record<string, any>;
      if (event?.kind === 'page') {
        plain(event, ['kind', 'pageId']);
        ensure(compiled.kind === 'panel' && pageIds.includes(event.pageId), 'Unknown try page.');
        if (working.pageId !== event.pageId) {
          working.pageId = event.pageId;
          for (const entry of compiled.entries) if (compiled.publication.document.presentation.widgets.find(widget => widget.id === entry.id)?.pageId === event.pageId) {
            working.widgets[entry.id] = createBehaviorState(entry.artifact.behavior, working.nowMs);
          }
        }
        continue;
      }
      if (event?.kind === 'input') {
        plain(event, ['kind', 'event'], ['widgetId', 'updates']);
        ensure(typeof event.event === 'string' && /^[A-Za-z][A-Za-z0-9_-]{0,63}$/.test(event.event), 'Invalid try behavior event.');
        const widgetId = compiled.kind === 'panel' ? event.widgetId : event.widgetId ?? compiled.entries[0].id;
        ensure(typeof widgetId === 'string' && byId.has(widgetId), 'Unknown try widget.');
        ensure(compiled.kind !== 'panel' || typeof event.widgetId === 'string', 'Panel input requires a widget ID.');
        const entry = byId.get(widgetId)!;
        if (compiled.kind === 'panel') ensure(compiled.publication.document.presentation.widgets.find(widget => widget.id === widgetId)?.pageId === working.pageId, 'Try input widget is not on the active page.');
        const updates = event.updates === undefined ? {} : plain(event.updates, [], Object.keys(event.updates));
        for (const value of Object.values(updates)) scalar(value);
        const result = reduceBehavior(entry.artifact.behavior, working.widgets[widgetId], { type: 'event', event: event.event, nowMs: working.nowMs, updates });
        working.widgets[widgetId] = checkBehaviorResult(result);
        addTrace(widgetId, result.trace);
        for (const effect of result.effects) if (effect.type === 'emit') addOutput(entry, effect.port, effect.value);
        continue;
      }
      plain(event, ['kind', 'channelId', 'sample']);
      ensure(event.kind === 'feedback' && typeof event.channelId === 'string', 'Invalid try feedback event.');
      const sample = feedbackSample(event.sample);
      let targets: { entry: Entry; updates: { event: string; feedback: Record<string, BehaviorFeedback> }[] }[];
      if (compiled.kind === 'panel') {
        targets = compiled.entries.filter(entry => compiled.publication.document.presentation.widgets.find(widget => widget.id === entry.id)?.pageId === working.pageId &&
          compiled.publication.document.presentation.widgets.find(widget => widget.id === entry.id)?.outputBindings.some(binding => compiled.publication.document.ui.feedbackWidgets.find(channel => channel.id === binding.feedbackId)?.channelId === event.channelId)).map(entry => {
          const widget = compiled.publication.document.presentation.widgets.find(item => item.id === entry.id)!;
          const samples: Record<string, BehaviorFeedback> = {};
          for (const binding of widget.outputBindings) {
            const channel = compiled.publication.document.ui.feedbackWidgets.find(item => item.id === binding.feedbackId)!;
            const output = entry.artifact.outputs.find(item => item.id === binding.portId)!;
            const stateSample = working.widgets[entry.id].feedback[output.signal];
            if (stateSample) {
              const { receivedAtMs, ...rest } = stateSample;
              rest.sourceAgeMs = Math.min(86_400_000, (rest.sourceAgeMs ?? 0) + Math.max(0, Math.floor(working.nowMs - receivedAtMs)));
              samples[channel.channelId] = rest;
            }
          }
          samples[event.channelId] = sample;
          return { entry, updates: panelFeedbackEvents(compiled.publication, entry.id, samples) };
        });
        ensure(targets.length > 0, 'Unknown or inactive panel feedback channel.');
      } else {
        const entry = compiled.entries[0];
        const signal = entry.artifact.behavior.signals.find(item => item.id === event.channelId && item.source === 'feedback');
        ensure(signal, 'Unknown widget feedback signal.');
        const candidates = entry.artifact.behavior.events.filter(item => item.updates?.includes(signal.id));
        ensure(candidates.length === 1, 'Widget feedback signal has no unique behavior event.');
        targets = [{ entry, updates: [{ event: candidates[0].id, feedback: { [signal.id]: sample } }] }];
      }
      for (const target of targets) for (const update of target.updates) {
        const result = reduceBehavior(target.entry.artifact.behavior, working.widgets[target.entry.id], { type: 'event', event: update.event, nowMs: working.nowMs, feedback: update.feedback });
        working.widgets[target.entry.id] = checkBehaviorResult(result);
        addTrace(target.entry.id, result.trace);
        for (const effect of result.effects) if (effect.type === 'emit') addOutput(target.entry, effect.port, effect.value);
      }
    }
    const result = emptyResult(working.widgets);
    result.requestedOutputs.push(...requestedOutputs);
    result.requestedOutputsTruncated = requestedOutputsTruncated;
    result.trace.push(...trace);
    result.traceTruncated = traceTruncated;
    return { snapshot: working, result };
}
