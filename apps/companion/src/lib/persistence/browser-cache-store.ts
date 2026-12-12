import type { CacheStore } from '../companion-cache.ts';

/** IndexedDB commits one bounded library atomically; private credentials never enter this store. */
export function browserCacheStore(factory: IDBFactory | undefined = globalThis.indexedDB): CacheStore {
  let database: Promise<IDBDatabase> | undefined;
  function open() {
    return database ??= new Promise<IDBDatabase>((resolve, reject) => {
      if (!factory) {
        reject(new Error('Durable offline storage is unavailable'));
        return;
      }
      const request = factory.open('opensimgear-companion-publications', 1);
      request.onupgradeneeded = () => {
        if (!request.result.objectStoreNames.contains('cache')) request.result.createObjectStore('cache');
      };
      request.onerror = () => reject(new Error('Cannot open offline panel storage'));
      request.onblocked = () => reject(new Error('Offline storage is blocked by another app window'));
      request.onsuccess = () => {
        request.result.onversionchange = () => request.result.close();
        resolve(request.result);
      };
    });
  }

  async function transaction<T>(
    mode: IDBTransactionMode,
    action: (store: IDBObjectStore) => IDBRequest<T>,
  ): Promise<T> {
    const db = await open();
    return new Promise<T>((resolve, reject) => {
      const tx = db.transaction('cache', mode);
      const request = action(tx.objectStore('cache'));
      let result: T;
      // A successful put can still be rolled back until the transaction commits.
      request.onsuccess = () => { result = request.result; };
      tx.oncomplete = () => resolve(result);
      tx.onerror = tx.onabort = () => reject(new Error('Offline storage commit failed; available space may be exhausted'));
    });
  }

  return {
    read: () => transaction('readonly', store => store.get('library')),
    write: async value => { await transaction('readwrite', store => store.put(value, 'library')); },
  };
}
