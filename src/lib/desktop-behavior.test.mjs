import assert from 'node:assert/strict';
import test from 'node:test';
import { desktopBehavior } from './desktop-behavior.ts';

const payload = {trayAvailable:true,trayError:null,autostartSupported:true,autostartObserved:true};
const ready = value => ({status:'ready',frame:{source:'desktop-runtime',payload:value}});

test('desktop status accepts only the native retained capability contract', () => {
  assert.deepEqual(desktopBehavior(ready(payload)), payload);
  assert.deepEqual(desktopBehavior(ready({...payload,trayAvailable:false,trayError:'Unavailable',autostartSupported:false,autostartObserved:false})),
    {...payload,trayAvailable:false,trayError:'Unavailable',autostartSupported:false,autostartObserved:false});
  const withMutableState = {...payload,closeToTray:true,autostartEnabled:true,settingsError:'stale'};
  assert.deepEqual(desktopBehavior(ready(withMutableState)), payload, 'Mutable preferences must remain owned by their existing streams');
  assert.notEqual(desktopBehavior(ready(payload)), payload, 'Detach the capability view from transport payloads');
});

test('connecting, loss and malformed status withdraw desktop control authority', () => {
  for (const status of ['connecting','lost','error']) assert.equal(desktopBehavior({...ready(payload),status}), undefined);
  assert.equal(desktopBehavior({status:'ready'}), undefined);
  assert.equal(desktopBehavior({...ready(payload),frame:{source:'other',payload}}), undefined);
  for (const value of [undefined,null,{}, {...payload,trayAvailable:1}, {...payload,trayError:1},
    {...payload,autostartSupported:null}, {...payload,autostartObserved:'true'}]) {
    assert.equal(desktopBehavior(ready(value)), undefined);
  }
});

// Run the actual compiled component script with Svelte's client reactivity.
// Markup is omitted so this regression needs no DOM implementation.
import { readFile } from 'node:fs/promises';
import vm from 'node:vm';
import ts from 'typescript';
import { compile } from 'svelte/compiler';
import * as client from 'svelte/internal/client';

async function componentHarness(native = true) {
  const file = new URL('./DesktopPreferences.svelte', import.meta.url);
  const source = (await readFile(file, 'utf8')).split('</script>')[0] + `
    capture({get preferences(){return preferences;},get loading(){return loading;},get error(){return behaviorError;}});
  </script>`;
  const { js } = compile(source, { filename:file.pathname, generate:'client' });
  const exports = {}, observations = [], requests = [], mounts = [];
  const document = new EventTarget(); document.hidden = false;
  let handlers;
  vm.runInNewContext(ts.transpileModule(js.code, {compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText, {
    exports, document, capture:value => { handlers = value; }, require(name) {
      if (name === 'svelte/internal/client') return client;
      if (name === 'svelte/internal/disclose-version') return {};
      if (name === 'svelte') return {onMount(callback){ mounts.push(callback()); },tick:async()=>client.flush()};
      if (name.endsWith('.svelte')) return {default(){}};
      if (name === './desktop-behavior') return {desktopBehavior};
      if (name === './persistence/ui-preferences') return {uiPreference:()=>({}),uiPreferences:{}};
      if (name === '@tauri-apps/api/core') return {isTauri:()=>native,invoke:async command=>requests.push(command)};
      if (name === './streams/shared') return {SharedObservations:class {
        entries = [];
        subscribe(topic, listener) {
          const entry = {topic,listener,closed:false}; observations.push(entry); this.entries.push(entry);
          listener({status:'connecting'});
        }
        close(){ for (const entry of this.entries) entry.closed = true; }
      }};
      throw Error('Unexpected import '+name);
    },
  });
  let stop;
  client.flush(() => { stop = client.effect_root(() => { client.render_effect(() => exports.default({}, {active:true})); }); });
  return {handlers,observations,requests,
    emit(topic,state){ observations.findLast(entry=>entry.topic===topic&&!entry.closed).listener(state); client.flush(); },
    hide(){ document.hidden=true; document.dispatchEvent(new Event('visibilitychange')); client.flush(); },
    close(){ mounts.forEach(stop=>stop?.()); stop(); },
  };
}

test('synchronous connecting and asynchronous ready retain one desktop subscription without IPC reads', async () => {
  const h = await componentHarness();
  try {
    assert.equal(h.observations.filter(entry=>entry.topic==='settings.desktop-behavior').length,1);
    assert.equal(h.handlers.loading,true);
    await new Promise(resolve=>setImmediate(resolve));
    h.emit('settings.desktop-behavior',ready(payload));
    assert.deepEqual(h.handlers.preferences,payload);
    assert.equal(h.handlers.loading,false);
    assert.equal(h.observations.filter(entry=>entry.topic==='settings.desktop-behavior').length,1);
    assert.equal(h.observations[0].closed,false);
    h.emit('settings.window-state',{status:'ready',frame:{source:'window-persistence',payload:{error:'disk busy'}}});
    h.emit('settings.autostart',{status:'ready',frame:{source:'desktop-autostart',payload:{enabled:false,registrationHash:'sha256:'+'a'.repeat(64),error:null}}});
    assert.equal(h.observations.length,3,'Other initial callbacks must not add reactive dependencies');
    assert.deepEqual(h.requests,[]);
    h.hide();
    assert.equal(h.handlers.preferences,undefined);
    assert.ok(h.observations.every(entry=>entry.closed));
  } finally { h.close(); }
});

test('browser General creates no native desktop status subscriptions or IPC reads', async () => {
  const h = await componentHarness(false);
  try { assert.deepEqual(h.observations,[]); assert.deepEqual(h.requests,[]); assert.equal(h.handlers.loading,false); }
  finally { h.close(); }
});
