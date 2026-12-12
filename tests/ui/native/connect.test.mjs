import assert from 'node:assert/strict';
import { EventEmitter } from 'node:events';
import test from 'node:test';
import { nativeConnector, nativePages } from './connect.mjs';

const targets = [
  ['worker', 'http://localhost:1420', 'worker'],
  ['page', 'http://elsewhere.invalid', 'foreign'],
  ['page', 'http://tauri.localhost/profile-activation-window', 'activation'],
  ['page', 'http://localhost:1420/profile-progress', 'progress'],
  ['page', 'http://127.0.0.1:1420/main', 'main'],
].map(([type, url, id]) => ({ type, url, webSocketDebuggerUrl: 'ws://fixture/' + id }));

function fixture(page, { raw = false, env = {}, listings = targets, open = 'open', redact } = {}) {
  const requests = [], sockets = [];
  class Socket extends EventEmitter {
    sent = [];
    readyState = 0;
    constructor(endpoint, options) {
      super();
      this.endpoint = endpoint;
      this.options = options;
      sockets.push(this);
      if (open) queueMicrotask(() => {
        if (open === 'open') this.readyState = 1;
        this.emit(open, new Error('test socket error'));
      });
    }
    addEventListener(event, callback, options) {
      if (options?.once) this.once(event, callback);
      else this.on(event, callback);
    }
    send(data) { this.sent.push(JSON.parse(data)); }
    close() { this.readyState = 3; this.emit('close'); }
    reply(value) {
      const data = JSON.stringify(value);
      this.emit('message', raw ? Buffer.from(data) : { data });
    }
  }
  const connect = nativeConnector(page, {
    env, redact, WebSocket: Socket, RawSocket: raw ? Socket : undefined,
    async fetch(url, { signal }) {
      requests.push(url);
      assert.ok(signal instanceof AbortSignal);
      return { json: async () => listings };
    },
  });
  return { connect, requests, sockets };
}

const cases = [
  // page, Playwright socket, chosen window, discovery port, request timeout
  ['profile', true, 'activation', 9222, 12000],
  ['message', true, 'activation', 9222, 12000],
  ['paletteDrag', true, 'activation', 9222, 12000],
  ['panelSwitch', true, 'activation', 9222, 90000],
  ['overview', false, 'progress', 9227, 20000],
  ['routing', false, 'progress', 9222, 20000],
  ['wiring', false, 'progress', 9222, 12000],
  ['offline', false, 'progress', 9222, 20000],
  ['imageCache', true, 'progress', 9222, 30000],
  ['panelSave', true, 'progress', 9222, 120000],
  ['serialHeartbeat', true, 'activation', 9222, 10000],
  ['usbRecovery', true, 'main', 9222, 10000],
];

for (const [name, raw, target, port, timeout] of cases) {
  test(`${name} selects its original dev page and expires requests at ${timeout}ms`, async t => {
    t.mock.timers.enable({ apis: ['setTimeout'] });
    const h = fixture(nativePages[name], { raw });
    const client = await h.connect();
    assert.deepEqual(h.requests, [`http://127.0.0.1:${port}/json/list`]);
    const socket = h.sockets[0];
    assert.equal(socket.endpoint, 'ws://fixture/' + target);
    if (raw) assert.deepEqual(socket.options, { handshakeTimeout: 8000 });
    const result = client.evaluate('42');
    t.mock.timers.tick(timeout - 1);
    socket.reply({ id: socket.sent[0].id, result: { result: { value: 42 } } });
    assert.equal(await result, 42);

    const expired = assert.rejects(client.evaluate('43'), /timed out/);
    t.mock.timers.tick(timeout);
    await expired;
    socket.reply({ id: socket.sent[1].id, result: { result: { value: 43 } } });
    client.close();
    assert.equal(socket.readyState, 3);
  });
}

