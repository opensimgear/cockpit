// Build with pnpm companion:ui:build, then node --test tests/ui/mobile-compiled-panel.mjs.
// The mobile bundle, Svelte renderer and widget player are real. Only Tauri IPC is simulated.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { preview } from 'vite';

const { chromium } = createRequire(import.meta.url)(process.env.OSG_PLAYWRIGHT_MODULE ?? 'playwright');
const transfer = JSON.parse(await readFile(new URL('../../scripts/fixtures/compiled-flight-publication.json', import.meta.url), 'utf8'));

function installBridge(transfer) {
  const instanceId = 'flight', events = new Map(), commands = [];
  const state = {
    epoch: 5, phase: 'paired', authenticationAvailable: true,
    pairedHost: { hostId: 'host-a', endpoint: 'wss://localhost', caSpkiSha256: 'host-pin', name: 'Cockpit' },
    assignments: [{ instanceId, label: 'Flight instruments' }],
  };
  const data = { ...transfer, document: JSON.parse(transfer.canonicalDocument) };
  window.bridge = { data, commands, state, emit: event => events.get(event)({ event }) };
  window.__TAURI_INTERNALS__ = {
    transformCallback(callback) { return callback; },
    async invoke(command, args) {
      if (command === 'plugin:event|listen') {
        events.set(args.event, args.handler);
        return events.size;
      }
      if (command === 'companion_lifecycle') return { invalidationEpoch: 1 };
      const request = args.request;
      if (command === 'companion_cache_request') {
        const current = JSON.parse(localStorage.getItem('nativeCache') ?? '{"revision":0,"payload":null}');
        if (request.op === 'write') {
          if (current.revision !== request.expectedRevision) throw Error('Stale cache write');
          current.payload = request.payload;
          current.revision++;
          localStorage.setItem('nativeCache', JSON.stringify(current));
        }
        return current;
      }
      if (command !== 'companion_client_request' || args.lifecycleEpoch !== 1) throw Error('Unexpected native request');
      commands.push(structuredClone(request));
      switch (request.type) {
        case 'status': return structuredClone(state);
        case 'publication':
          if (window.bridge.hold) await new Promise(resolve => { window.bridge.resume = resolve; });
          return structuredClone(data);
        case 'connect':
          state.phase = 'ready';
          state.session = { sessionId: 'session', generation: '7', controllerInstanceId: request.instanceId };
          state.publicationHash = transfer.publicationHash;
          state.feedbackRevision = 1;
          state.feedback = [{
            channelId: 'flight-channel-0', outputId: 'flight-output-0', status: 'fresh',
            value: true, sourceKind: 'simulator', sourceAgeMs: 30, provenance: 'game-confirmed', unit: 'state',
          }];
          break;
        case 'arm':
          if (state.phase !== 'ready' || request.epoch !== state.epoch) throw Error('Invalid Start');
          state.phase = 'armed';
          break;
        case 'input':
        case 'keepalive':
          if (state.phase !== 'armed' || request.epoch !== state.epoch) throw Error('Disarmed input');
          break;
        case 'feedback-resync': state.feedbackRevision++; break;
        case 'neutralize':
        case 'disconnect': state.phase = 'paired'; break;
        default: throw Error('Unexpected ' + request.type);
      }
      return { ok: true };
    },
  };
}

test('mobile v4 rendering, explicit Start, ordered widget input, lifecycle stop and cold offline reopen', { timeout: 45_000 }, async t => {
  const server = await preview({
    root: fileURLToPath(new URL('../../apps/companion', import.meta.url)),
    preview: { host: '127.0.0.1', port: 0 }, logLevel: 'error',
  });
  t.after(() => server.close());
  const browser = await chromium.launch({ headless: true, executablePath: process.env.OSG_CHROMIUM_EXECUTABLE });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 420, height: 900 }, hasTouch: true });
  page.setDefaultTimeout(7500);
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.addInitScript(installBridge, transfer);
  await page.goto(server.resolvedUrls.local[0]);
  const connect = page.getByRole('button', { name: 'Connect', exact: true });
  const start = page.locator('.preview-toggle');
  const panel = page.locator('.compiled-panel');
  const hit = panel.locator('.compiled-hit');
  const pixel = panel.locator('canvas');
  const inputs = () => page.evaluate(() => bridge.commands.filter(item => item.type === 'input'));
  // A transfer finishing after lifecycle invalidation cannot install a panel or populate the cache.
  await page.evaluate(() => { bridge.hold = true; });
  await connect.click();
  await page.waitForFunction(() => !!bridge.resume);
  await page.evaluate(() => {
    bridge.emit('companion-lifecycle-invalidated');
    bridge.hold = false;
    bridge.resume();
  });
  await page.waitForFunction(() => bridge.commands.some(item => item.type === 'neutralize'));
  await page.waitForFunction(() => !document.querySelector('.connection-actions button').disabled);
  assert.equal(await panel.count(), 0);
  assert.equal(await page.evaluate(() => localStorage.getItem('nativeCache')), null);
  assert.equal(await start.isDisabled(), true);
  await page.evaluate(() => { bridge.commands.length = 0; });
  await connect.click();
  await pixel.waitFor();
  assert.equal(await panel.getAttribute('data-publication-hash'), transfer.publicationHash);
  assert.ok(await pixel.evaluate(canvas => canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data.some(value => value > 0)));
  assert.equal(await hit.count(), 0);
  assert.match(await start.innerText(), /Start panel/);
  await page.getByRole('button', { name: 'Resync visuals' }).click();
  assert.deepEqual(await inputs(), []);
  await start.click();
  await hit.tap();
  await page.waitForFunction(() => bridge.commands.filter(item => item.type === 'input').length >= 2);
  const accepted = await inputs();
  assert.deepEqual(accepted, [
    { type: 'input', epoch: 5, changes: [{ controlId: 'flight-input-0', value: true }] },
    { type: 'input', epoch: 5, changes: [{ controlId: 'flight-input-2', value: 0.75 }] },
  ]);
  await page.waitForFunction(() => bridge.commands.some(item => item.type === 'keepalive'));
  await page.evaluate(() => bridge.emit('companion-lifecycle-invalidated'));
  await hit.waitFor({ state: 'detached' });
  await page.waitForFunction(() => bridge.commands.some(item => item.type === 'neutralize'));
  assert.equal(await start.isDisabled(), true);
  assert.deepEqual(await inputs(), accepted);
  await page.waitForFunction(() => localStorage.getItem('nativeCache') !== null);
  await page.reload();
  await page.getByRole('button', { name: 'Open offline' }).click();
  await pixel.waitFor();
  assert.equal(await panel.getAttribute('data-publication-hash'), transfer.publicationHash);
  assert.equal(await hit.count(), 0);
  assert.equal(await start.isDisabled(), true);
  assert.deepEqual(await inputs(), []);
  await page.evaluate(() => { bridge.data.assets[0].base64 = 'AAAA'; });
  await connect.click();
  await page.getByRole('alert').waitFor();
  assert.equal(await hit.count(), 0);
  assert.equal(await start.isDisabled(), true);
  assert.deepEqual(await inputs(), []);
  assert.deepEqual(errors, []);
});
