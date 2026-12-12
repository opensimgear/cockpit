import test from 'node:test';
import assert from 'node:assert/strict';
import {UiPreferences,UI_KEYS,validateUiValue,uiPreference,uiPreferences} from './ui-preferences.ts';
function native(){
 const entries=Object.fromEntries(UI_KEYS.map(key=>[key,{revision:0,value:null}])),writes=[];
 return {entries,writes,read:async()=>structuredClone({entries}),write:async(key,expected,value)=>{
  writes.push({key,expected,value:structuredClone(value)});if(entries[key].revision!==expected)throw Error('revision conflict');entries[key]={revision:expected+1,value:structuredClone(value)};return structuredClone(entries[key]);
 }};
}
test('text size defaults to 100 and only the five supported percentages survive restart', async () => {
  const disk = native(), store = new UiPreferences(disk);
  assert.equal(store.get('text-size').value, 100);
  await store.hydrate();
  assert.equal(store.get('text-size').value, 100);
  for (const size of [90, 100, 110, 120, 130]) {
    await store.save('text-size', size);
    const restarted = new UiPreferences(disk);
    assert.ok(await restarted.hydrate());
    assert.equal(restarted.get('text-size').value, size);
  }
  for (const invalid of [80, 95, 105, 110.5, 140, '100', null, false]) {
    await assert.rejects(store.save('text-size', invalid), /invalid/);
  }
  assert.equal(disk.writes.length, 5);
  store.applyObservation('text-size', {ready: true, revision: '6', value: 110});
  assert.equal(store.get('text-size').value, 110);
});

