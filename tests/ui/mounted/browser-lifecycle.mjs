import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { canonicalWidget } from '@opensimgear/widget-runtime/artifact';
import { componentPage, expect, render } from './browser.mjs';
import { togglePanel } from './toggle-panel.mjs';

// The browser socket accepts 16 KiB messages. Exercise the normal transfer
// protocol for the compiled panel so the renderer receives real verified pixels.
function sendPanel(socket, reply) {
  const send = frame => socket.send(JSON.stringify(frame));
  const bytes = Buffer.from(JSON.stringify(reply));
  const sha256 = 'sha256:' + createHash('sha256').update(bytes).digest('hex');
  const id = 'panel';
  send({ type: 'transfer-start', id, bytes: bytes.length, sha256 });
  for (let offset = 0, index = 0; offset < bytes.length; offset += 7500) {
    send({ type: 'transfer-chunk', id, index: index++, base64: bytes.subarray(offset, offset + 7500).toString('base64') });
  }
  send({ type: 'transfer-end', id });
}

async function connect(t) {
  const page = await componentPage(t);
  const { document, assets, publicationHash, capabilityFingerprint } = await togglePanel();
  const publication = { canonicalDocument: canonicalWidget(document), assets, publicationHash, capabilityFingerprint };
  const saved = { companionId: 'browser', hostId: 'fixture', token: 'a'.repeat(43) };
  const requests = [];
  let assignments = [{ instanceId: 'first', publicationHash, name: 'Toggle' }];
  let events;
  await page.routeWebSocket('**/socket', socket => {
    socket.onMessage(raw => {
      const { token, ...request } = JSON.parse(String(raw));
      requests.push(request);
      const send = frame => socket.send(JSON.stringify({ ok: true, ...frame }));
      if (request.type === 'auth') {
        return send({ companionId: saved.companionId, hostId: saved.hostId, connectionId: 'primary', assignments });
      }
      if (request.type === 'presence') return send({ type: 'presence', assignments });
      if (request.type === 'open') {
        return sendPanel(socket, {
          ok: true, clientId: saved.companionId, sessionId: 'session-' + request.instanceId,
          generation: '1', controllerInstanceId: request.instanceId, publicationHash, publication,
        });
      }
      if (request.type === 'feedback-subscribe' || request.type === 'assignments-subscribe') events = socket;
      send({ type: 'ack' });
    });
  });
  await page.reload();
  await page.evaluate(async saved => {
    // Exercise the browser's direct-socket mode on a page without SharedWorker.
    Object.defineProperty(window, 'SharedWorker', { value: undefined });
    const { saveCredential } = await import('/apps/browser-companion/src/transport.ts');
    saveCredential(localStorage, saved);
  }, saved);
  await render(page, 'BrowserCompanion', {});
  const active = page.getByText('Connected · panel active', { exact: true });
  const control = page.getByRole('button', { name: 'Toggle: surface', exact: true });
  await expect(active).toBeVisible({ timeout: 12000 });
  await expect(control).toBeVisible();
  return {
    active, control, page, controlId: document.ui.controls[0].id,
    requests: type => requests.filter(value => value.type === type),
    assign(instanceId) {
      assignments = instanceId === null ? [] : [{ instanceId, publicationHash, name: 'Toggle' }];
      events.send(JSON.stringify({ ok: true, type: 'assignments-event', assignments }));
    },
  };
}

async function visibility(page, state) {
  await page.evaluate(state => {
    Object.defineProperty(document, 'visibilityState', { configurable: true, value: state });
    document.dispatchEvent(new Event('visibilitychange'));
  }, state);
}

test('a panel reassigned while hidden becomes interactive only after a neutral baseline and focus', async t => {
  const { active, control, page, controlId, requests, assign } = await connect(t);
  await visibility(page, 'hidden');
  await expect(control).toHaveCount(0);
  assign('second');
  await expect.poll(() => requests('baseline').some(row => row.sessionId === 'session-second')).toBe(true);
  await expect(page.getByText('Connected · feedback active · controls paused', { exact: true })).toBeVisible();
  assert.deepEqual(requests('open').map(row => row.instanceId), ['first', 'second']);
  const baselines = () => requests('baseline').filter(row => row.sessionId === 'session-second');
  assert.deepEqual(baselines().map(row => row.values), [{ [controlId]: false }]);
  assert.ok(requests('input').every(row => row.changes.every(change => change.value === false)));
  await expect(control).toHaveCount(0);
  await visibility(page, 'visible');
  await expect(active).toBeVisible();
  await control.click();
  await expect.poll(() => requests('input').filter(row => row.changes.some(change => change.value)).map(row => [row.sessionId, row.changes])).toEqual([
    ['session-second', [{ controlId, value: true }]],
  ]);
  assert.equal(baselines().length, 1);
});

test('removing the only assignment stops input until a new panel opens with a neutral baseline', async t => {
  const { active, control, controlId, page, requests, assign } = await connect(t);
  const presses = () => requests('input')
    .filter(row => row.changes.some(change => change.controlId === controlId && change.value))
    .map(row => row.sessionId);
  await control.click();
  await expect.poll(presses).toEqual(['session-first']);

  assign(null);
  await expect(page.getByText('No panel assigned', { exact: true }).first()).toBeVisible();
  await expect(control).toHaveCount(0);
  assert.deepEqual(presses(), ['session-first']);
  assert.deepEqual(requests('open').map(row => row.instanceId), ['first']);

  assign('replacement');
  await expect(active).toBeVisible();
  await expect(control).toBeVisible();
  assert.deepEqual(requests('open').map(row => row.instanceId), ['first', 'replacement']);
  assert.deepEqual(requests('baseline').filter(row => row.sessionId === 'session-replacement').map(row => row.values),
    [{ [controlId]: false }]);
  assert.deepEqual(presses(), ['session-first']);
  await control.click();
  await expect.poll(presses).toEqual(['session-first', 'session-replacement']);
});
