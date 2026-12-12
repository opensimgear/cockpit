import test from 'node:test';
import assert from 'node:assert/strict';
import { attachConnectionPort } from './worker-session.ts';

const identity = { clientId: 'browser', sessionId: 'session', generation: '1', publicationHash: 'hash' };

function harness(failConnect = 0, rejectFrame) {
  let clock = 0, nextTimer = 0;
  const sockets = [], received = [], timeouts = new Map();
  class Socket {
    sent = [];
    connects = 0;
    closed = false;
    constructor() { sockets.push(this); }
    async connect() {
      if (++this.connects <= failConnect) throw Error('offline');
    }
    async request(frame) {
      this.sent.push(frame);
      if (frame.type === rejectFrame) throw Error('request refused');
      if (frame.type === 'open') return { ok: true, ...identity };
      if (frame.type === 'heartbeat' || frame.type === 'feedback-resync') {
        const mode = frame.type === 'feedback-resync' ? 'snapshot' : 'delta';
        return { ok: true, type: frame.type, feedback: { mode, sequence: String(this.sent.length) } };
      }
      return { ok: true };
    }
    close() {
      this.closed = true;
      this.onclose?.();
    }
  }
  const port = {
    postMessage: message => received.push(message),
    start() {},
    close() { this.closed = true; },
  };
  attachConnectionPort(port, () => new Socket(), {
    performance: { now: () => clock, timeOrigin: 10000 },
    setTimeout(fn, delay) {
      const id = ++nextTimer;
      timeouts.set(id, { fn, at: clock + delay });
      return id;
    },
    clearTimeout: id => timeouts.delete(id),
  });
  return {
    port, sockets, received,
    setClock(value) { clock = value; },
    send(data) { return port.onmessage({ data }); },
    async tick() {
      for (const [id, { fn, at }] of [...timeouts]) {
        if (at <= clock && timeouts.delete(id)) await fn();
      }
      // A retry starts an asynchronous connect from a timer callback.
      await new Promise(resolve => setImmediate(resolve));
    },
  };
}

test('page activity is local and delayed messages cannot extend a held input', async () => {
  const h = harness();
  await h.send({ type: 'connect' });
  await h.send({ type: 'request', id: 1, frame: { type: 'open' } });
  await h.send({ type: 'request', id: 2, frame: { type: 'baseline', ...identity, values: { button: false } } });
  await h.send({ type: 'request', id: 3, frame: {
    type: 'input', ...identity, changes: [{ controlId: 'button', value: true }],
  } });
  h.setClock(900);
  await h.send({ type: 'page-activity', sentAt: 10900 });
  assert.equal(h.received.at(-1).type, 'page-activity-ack');
  assert.equal(h.sockets[0].sent.length, 3);

  h.setClock(1300);
  await h.tick();
  const inputs = () => h.sockets[0].sent.filter(frame => frame.type === 'input');
  assert.equal(inputs().length, 1);
  h.setClock(1950);
  await h.send({ type: 'page-activity', sentAt: 10925 });
  await h.tick();
  assert.deepEqual(inputs().at(-1).changes, [{ controlId: 'button', value: false }]);
});

test('worker retries after a second, pings every two seconds and stops on page close', async () => {
  const h = harness(1);
  await h.send({ type: 'connect' });
  const primary = h.sockets[0];
  h.setClock(999);
  await h.tick();
  assert.equal(primary.connects, 1);
  h.setClock(1000);
  await h.tick();
  assert.equal(primary.connects, 2);
  assert.equal(h.received.at(-1).type, 'connected');
  await h.send({ type: 'request', id: 1, frame: { type: 'auth' } });
  for (const [at, pings] of [[2999, 0], [3000, 1], [4999, 1], [5000, 2]]) {
    h.setClock(at);
    await h.tick();
    assert.equal(primary.sent.filter(frame => frame.type === 'ping').length, pings);
  }
  await h.send({ type: 'close' });
  h.setClock(7000);
  await h.tick();
  assert.equal(primary.sent.filter(frame => frame.type === 'ping').length, 2);
  assert.equal(primary.closed, true);
  assert.equal(h.port.closed, true);
  assert.equal(h.received.at(-1).type, 'closed');
});

test('worker renews without document messages and reports disconnect through the port', async () => {
  const h = harness();
  await h.send({ type: 'connect' });
  await h.send({ type: 'request', id: 1, frame: { type: 'open', instanceId: 'instance' } });
  await h.send({ type: 'request', id: 2, frame: {
    type: 'baseline', ...identity, values: { button: false }, sequence: '0',
  } });
  h.setClock(250);
  await h.tick();
  assert.equal(h.sockets[0].sent.at(-1).type, 'heartbeat');
  assert.equal(h.received.some(message => message.type === 'feedback'), false);
  await h.send({ type: 'subscribe-feedback', id: 3, frame: { type: 'feedback-subscribe' } });
  h.sockets[1].onfeedback({ type: 'feedback-event', feedback: { mode: 'snapshot', sequence: '1' } });
  const envelope = h.received.at(-1);
  assert.equal(envelope.type, 'feedback');
  assert.equal(envelope.sentAt, 10250);
  h.sockets[1].onfeedback({ type: 'feedback-event', feedback: { mode: 'delta', sequence: '2' } });
  h.setClock(500);
  await h.tick();
  assert.equal(h.received.filter(message => message.type === 'feedback').length, 1);
  await h.send({ type: 'feedback-ack', id: envelope.id });
  assert.equal(h.received.at(-1).reply.feedback.mode, 'snapshot');
  assert.equal(h.received.at(-1).sentAt, 10500);
  h.setClock(575);
  await h.send({ type: 'request', id: 4, frame: { type: 'feedback-resync', ...identity } });
  assert.equal(h.received.at(-1).type, 'result');
  assert.equal(h.received.at(-1).sentAt, 10575);
  h.sockets[0].onclose();
  assert.equal(h.port.closed, true);
  assert.equal(h.received.at(-1).type, 'closed');
});

