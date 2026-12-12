import test from 'node:test';
import assert from 'node:assert/strict';
import { togglePanel } from './toggle-panel.mjs';
import { createBrowserFeedback } from '../../../apps/browser-companion/src/feedback.ts';
import { componentPage, emitted, expect, render } from './browser.mjs';

test('confirmed browser feedback paints without submitting input and a user toggle updates pixels and output', async t => {
  const page = await componentPage(t);
  const publication = await togglePanel();
  const identity = {
    clientId: 'browser', sessionId: 'session', generation: '1', controllerInstanceId: 'instance',
    publicationHash: publication.publicationHash,
  };
  const ui = publication.document.ui;
  const { channelId, id: outputId } = ui.feedbackWidgets[0];
  const feedback = createBrowserFeedback();
  feedback.accept(identity, {
    version: 1, type: 'feedback', ...identity, sequence: '1', bindingGeneration: '1', mode: 'snapshot',
    bindings: [{ channelId, outputId }],
    values: [{
      channelId, outputId, status: 'fresh', value: false, provenance: 'game-confirmed',
      sourceKind: 'simulator', sourceAgeMs: 0, unit: 'boolean',
    }],
  }, ui, 0);
  await page.clock.install({ time: new Date('2026-01-01T10:00:00Z') });
  await page.clock.pauseAt(new Date('2026-01-01T10:00:01Z'));
  const props = { publication, motion: false, feedback: feedback.snapshot() };
  await render(page, 'CompiledPanel', props, ['onoutput', 'onerror']);
  const toggle = page.getByRole('button', { name: 'Toggle: surface', exact: true });
  const canvas = page.getByLabel('Toggle compiled pixels');
  await expect(toggle).toBeVisible();
  await expect(canvas).toBeVisible();
  const pixels = () => canvas.evaluate(surface => surface.toDataURL());
  const before = await pixels();
  assert.ok(before.startsWith('data:image/png;base64,'));
  assert.deepEqual(await emitted(page), []);
  await toggle.click();
  const output = value => ({ name: 'onoutput', args: [{ controlId: ui.controls[0].id, value }] });
  assert.deepEqual(await emitted(page), [output(true)]);
  assert.ok(await pixels() !== before, 'a successful press repaints the control');
  await toggle.click();
  assert.deepEqual(await emitted(page), [output(true), output(false)]);
  assert.ok(await pixels() === before, 'a second press restores the released appearance');
  await render(page, 'CompiledPanel', { ...props, interactive: false }, ['onoutput', 'onerror']);
  await expect(canvas).toBeVisible();
  await expect(toggle).toHaveCount(0);
  assert.deepEqual(await emitted(page), []);
});
