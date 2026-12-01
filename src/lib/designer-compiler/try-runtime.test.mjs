import test from 'node:test';
import assert from 'node:assert/strict';
import { compileWidget } from '../../../packages/widget-compiler/src/compiler.ts';
import { createToggleSource } from '../../../packages/widget-compiler/src/seeds.ts';
import { createCompiledPanel, panelControlValue } from '../../../packages/widget-runtime/src/panel.ts';
import { newCompiledDraft } from '../compiled-companion-library.ts';
import { executeTryTask } from './try-runtime.ts';

async function widgetBundle() {
  return compileWidget(createToggleSource(), { width: 48, height: 32, motion: false, audio: false });
}

async function panelPublication(bundle) {
  bundle ??= await widgetBundle();
  const draft = newCompiledDraft('Try runtime', 320, 320);
  draft.widgets.push({ id: 'toggle-widget', pageId: draft.pages[0].id, sourceId: 'toggle', label: 'Toggle', parameters: {}, bounds: { x: 0, y: 0, width: 0.15, height: 0.1 } });
  return createCompiledPanel({ id: 'try-panel', title: 'Try runtime', viewports: [{ pageId: draft.pages[0].id, title: 'Main', width: 320, height: 320 }] }, [
    { id: 'toggle-widget', pageId: draft.pages[0].id, label: 'Toggle', bounds: { x: 0, y: 0, width: 0.15, height: 0.1 }, bundle },
  ]);
}

test('widget try runtime advances only declared behavior events and returns local trace', async () => {
  const bundle = await widgetBundle();
  const started = await executeTryTask({ kind: 'begin', artifact: bundle });
  const stepped = await executeTryTask({ kind: 'step', artifact: bundle, snapshot: started.snapshot, events: [{ kind: 'input', event: 'activate' }], advanceMs: 20 });

  assert.equal(stepped.snapshot.nowMs, 20);
  assert.equal(stepped.result.regions.toggle['requested-state'], 'on');
  assert.equal(stepped.result.trace[0].transition, 'turn-on');
  assert.deepEqual(stepped.result.requestedOutputs[0], { widgetId: 'toggle', portId: 'toggle', value: true });
});

test('invalid try input rolls the entire step back', async () => {
  const bundle = await widgetBundle();
  const started = await executeTryTask({ kind: 'begin', artifact: bundle });
  await assert.rejects(executeTryTask({ kind: 'step', artifact: bundle, snapshot: started.snapshot, events: [
    { kind: 'input', event: 'activate' }, { kind: 'input', event: 'not-declared' },
  ], advanceMs: 5 }));
  assert.equal(started.snapshot.nowMs, 0);
  assert.equal(started.snapshot.widgets.toggle.regions['requested-state'], 'off');
});

test('panel try runtime requires a widget, exposes normalized requested controls, and honors page changes', async () => {
  const publication = await panelPublication();
  const pageId = publication.document.ui.pages[0].id;
  const begun = await executeTryTask({ kind: 'begin', artifact: publication });
  const widget = publication.document.presentation.widgets[0];
  const port = publication.document.presentation.artifacts[0].artifact.inputs[0];
  const feedback = widget.outputBindings[0].feedbackId;
  const expected = panelControlValue(publication, widget.id, port.id, true);
  const stepped = await executeTryTask({ kind: 'step', artifact: publication, snapshot: begun.snapshot, events: [
    { kind: 'input', widgetId: widget.id, event: 'activate' },
    { kind: 'feedback', channelId: feedback, sample: { status: 'fresh', value: true, provenance: 'game-confirmed', sourceKind: 'simulator' } },
  ], advanceMs: 0 });

  assert.equal(stepped.snapshot.pageId, pageId);
  assert.deepEqual(stepped.result.requestedOutputs[0], { widgetId: widget.id, ...expected });
  assert.equal(stepped.snapshot.widgets[widget.id].feedback.confirmed.status, 'fresh');
  const changedPage = await executeTryTask({ kind: 'step', artifact: publication, snapshot: stepped.snapshot, events: [{ kind: 'page', pageId }], advanceMs: 0 });
  assert.equal(changedPage.snapshot.pageId, pageId);
});

test('updating one panel channel preserves the elapsed age of other fresh channels', async () => {
  const source = structuredClone(createToggleSource());
  source.id = 'toggle-dual-feedback';
  source.behavior.signals.push({ id: 'confirmed2', source: 'feedback', type: 'boolean', initial: false, freshnessMs: 1000, requireGameConfirmed: true });
  source.behavior.signals.push({ id: 'quality2', source: 'input', type: 'enum', initial: 'unknown', values: ['fresh', 'unknown', 'stale', 'disconnected'] });
  source.behavior.signals.find(signal => signal.id === 'confirmed2').qualitySignal = 'quality2';
  source.behavior.events.push({ id: 'feedback2', updates: ['confirmed2'] });
  source.outputs.push({ id: 'confirmation2', label: 'Second confirmation', type: 'boolean', signal: 'confirmed2' });
  const bundle = await compileWidget(source, { width: 48, height: 32, motion: false, audio: false });
  const publication = await panelPublication(bundle);
  const widget = publication.document.presentation.widgets[0];
  const channels = widget.outputBindings.map(binding => publication.document.ui.feedbackWidgets.find(item => item.id === binding.feedbackId).channelId);
  const begun = await executeTryTask({ kind: 'begin', artifact: publication });
  const first = await executeTryTask({ kind: 'step', artifact: publication, snapshot: begun.snapshot, advanceMs: 0, events: [
    { kind: 'feedback', channelId: channels[0], sample: { status: 'fresh', value: true, provenance: 'game-confirmed', sourceKind: 'simulator' } },
  ] });
  const second = await executeTryTask({ kind: 'step', artifact: publication, snapshot: first.snapshot, advanceMs: 600, events: [
    { kind: 'feedback', channelId: channels[1], sample: { status: 'fresh', value: true, provenance: 'game-confirmed', sourceKind: 'simulator' } },
  ] });

  assert.equal(second.snapshot.widgets[widget.id].feedback.confirmed.sourceAgeMs, 600);
  const expired = await executeTryTask({ kind: 'step', artifact: publication, snapshot: second.snapshot, advanceMs: 400, events: [] });
  assert.equal(expired.snapshot.widgets[widget.id].values.quality, 'stale');
  assert.equal(expired.snapshot.widgets[widget.id].values.quality2, 'fresh');
});