test('native hydration completes before saves and restores all preferences at exact revisions',async()=>{
 const disk=native();disk.entries.theme={revision:4,value:true};disk.entries['devices-mode']={revision:2,value:'topology'};
 const store=new UiPreferences(disk);assert.equal(store.get('theme').ready,false);await assert.rejects(store.save('theme',false),/Refresh/);assert.equal(disk.writes.length,0);
 assert.equal(await store.hydrate(),true);assert.equal(store.get('theme').value,true);assert.equal(store.get('devices-mode').value,'topology');assert.equal(store.get('canvas-styling').value.cornerRadius,24);
 await store.save('theme',false);assert.deepEqual(disk.writes,[{key:'theme',expected:4,value:false}]);const restarted=new UiPreferences(disk);await restarted.hydrate();assert.equal(restarted.get('theme').value,false);assert.equal(restarted.get('theme').revision,5);
});
test('two windows conflict without overwriting a newer commit and refresh is required before retry',async()=>{
 const disk=native(),first=new UiPreferences(disk),second=new UiPreferences(disk);await Promise.all([first.hydrate(),second.hydrate()]);await first.save('theme',true);
 await assert.rejects(second.save('theme',false),/revision conflict/);assert.equal(disk.entries.theme.value,true);assert.equal(second.get('theme').ready,false);assert.match(second.get('theme').error,/Refresh/);await assert.rejects(second.save('theme',false),/Refresh/);
 await second.changed('theme',1);assert.equal(second.get('theme').value,true);await second.save('theme',false);assert.equal(disk.entries.theme.revision,2);
});
test('values and subscribers advance only after commit and in-flight duplicate saves are rejected',async()=>{
 const disk=native();let release;const original=disk.write;disk.write=async(...args)=>{await new Promise(resolve=>release=resolve);return original(...args);};
 const store=new UiPreferences(disk);await store.hydrate();const seen=[];const unsubscribe=store.subscribe('theme',entry=>seen.push(entry));const pending=store.save('theme',true);
 assert.equal(store.get('theme').value,false);assert.equal(store.get('theme').busy,true);await assert.rejects(store.save('theme',false),/Wait/);release();await pending;assert.equal(store.get('theme').value,true);assert.equal(store.get('theme').busy,false);
 unsubscribe();const length=seen.length;await store.changed('theme',1);assert.equal(seen.length,length);assert.equal(disk.writes.length,1);
});
test('database failure and malformed or uncertain acknowledgements preserve displayed values and block blind retry',async()=>{
 for(const write of [async()=>{throw Error('busy');},async()=>({revision:99,value:true}),async()=>({revision:1,value:'bad'}),async()=>({revision:1,value:false})]){
  const disk=native();disk.write=write;const store=new UiPreferences(disk);await store.hydrate();await assert.rejects(store.save('theme',true));assert.equal(store.get('theme').value,false);assert.equal(store.get('theme').ready,false);assert.equal(store.get('theme').busy,false);assert.match(store.get('theme').error,/could not be saved/);
 }
});
test('incomplete, corrupt or inaccessible native snapshots never fall back to browser storage or permit saves',async()=>{
 for(const read of [async()=>{throw Error('corrupt SQL');},async()=>({entries:{}}),async()=>null,async()=>{const disk=native();disk.entries.theme.revision=-1;return disk.read();},async()=>{const disk=native();disk.entries.theme.value='invalid';return disk.read();}]){
  const store=new UiPreferences({read,write:async()=>{throw Error('must not write');}});assert.equal(await store.hydrate(),false);assert.match(store.get('theme').error,/could not be loaded/);await assert.rejects(store.save('theme',true),/Refresh/);
 }
});
test('cross-window events refresh shared revisions and stale events cannot rewind state',async()=>{
 const disk=native(),store=new UiPreferences(disk);await store.hydrate();disk.entries['devices-mode']={revision:3,value:'topology'};await store.changed('devices-mode',3);assert.equal(store.get('devices-mode').value,'topology');
 disk.entries['devices-mode']={revision:2,value:'list'};await store.hydrate();assert.equal(store.get('devices-mode').revision,3);assert.equal(store.get('devices-mode').value,'topology');
 await store.changed('devices-mode',2);await store.changed('unknown',10);await store.changed('theme',NaN);
});
test('an event overtaking an old in-flight read triggers another read and never loses the new revision',async()=>{
 const disk=native(),store=new UiPreferences(disk);await store.hydrate();let release;const read=disk.read;disk.read=async()=>{const snapshot=await read();await new Promise(resolve=>release=resolve);return snapshot;};
 const pending=store.hydrate();while(!release)await new Promise(resolve=>setImmediate(resolve));assert.equal(store.hydrate(),pending);disk.entries.theme={revision:1,value:true};disk.read=read;const changed=store.changed('theme',1);release();await Promise.all([pending,changed]);assert.equal(store.get('theme').value,true);
});
test('a delayed successful save never publishes an older value after a newer native edit', async () => {
  const disk = native();
  const store = new UiPreferences(disk);
  await store.hydrate();
  const reply = Promise.withResolvers();
  disk.write = () => reply.promise;
  const pending = store.save('theme', true);
  disk.entries.theme = { revision: 2, value: false };
  await store.changed('theme', 2);

  const seen = [];
  const unsubscribe = store.subscribe('theme', entry => seen.push(entry));
  reply.resolve({ revision: 1, value: true });
  const result = await pending;
  unsubscribe();
  assert.equal(result.revision, 2);
  assert.equal(result.value, false);
  assert.equal(seen[0].busy, true);
  assert.equal(seen.at(-1).busy, false);
  for (const entry of seen) {
    assert.equal(entry.revision, 2);
    assert.equal(entry.value, false);
    assert.equal(entry.ready, true);
  }
});

