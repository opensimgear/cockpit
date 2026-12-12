import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { ProfileRulePages, captureRulesManifest, MAX_RULE_BYTES } from './profile-read-models/rule-pages.ts';

function fixture(rules, overrides = {}) {
  const bytes = new TextEncoder().encode(JSON.stringify(rules));
  const manifest = {
    id: 'sha256:' + createHash('sha256').update(bytes).digest('hex'),
    bytes: bytes.length,
    count: rules.length,
    ...overrides,
  };
  const calls = [];
  async function get(id, offset) {
    calls.push({ id, offset });
    let end = Math.min(offset + 8192, bytes.length);
    while (end < bytes.length && (bytes[end] & 0xc0) === 0x80) end--;
    const chunk = new TextDecoder().decode(bytes.subarray(offset, end));
    return { id, offset, nextOffset: end, total: bytes.length, chunk };
  }
  return { bytes, manifest, calls, get };
}

const read = (pages, item, signal = new AbortController().signal) => pages.resolve(item.manifest, signal);
const nextTurn = () => new Promise(resolve => setImmediate(resolve));

test('large UTF-8 rules reach both readers intact and cannot be changed by one reader', async () => {
  const rows = Array.from({ length: 100 }, (_, n) => ({
    name: 'rule-' + n, executable: 'C:\\' + 'é'.repeat(8000) + '\\game.exe',
  }));
  const file = fixture(rows);
  assert.ok(file.bytes.length > 1024 * 1024);
  const pages = new ProfileRulePages(file.get);
  const [first, second] = await Promise.all([read(pages, file), read(pages, file)]);
  assert.deepEqual(first, rows);
  assert.throws(() => { first[0].name = 'changed'; }, TypeError);
  assert.deepEqual(second, rows);
  const requests = file.calls.length;
  assert.ok(requests > 1);
  assert.equal(new Set(file.calls.map(call => call.offset)).size, requests);
  assert.ok(file.calls.every(call => call.id === file.manifest.id));
  assert.deepEqual(await read(pages, file), rows);
  assert.equal(file.calls.length, requests);
});

test('invalid manifests and inconsistent metadata never trigger a second fetch for the same hash', async () => {
  const file = fixture([]);
  const pages = new ProfileRulePages(file.get);
  assert.deepEqual(captureRulesManifest({ pages: file.manifest }), file.manifest);
  for (const patch of [
    { id: 'https://other' }, { id: 'sha256:ABC' }, { bytes: MAX_RULE_BYTES + 1 },
    { bytes: 1 }, { count: 513 }, { count: -1 }, { count: 0.5 },
  ]) {
    assert.throws(() => captureRulesManifest({ pages: { ...file.manifest, ...patch } }), /Invalid/);
  }
  assert.throws(() => captureRulesManifest({ pages: file.manifest, other: true }), /Invalid/);
  const first = read(pages, file);
  const conflict = { manifest: { ...file.manifest, count: 1 } };
  await assert.rejects(read(pages, conflict), /Invalid/);
  assert.deepEqual(await first, []);
  await assert.rejects(read(pages, conflict), /Invalid/);
  assert.equal(file.calls.length, 1);
});

test('a damaged page never becomes a cached answer and a valid retry succeeds', async () => {
  const cases = [
    { id: 'sha256:' + '0'.repeat(64) }, { offset: 1 }, { nextOffset: 0 },
    { nextOffset: 99 }, { total: 0 }, { chunk: 'x'.repeat(8193) },
    { chunk: '\ud800' }, { chunk: '[{"name":"other"}]' }, { unexpected: true },
  ];
  for (const patch of cases) {
    const file = fixture([{ name: 'valid' }]);
    const pages = new ProfileRulePages(async (...args) => {
      const page = await file.get(...args);
      return file.calls.length === 1 ? { ...page, ...patch } : page;
    });
    await assert.rejects(read(pages, file), /Invalid/);
    assert.equal(pages.cached(file.manifest), undefined);
    assert.deepEqual(await read(pages, file), [{ name: 'valid' }]);
    assert.equal(file.calls.length, 2);
  }
  for (const file of [fixture([{ name: 'valid' }], { count: 2 }), fixture([], { id: 'sha256:' + '0'.repeat(64) })]) {
    await assert.rejects(read(new ProfileRulePages(file.get), file), /Invalid/);
  }
});

