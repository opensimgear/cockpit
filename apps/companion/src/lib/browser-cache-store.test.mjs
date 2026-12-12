import assert from 'node:assert/strict';
import test from 'node:test';
import { browserCacheStore } from './companion-cache.ts';

// Deliver request success separately from transaction completion. A browser may
// still abort the transaction (e.g. at quota) after put() has succeeded.
function storage() {
  const values = new Map();
  let endWrite;
  let closed = false;
  const db = {
    objectStoreNames: { contains: () => false },
    createObjectStore() {},
    close() { closed = true; },
    transaction() {
      const tx = {
        objectStore: () => ({
          get(key) {
            const request = { result: values.get(key) };
            queueMicrotask(() => {
              request.onsuccess();
              tx.oncomplete();
            });
            return request;
          },
          put(value, key) {
            const request = {};
            queueMicrotask(() => {
              request.onsuccess();
              endWrite = event => {
                if (event === 'oncomplete') values.set(key, value);
                tx[event]();
              };
            });
            return request;
          },
        }),
      };
      return tx;
    },
  };
  return {
    open() {
      const request = { result: db };
      queueMicrotask(() => {
        request.onupgradeneeded();
        request.onsuccess();
      });
      return request;
    },
    async finish(event) {
      await new Promise(resolve => setImmediate(resolve));
      const finish = endWrite;
      endWrite = undefined;
      finish(event);
    },
    upgrade() { db.onversionchange(); },
    isClosed() { return closed; },
  };
}

test('offline storage resolves only on commit and releases the database on version change', async () => {
  const factory = storage();
  const store = browserCacheStore(factory);
  assert.equal(await store.read(), undefined);
  const pending = store.write('verified library');
  await factory.finish('oncomplete');
  await pending;
  assert.equal(await store.read(), 'verified library');
  factory.upgrade();
  assert.equal(factory.isClosed(), true);
});

for (const event of ['onabort', 'onerror']) {
  test(`offline storage rejects ${event} after a successful request and keeps prior data`, async () => {
    const factory = storage();
    const store = browserCacheStore(factory);
    const original = store.write('earlier panel');
    await factory.finish('oncomplete');
    await original;

    const rejected = assert.rejects(store.write('replacement panel'), /commit failed/);
    await factory.finish(event);
    await rejected;
    assert.equal(await store.read(), 'earlier panel');
  });
}

test('offline storage reports blocked and failed database opens', async () => {
  for (const [event, message] of [['onblocked', /blocked/], ['onerror', /Cannot open/]]) {
    const store = browserCacheStore({
      open() {
        const request = {};
        queueMicrotask(() => request[event]());
        return request;
      },
    });
    await assert.rejects(store.read(), message);
  }
});