test('inventory invalidations share the pending read and retry only for a newer revision', async () => {
  const disk = native();
  const pending = Promise.withResolvers();
  const latest = { revision: 2, value: { components: [{ id: 'stick' }], forgotten: {} } };
  let inventoryReads = 0, fullReads = 0;
  disk.readRemembered = async () => ++inventoryReads === 1 ? pending.promise : latest;
  disk.read = async () => { fullReads++; throw Error('Unexpected full snapshot'); };
  const store = new UiPreferences(disk);
  const announce = revision => store.applyObservation('remembered', { ready: true, revision });

  announce('1');
  announce('2');
  assert.equal(inventoryReads, 1);
  pending.resolve({ revision: 1, value: null });
  await new Promise(setImmediate);
  assert.equal(store.get('remembered').revision, 2);
  assert.deepEqual(store.get('remembered').value, latest.value);
  assert.equal(store.get('remembered').ready, true);
  announce('2');
  announce('1');
  await new Promise(setImmediate);
  assert.equal(inventoryReads, 2);
  assert.equal(fullReads, 0);
  assert.equal(disk.writes.length, 0);
});

test('stream loss cancels a stale inventory retry until the next live notification', async () => {
  const disk = native();
  const pending = Promise.withResolvers();
  let reads = 0;
  disk.readRemembered = async () => ++reads === 1 ? pending.promise : { revision: 2, value: null };
  const store = new UiPreferences(disk);
  const event = { ready: true, revision: '2' };
  store.applyObservation('remembered', event);
  store.observationError('remembered', 'offline');
  pending.resolve({ revision: 1, value: null });
  await new Promise(setImmediate);
  assert.equal(reads, 1);
  assert.equal(store.get('remembered').ready, false);
  assert.equal(store.get('remembered').error, 'offline');

  store.applyObservation('remembered', event);
  await new Promise(setImmediate);
  assert.equal(reads, 2);
  assert.equal(store.get('remembered').ready, true);
  assert.equal(store.get('remembered').revision, 2);
  assert.equal(store.get('remembered').error, '');
});

test('one subscriber cannot corrupt the next subscriber’s settings or block commit notifications', async () => {
  const disk = native();
  const store = new UiPreferences(disk);
  await store.hydrate();
  const seen = [];
  const stopBroken = store.subscribe('tray', entry => {
    if (!entry.revision) return;
    entry.value.closeToTray = false;
    throw Error('Failed to redraw');
  });
  const stopHealthy = store.subscribe('tray', entry => seen.push(entry));
  const value = { closeToTray: true, minimizeToTray: true };
  await store.save('tray', value);
  assert.deepEqual(seen.at(-1).value, value);
  assert.equal(seen.at(-1).busy, false);
  assert.deepEqual(store.get('tray').value, value);
  stopHealthy();
  stopBroken();
  const count = seen.length;
  await store.save('tray', { ...value, closeToTray: false });
  assert.equal(seen.length, count);
  assert.equal(disk.writes.length, 2);
});