test('canceling one of two readers leaves the other reader with the full document', async () => {
  const rows = [{ text: 'x'.repeat(20000) }];
  const file = fixture(rows);
  const hold = Promise.withResolvers();
  const pages = new ProfileRulePages(async (...args) => {
    await hold.promise;
    return file.get(...args);
  });
  const reader = new AbortController();
  const one = read(pages, file, reader.signal);
  const two = read(pages, file);
  reader.abort();
  await assert.rejects(one, /replaced/);
  hold.resolve();
  assert.deepEqual(await two, rows);
  assert.deepEqual(file.calls.map(call => call.offset), [0, 8192, 16384]);
});

test('canceling the last reader stops subsequent pages and discards late results', async () => {
  const file = fixture([{ text: 'x'.repeat(20000) }]);
  const hold = Promise.withResolvers();
  const started = Promise.withResolvers();
  const pages = new ProfileRulePages(async (id, offset, signal) => {
    started.resolve(signal);
    await hold.promise;
    return file.get(id, offset);
  });
  const reader = new AbortController();
  const reading = read(pages, file, reader.signal);
  const signal = await started.promise;
  reader.abort();
  await assert.rejects(reading, /replaced/);
  assert.ok(signal.aborted);
  hold.resolve();
  await nextTurn();
  assert.equal(file.calls.length, 1);
  assert.equal(pages.cached(file.manifest), undefined);
  await assert.rejects(read(pages, file, reader.signal), /replaced/);
  assert.equal(file.calls.length, 1);
});

test('revisiting the oldest document protects it when a third document arrives', async () => {
  const [a, b, c] = [1, 2, 3].map(id => fixture([{ id }]));
  const files = new Map([a, b, c].map(file => [file.manifest.id, file]));
  const pages = new ProfileRulePages((id, offset) => files.get(id).get(id, offset));
  // Establish recency by completing each read before starting the next one.
  for (const file of [a, b, a, c, a, c]) await read(pages, file);
  assert.deepEqual([a, b, c].map(file => file.calls.length), [1, 1, 1]);
  assert.deepEqual(await read(pages, b), [{ id: 2 }]);
  assert.equal(b.calls.length, 2);
});

test('two simultaneous loads leave later readers waiting and a canceled waiter never requests a page', async () => {
  const files = [1, 2, 3, 4].map(id => fixture([{ id }]));
  const lookup = new Map(files.map(file => [file.manifest.id, file]));
  const hold = Promise.withResolvers();
  let active = 0;
  let peak = 0;
  const requested = [];
  const pages = new ProfileRulePages(async (id, offset) => {
    requested.push(id);
    peak = Math.max(peak, ++active);
    try {
      await hold.promise;
      return await lookup.get(id).get(id, offset);
    } finally {
      active--;
    }
  });
  const cancel = new AbortController();
  const work = files.slice(0, 3).map(file => read(pages, file));
  const queued = read(pages, files[3], cancel.signal);
  await nextTurn();
  assert.equal(requested.length, 2);
  assert.equal(active, 2);
  cancel.abort();
  await assert.rejects(queued, /replaced/);
  hold.resolve();
  assert.deepEqual(await Promise.all(work), [[{ id: 1 }], [{ id: 2 }], [{ id: 3 }]]);
  assert.equal(peak, 2);
  assert.equal(requested.length, 3);
  assert.ok(!requested.includes(files[3].manifest.id));
});

test('expiry reaches the caller and the next request can obtain a fresh response', async () => {
  const file = fixture([{ id: 1 }]);
  let expired = true;
  const pages = new ProfileRulePages(async (...args) => {
    if (expired) throw Error('Immutable profile rule page expired.');
    return file.get(...args);
  });
  await assert.rejects(read(pages, file), /expired/);
  expired = false;
  assert.deepEqual(await read(pages, file), [{ id: 1 }]);
});