test('duplicate connects share one attempt and closing during backoff cancels the retry', async () => {
  const h = harness(2);
  await Promise.all([h.send({ type: 'connect' }), h.send({ type: 'connect' })]);
  assert.equal(h.sockets[0].connects, 1);
  await h.send({ type: 'connect' });
  assert.equal(h.sockets[0].connects, 1);
  await h.send({ type: 'close' });
  h.setClock(1000);
  await h.tick();
  assert.equal(h.sockets[0].connects, 1);
  assert.deepEqual(h.received.map(message => message.type), ['closed']);
});

test('replacing a feedback subscription ignores late events and reports only the current disconnect', async () => {
  const h = harness();
  await h.send({ type: 'connect' });
  await h.send({ type: 'subscribe-feedback', id: 1, frame: { type: 'assignments-subscribe' } });
  const assignments = { type: 'assignments-event', assignments: [{ instanceId: 'one' }] };
  const old = h.sockets[1];
  old.onfeedback(assignments);
  assert.equal(h.received.at(-1).type, 'assignments');
  assert.deepEqual(h.received.at(-1).reply, assignments);

  await h.send({ type: 'subscribe-feedback', id: 2, frame: { type: 'feedback-subscribe' } });
  const current = h.sockets[2];
  assert.equal(old.closed, true);
  const count = h.received.length;
  old.onfeedback({ type: 'assignments-event', assignments: [] });
  old.onclose();
  assert.equal(h.received.length, count);

  current.onclose();
  assert.equal(h.received.at(-1).type, 'feedback-closed');
  assert.equal(h.sockets[0].closed, false);
  await h.send({ type: 'close' });
});

test('a failed subscription reports its request id and closes the primary connection', async () => {
  const h = harness(0, 'feedback-subscribe');
  await h.send({ type: 'connect' });
  await h.send({ type: 'subscribe-feedback', id: 17, frame: { type: 'feedback-subscribe' } });
  assert.equal(h.received.at(-2).type, 'result');
  assert.equal(h.received.at(-2).id, 17);
  assert.match(h.received.at(-2).error, /request refused/);
  assert.equal(h.received.at(-1).type, 'closed');
  assert.equal(h.sockets[0].closed, true);
  assert.equal(h.sockets[1].closed, true);
  assert.equal(h.port.closed, true);
});

test('a refused primary request leaves the connection usable for the next request', async () => {
  const h = harness(0, 'open');
  await h.send({ type: 'connect' });
  await h.send({ type: 'request', id: 5, frame: { type: 'open' } });
  assert.match(h.received.at(-1).error, /request refused/);
  assert.equal(h.received.at(-1).id, 5);
  await h.send({ type: 'request', id: 6, frame: { type: 'presence' } });
  assert.equal(h.received.at(-1).reply.ok, true);
  assert.equal(h.received.at(-1).id, 6);
  await h.send({ type: 'close' });
});

test('failed autonomous renewal stops the worker and releases all connections', async () => {
  const h = harness(0, 'heartbeat');
  await h.send({ type: 'connect' });
  await h.send({ type: 'request', id: 1, frame: { type: 'open' } });
  await h.send({ type: 'subscribe-feedback', id: 2, frame: { type: 'feedback-subscribe' } });
  h.setClock(250);
  await h.tick();
  assert.equal(h.received.at(-1).type, 'closed');
  assert.equal(h.port.closed, true);
  assert.equal(h.sockets[0].closed, true);
  assert.equal(h.sockets[1].closed, true);
  h.setClock(500);
  await h.tick();
  assert.equal(h.sockets[0].sent.filter(frame => frame.type === 'heartbeat').length, 1);
});

test('a failed resync after dropped feedback closes the stream without forwarding a partial delta', async () => {
  const h = harness(0, 'feedback-resync');
  await h.send({ type: 'connect' });
  await h.send({ type: 'request', id: 1, frame: { type: 'open' } });
  await h.send({ type: 'subscribe-feedback', id: 2, frame: { type: 'feedback-subscribe' } });
  h.sockets[1].onfeedback({ type: 'feedback-event', feedback: { mode: 'snapshot', sequence: '1' } });
  const first = h.received.at(-1);
  h.sockets[1].onfeedback({ type: 'feedback-event', feedback: { mode: 'delta', sequence: '2' } });
  await h.send({ type: 'feedback-ack', id: first.id });
  assert.equal(h.sockets[0].sent.at(-1).type, 'feedback-resync');
  assert.equal(h.received.filter(message => message.type === 'feedback').length, 1);
  assert.equal(h.received.at(-1).type, 'closed');
  assert.equal(h.port.closed, true);
});