test('a mismatched structured acknowledgement requires refresh before a safe retry', async () => {
  const disk = native();
  const store = new UiPreferences(disk);
  await store.hydrate();
  const write = disk.write;
  const key = 'canvas-navigation';
  disk.write = async () => ({ revision: 1, value: { wheelAction: 'pan' } });
  await assert.rejects(store.save(key, { wheelAction: 'zoom' }), /different value/);
  assert.equal(store.get(key).value.wheelAction, 'pan');
  assert.equal(store.get(key).ready, false);
  disk.write = write;
  await assert.rejects(store.save(key, { wheelAction: 'zoom' }), /Refresh/);
  assert.equal(disk.writes.length, 0);
  await store.hydrate([key]);
  await store.save(key, { wheelAction: 'zoom' });
  assert.equal(disk.writes.length, 1);
  assert.equal(store.get(key).value.wheelAction, 'zoom');
});
test('preview storage is session memory and cannot silently switch authority after an edit',async()=>{
 const preview=new UiPreferences();assert.equal(await preview.hydrate(),true);await preview.save('theme',true);assert.throws(()=>preview.connect(native()),/already initialized/);assert.equal(new UiPreferences().get('theme').value,false);
 const connected=new UiPreferences();connected.connect(native());assert.equal(connected.get('theme').ready,false);assert.throws(()=>connected.connect(native()),/already initialized/);await connected.hydrate();
 const theme=uiPreference('theme'),seen=[];const stop=theme.subscribe(value=>seen.push(value));await theme.save(true);assert.equal(theme.get().value,true);assert.equal(uiPreferences.get('theme').value,true);stop();
});
test('typed preference validation rejects unknown fields and malformed values before writes',()=>{
 const styling={arrowStyle:'orthogonal',cornerRadius:0};assert.deepEqual(validateUiValue('canvas-styling',styling),styling);assert.deepEqual(validateUiValue('remembered',{components:[],forgotten:{}}),{components:[],forgotten:{}});
 for(const [key,value] of [['theme','true'],['devices-mode','grid'],['canvas-navigation',{wheelAction:'other'}],['canvas-navigation',{wheelAction:'pan',extra:true}],['canvas-styling',{...styling,cornerRadius:101}],['canvas-styling',{...styling,cornerRadius:NaN}],['canvas-styling',{...styling,collapseParallelWires:false}],['remembered',[]],['remembered',{components:new Array(1025),forgotten:{}}],['remembered',{components:[],forgotten:new Array(1)}]])assert.throws(()=>validateUiValue(key,value),/invalid/);
 assert.equal(validateUiValue('game-process-events',false),false);assert.equal(validateUiValue('game-process-events',true),true);assert.throws(()=>validateUiValue('game-process-events','true'),/invalid/);
});

test('game process event opt-in defaults off and persists through the shared revisioned preference store',async()=>{
 const disk=native(),store=new UiPreferences(disk);assert.equal(store.get('game-process-events').value,false);await store.hydrate();
 await store.save('game-process-events',true);assert.deepEqual(disk.writes,[{key:'game-process-events',expected:0,value:true}]);
 const restarted=new UiPreferences(disk);await restarted.hydrate();assert.equal(restarted.get('game-process-events').value,true);assert.equal(restarted.get('game-process-events').revision,1);
});

test('Assistant tool activity defaults off and follows persisted and observed revisions',async()=>{
 const disk=native(),store=new UiPreferences(disk);assert.equal(store.get('assistant-tool-calls').value,false);await store.hydrate();
 await store.save('assistant-tool-calls',true);assert.deepEqual(disk.writes,[{key:'assistant-tool-calls',expected:0,value:true}]);
 const restarted=new UiPreferences(disk);await restarted.hydrate();assert.equal(restarted.get('assistant-tool-calls').value,true);
 restarted.applyObservation('assistant-tool-calls',{ready:true,revision:'2',value:false});assert.equal(restarted.get('assistant-tool-calls').value,false);
 assert.throws(()=>validateUiValue('assistant-tool-calls','true'),/invalid/);
});

test('Assistant permission mode restores each saved choice with exact revisions',async()=>{
 const disk=native(),store=new UiPreferences(disk);assert.equal(store.get('assistant-permission-mode').value,'ask');await store.hydrate();
 for(const [index,mode] of ['yolo','auto','ask'].entries()){
  await store.save('assistant-permission-mode',mode);
  const restarted=new UiPreferences(disk);await restarted.hydrate();assert.equal(restarted.get('assistant-permission-mode').value,mode);assert.equal(restarted.get('assistant-permission-mode').revision,index+1);
 }
 store.applyObservation('assistant-permission-mode',{ready:true,revision:'4',value:'yolo'});assert.equal(store.get('assistant-permission-mode').value,'yolo');
 for(const value of [true,'YOLO','off',{},null])assert.throws(()=>validateUiValue('assistant-permission-mode',value),/invalid/);
});

