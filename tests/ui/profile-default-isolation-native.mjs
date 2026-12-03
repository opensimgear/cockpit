import assert from 'node:assert/strict';
import {resolve} from 'node:path';
import test from 'node:test';
import {nativePage, until} from '../../scripts/reactive/cdp.mjs';

test('native Default and its edited duplicate keep separate saved and applied graphs', {
  skip: process.env.OSG_PROFILE_DEFAULT_ISOLATION_NATIVE !== '1',
  timeout: 60000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE, 'Use an isolated native database.');
  const page = await nativePage();
  const invoke = (command, args = {}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  const request = (command, fields = {}) => invoke('gateway_request',{
    request:{command,...fields,clientId:'default-isolation-native'},
  });
  const state = async (command, fields = {}) => {
    const reply = await request(command,fields);
    assert.equal(reply.ok,true,`${command}: ${reply.error}`);
    return reply.state;
  };
  const profiles = async (command, fields) => (await state(command,fields)).profiles;
  const read = async id => (await profiles('profile_get',{id})).document;
  const status = async () => (await profiles('profile_status')).profileSession;
  const apply = async (document, expectedActiveOwner) => {
    const {profileSession} = await profiles('profile_apply',{
      id:document.id,expectedRevision:document.revision,expectedActiveOwner,
    });
    assert.equal(profileSession.state,'running');
    assert.equal(profileSession.owner.profileId,document.id);
    assert.equal(profileSession.owner.gameId,null);
    assert.equal(profileSession.appliedSnapshot.revision,document.revision);
    return profileSession;
  };

  try {
    await until(()=>page.evaluate('typeof window.__TAURI_INTERNALS__?.invoke === "function"'));
    const storage = await invoke('persistence_status');
    assert.equal(resolve(storage.path).toLowerCase(),resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    assert.equal((await status()).owner,null);
    const developmentExamples = new Set([
      '00000000-0000-4000-8000-000000000100',
      '00000000-0000-4000-8000-000000000101',
      'f592a7b4-6f39-4267-a8f9-b46fbe4ff91a',
    ]);
    const {profiles:seeded} = await profiles('profile_list');
    for (const example of seeded.filter(entry => !entry.isDefault)) {
      assert.ok(developmentExamples.has(example.id),'Unexpected custom profile in the isolated database.');
      await profiles('profile_delete',{id:example.id,expectedRevision:example.revision});
    }
    const {profiles:library} = await profiles('profile_list');
    assert.equal(library.length,1);
    assert.equal(library[0].isDefault,true);

    const original = await read(library[0].id);
    assert.deepEqual(original.virtualOutputs,[]);
    assert.deepEqual(original.visibility,[]);
    const activeDefault = await apply(original,null);
    const {document:copy} = await profiles('profile_duplicate',{
      id:original.id,expectedRevision:original.revision,name:'Edited Default copy',
    });
    assert.notEqual(copy.id,original.id);
    assert.deepEqual(copy.processingNodes,original.processingNodes);

    const contract = {delivery:'state',schema:{type:'boolean'},freshnessMs:1000,fallback:false};
    const constant = {
      id:'copy-constant',name:'Copy-only constant',operation:{kind:'constant',value:true},inputs:[],
      outputs:[{id:'out',name:'Out',direction:'output',contract}],
    };
    const desktopBefore = (await state('profile_desktop_status')).desktop;
    assert.equal(desktopBefore.enabled,false,'The isolated database must have desktop output disabled.');
    const unavailable = {
      ...copy,
      processingNodes:[{...constant,operation:{kind:'constant',value:false}}],
      desktopOutputs:[{id:'keyboard',name:'Required keyboard',required:true,scope:{kind:'desktop-wide'},
        ports:[{id:'hold',name:'Hold',direction:'input',contract}],actions:[{portId:'hold',action:{kind:'key-hold',key:44}}]}],
      bindings:[{id:'neutral-hold',from:{nodeId:constant.id,portId:'out'},to:{nodeId:'keyboard',portId:'hold'}}],
    };
    const {document:blocked} = await profiles('profile_editor_save',{
      document:unavailable,assignments:[],expectedRevision:copy.revision,
    });
    const {profileCompilation} = await state('profile_compile',{document:blocked,assignments:[]});
    assert.equal(profileCompilation.readiness,'blocked',JSON.stringify(profileCompilation.diagnostics));
    assert.ok(profileCompilation.diagnostics.some(item => item.code==='desktopBackendNotReady'));
    const rejected = await request('profile_apply',{
      id:blocked.id,expectedRevision:blocked.revision,expectedActiveOwner:activeDefault.owner,
    });
    assert.equal(rejected.ok,false,JSON.stringify(rejected.state?.profiles?.profileSession));
    assert.match(rejected.error,/Required keyboard/i);
    const afterRejection = await status();
    assert.equal(afterRejection.state,'running');
    assert.deepEqual(afterRejection.owner,activeDefault.owner);
    assert.deepEqual(afterRejection.appliedSnapshot,activeDefault.appliedSnapshot);
    const desktopAfter = (await state('profile_desktop_status')).desktop;
    assert.deepEqual(desktopAfter.runtime?.backend?.runs ?? [],[]);
    const {document:edited} = await profiles('profile_editor_save',{
      document:{...copy,revision:blocked.revision,processingNodes:[...copy.processingNodes,constant]},
      assignments:[],expectedRevision:blocked.revision,
    });
    assert.notEqual(edited.revision,blocked.revision);
    assert.deepEqual((await read(copy.id)).processingNodes.at(-1),constant);
    assert.deepEqual(await read(original.id),original);
    const afterEdit = await status();
    assert.deepEqual(afterEdit.owner,activeDefault.owner);
    assert.deepEqual(afterEdit.appliedSnapshot,activeDefault.appliedSnapshot);

    const activeCopy = await apply(edited,activeDefault.owner);
    assert.notEqual(activeCopy.appliedSnapshot.semanticHash,activeDefault.appliedSnapshot.semanticHash);
    const returnedDefault = await apply(original,activeCopy.owner);
    assert.deepEqual(returnedDefault.appliedSnapshot,activeDefault.appliedSnapshot);
    assert.deepEqual(await read(original.id),original);

    await profiles('profile_stop');
    assert.equal((await status()).owner,null);
    await profiles('profile_delete',{id:edited.id,expectedRevision:edited.revision});
    assert.deepEqual((await profiles('profile_list')).profiles,library);
  } finally {
    page.close();
  }
});