test('direct, always-list and discovery-only fixtures handle host overrides differently', async () => {
  const env = { OSG_NATIVE_PAGE_WS: 'ws://override/page', OSG_NATIVE_CDP_URL: 'http://fixture:18080' };
  const direct = fixture(nativePages.profile, { raw: true, env });
  (await direct.connect()).close();
  assert.deepEqual(direct.requests, []);
  assert.equal(direct.sockets[0].endpoint, env.OSG_NATIVE_PAGE_WS);
  const eager = fixture(nativePages.message, { raw: true, env, listings: [] });
  (await eager.connect()).close();
  assert.deepEqual(eager.requests, ['http://fixture:18080/json/list']);
  assert.equal(eager.sockets[0].endpoint, env.OSG_NATIVE_PAGE_WS);

  const only = fixture(nativePages.panelSave, { raw: true, env });
  (await only.connect()).close();
  assert.deepEqual(only.requests, ['http://fixture:18080/json/list']);
  assert.equal(only.sockets[0].endpoint, 'ws://fixture/progress');
  const absent = fixture(nativePages.imageCache, { raw: true, listings: targets.slice(0, 3) });
  await assert.rejects(absent.connect(), /CDP enabled/);
  assert.equal(absent.sockets.length, 0);
});

test('WebView calls serialize arguments, correlate reordered replies and collect runtime errors', async () => {
  const h = fixture(nativePages.overview);
  const client = await h.connect(), socket = h.sockets[0];
  const fn = (name, value) => ({ name, value });
  const result = client.evaluate(fn, 'control', 4);
  const other = client.send('Runtime.enable');
  const [evaluation, enable] = socket.sent;
  assert.equal(evaluation.method, 'Runtime.evaluate');
  assert.deepEqual(evaluation.params, {
    expression: `(${fn.toString()})(...["control",4])`, returnByValue: true, awaitPromise: true,
  });
  socket.reply({ method: 'Runtime.exceptionThrown', params: { exceptionDetails: { text: 'page exception' } } });
  socket.reply({ id: enable.id, result: { ok: true } });
  socket.reply({ id: evaluation.id, result: { result: { value: { name: 'control', value: 4 } } } });
  assert.deepEqual(await other, { ok: true });
  assert.deepEqual(await result, { name: 'control', value: 4 });
  assert.deepEqual(client.errors, [{ text: 'page exception' }]);
  client.close();
});

for (const [name, raw] of [['paletteDrag', true], ['wiring', false]]) {
  test(`${name} forwards notifications and redacts both protocol and evaluation exceptions`, async () => {
    const h = fixture(nativePages[name], { raw, redact: text => text.replace('private', 'removed') });
    const client = await h.connect(), socket = h.sockets[0], events = [];
    client.on('Page.loadEventFired', event => events.push(event));
    const failed = assert.rejects(client.send('Page.enable'), /removed command/);
    socket.reply({ method: 'Page.loadEventFired', params: { timestamp: 5 } });
    socket.reply({ id: socket.sent[0].id, error: { message: 'private command' } });
    await failed;
    assert.deepEqual(events, [{ timestamp: 5 }]);
    const rejected = assert.rejects(client.evaluate('run()'), /removed exception/);
    assert.equal(socket.sent[1].params.expression, 'run()');
    const exception = raw ? { description: 'private exception' } : { value: 'private exception' };
    socket.reply({ id: socket.sent[1].id, result: { exceptionDetails: { exception } } });
    await rejected;
    client.close();
  });
}

test('disconnect rejects outstanding work on either transport and offline windows reject future commands', async () => {
  for (const [name, raw] of [['message', true], ['offline', false]]) {
    const h = fixture(nativePages[name], { raw });
    const client = await h.connect(), socket = h.sockets[0];
    const pending = [client.send('Page.enable'), client.evaluate('read()')].map(call => assert.rejects(call, /closed/));
    socket.close();
    await Promise.all(pending);
    if (!raw) await assert.rejects(client.send('Runtime.enable'), /window is closed/);
    assert.equal(socket.sent.length, 2);
  }
});

test('native startup preserves connection failures and the WebView handshake deadline', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const raw = fixture(nativePages.imageCache, { raw: true, open: 'error' });
  await assert.rejects(raw.connect(), /test socket error/);
  const debug = fixture(nativePages.profile, { raw: true, open: 'error' });
  await assert.rejects(debug.connect(), /debugging connection failed/);
  const offline = fixture(nativePages.offline, { open: 'error' });
  await assert.rejects(offline.connect(), /test socket error/);
  assert.equal(offline.sockets[0].readyState, 3);
  const blocked = fixture(nativePages.routing, { open: false });
  const handshake = assert.rejects(blocked.connect(), /connection timed out/);
  await new Promise(resolve => setImmediate(resolve));
  t.mock.timers.tick(8000);
  await handshake;
});