test('observations validate canonical safe revisions and isolate unavailable owners without querying',async()=>{
 const disk=native(),store=new UiPreferences(disk);await store.hydrate();let reads=0;disk.read=async()=>{reads++;throw Error('must not query');};
 store.applyObservation('theme',{ready:true,revision:'3',value:true});assert.equal(store.get('theme').revision,3);assert.equal(store.get('theme').value,true);
 store.applyObservation('theme',{ready:true,revision:'2',value:false});assert.equal(store.get('theme').value,true);
 store.applyObservation('tray',{ready:false,error:'SQLite row unavailable'});assert.equal(store.get('tray').ready,false);assert.match(store.get('tray').error,/SQLite/);assert.equal(store.get('theme').ready,true);
 for(const revision of ['03','-1','1e2','9007199254740992','18446744073709551616',3]){
  store.applyObservation('theme',{ready:true,revision,value:false});assert.equal(store.get('theme').ready,false);assert.equal(store.get('theme').revision,3);
 }
 store.applyObservation('theme',{ready:true,revision:'9007199254740991',value:true});assert.equal(store.get('theme').revision,Number.MAX_SAFE_INTEGER);assert.equal(store.get('theme').ready,true);
 store.applyObservation('theme',{ready:true,revision:'9007199254740991',value:'bad'});assert.equal(store.get('theme').ready,false);
 store.applyObservation('remembered',{ready:true,revision:'1',value:null});assert.equal(store.get('remembered').revision,0);
 store.observationError('unknown','ignored');assert.equal(reads,0);
});

test('stream loss fences delayed bootstrap and save completions until fresh observed evidence',async()=>{
 const disk=native();let release;const original=disk.read;disk.read=async()=>{const snapshot=await original();await new Promise(resolve=>release=resolve);return snapshot;};
 const store=new UiPreferences(disk);const reading=store.hydrate();while(!release)await new Promise(setImmediate);
 store.applyObservation('theme',{ready:true,revision:'5',value:true});store.observationError('tray','lost');release();await reading;
 assert.equal(store.get('theme').revision,5);assert.equal(store.get('theme').value,true);assert.equal(store.get('tray').ready,false);
 let commit;disk.write=async()=>{await new Promise(resolve=>commit=resolve);return {revision:6,value:false};};
 const saving=store.save('theme',false);while(!commit)await new Promise(setImmediate);store.observationError('theme','connection lost');commit();await saving;
 assert.equal(store.get('theme').ready,false);assert.equal(store.get('theme').revision,5);assert.equal(store.get('theme').busy,false);
 store.applyObservation('theme',{ready:true,revision:'6',value:false});assert.equal(store.get('theme').ready,true);assert.equal(store.get('theme').revision,6);
});

test('a bootstrap read failure cannot disable a newer successful stream baseline',async()=>{
 let fail;const store=new UiPreferences({read:async()=>{await new Promise(resolve=>fail=resolve);throw Error('old read failed');},write:async()=>{throw Error('unused');}});
 const reading=store.hydrate();store.applyObservation('theme',{ready:true,revision:'1',value:true});fail();await reading;
 assert.equal(store.get('theme').ready,true);assert.equal(store.get('theme').value,true);assert.equal(store.get('tray').ready,false);
});

test('a rejected pending save cannot disable newer coherent stream evidence',async()=>{
 const disk=native(),store=new UiPreferences(disk);await store.hydrate();let rejectSave;
 disk.write=async()=>new Promise((_resolve,reject)=>{rejectSave=reject;});
 const saving=store.save('theme',true);const rejected=assert.rejects(saving,/revision conflict/);
 assert.equal(store.get('theme').busy,true);
 store.applyObservation('theme',{ready:true,revision:'1',value:false});
 assert.equal(store.get('theme').busy,true);rejectSave(Error('revision conflict'));await rejected;
 assert.equal(store.get('theme').ready,true);assert.equal(store.get('theme').revision,1);assert.equal(store.get('theme').value,false);
 assert.equal(store.get('theme').error,'');assert.equal(store.get('theme').busy,false);
});
