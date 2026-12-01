import assert from 'node:assert/strict';
import test from 'node:test';
import { openDesignerDraft } from './open-editor.ts';
import { connectDesignerOpen } from './open-bridge.ts';

const ticket = {kind:'widget',source:{kind:'saved',id:'widget'},expectedWorkspaceRevision:3,expectedLibraryRevision:7};
test('browser previews do not subscribe to native open events',()=>{connectDesignerOpen(async()=>{throw new Error('unexpected native request');})();});
function fixture() {
  let state={route:'overview',editor:undefined},applied=0;
  const dependencies={
    capture:()=>structuredClone(state),
    prepare:async()=>({workspace:{sources:[{id:'widget'}],drafts:[]},revision:3,libraryRevision:7}),
    confirm:async()=>true,
    activate:()=>{applied++;return 'new-editor';},
    rendered:async()=>({editorId:'new-editor',kind:'widget',editorRevision:0,dirty:false,busy:false}),
  };
  return {dependencies,set:value=>state=value,get applied(){return applied;}};
}
test('opens from the exact versioned source and returns its rendered editor',async()=>{
  const f=fixture();assert.equal((await openDesignerDraft(ticket,f.dependencies)).editorId,'new-editor');assert.equal(f.applied,1);
});
test('stale workspace, missing source and rejected confirmation never activate',async()=>{
  for(const patch of [{expectedWorkspaceRevision:2},{expectedLibraryRevision:6},{source:{kind:'saved',id:'missing'}}]) {
    const f=fixture();await assert.rejects(openDesignerDraft({...ticket,...patch},f.dependencies));assert.equal(f.applied,0);
  }
  const f=fixture();f.dependencies.confirm=async()=>false;await assert.rejects(openDesignerDraft(ticket,f.dependencies));assert.equal(f.applied,0);
});
test('navigation or local edits during an await reject before activation',async()=>{
  for(const phase of ['prepare','confirm']) {
    const f=fixture(),original=f.dependencies[phase];f.dependencies[phase]=async()=>{const result=await original();f.set({route:'profiles',editor:undefined});return result;};
    await assert.rejects(openDesignerDraft(ticket,f.dependencies));assert.equal(f.applied,0);
  }
});
test('an observed editor must match and be clean and idle',async()=>{
  for(const editor of [{editorId:'old',editorRevision:1,dirty:false,busy:false},{editorId:'wanted',editorRevision:2,dirty:false,busy:false},{editorId:'wanted',editorRevision:1,dirty:true,busy:false},{editorId:'wanted',editorRevision:1,dirty:false,busy:true}]) {
    const f=fixture();f.set({route:'companions',editor});await assert.rejects(openDesignerDraft({...ticket,expectedEditor:{editorId:'wanted',editorRevision:1}},f.dependencies));assert.equal(f.applied,0);
  }
});
test('clean observed and hidden editors are protected during confirmation',async()=>{
  const f=fixture(),editor={editorId:'visible',editorRevision:0,kind:'widget',dirty:false,busy:false},panel={...editor,kind:'panel',editorId:'hidden'};
  f.set({route:'companions',editor,protectedEditors:[panel,editor]});
  f.dependencies.confirm=async ids=>{assert.deepEqual(ids,['hidden','visible']);return true;};
  await openDesignerDraft({...ticket,source:{kind:'blank'},expectedEditor:{editorId:'visible',editorRevision:0}},f.dependencies);
});
test('dirty hidden editors and unobserved visible editors remain untouched',async()=>{
  for(const state of [{route:'overview',protectedEditors:[{editorId:'hidden',dirty:true}]},{route:'companions',editor:{editorId:'visible',dirty:false,busy:false}}]) {
    const f=fixture();f.set(state);await assert.rejects(openDesignerDraft(ticket,f.dependencies));assert.equal(f.applied,0);
  }
});
test('panel saved sources and blank drafts use the same guarded opening flow',async()=>{
  for(const source of [{kind:'saved',id:'panel'},{kind:'blank'}]) {
    const f=fixture();f.dependencies.prepare=async()=>({workspace:{sources:[],drafts:[{id:'panel'}]},revision:3,libraryRevision:7});
    f.dependencies.rendered=async()=>({editorId:'new-editor',kind:'panel',editorRevision:0,dirty:true,busy:false});
    assert.equal((await openDesignerDraft({...ticket,kind:'panel',source},f.dependencies)).kind,'panel');
  }
});
test('new panels honor the same twenty saved panel limit as the UI',async()=>{
  const f=fixture();f.dependencies.prepare=async()=>({workspace:{sources:[],drafts:Array.from({length:20},(_,i)=>({id:`panel-${i}`}))},revision:3,libraryRevision:7});
  await assert.rejects(openDesignerDraft({...ticket,kind:'panel',source:{kind:'blank'}},f.dependencies),/20 panels/);assert.equal(f.applied,0);
});
test('acknowledgement never accepts a different or disappeared rendered editor',async()=>{
  for(const snapshot of [undefined,{editorId:'other',kind:'widget'},{editorId:'new-editor',kind:'panel'}]) {
    const f=fixture();f.dependencies.rendered=async()=>snapshot;await assert.rejects(openDesignerDraft(ticket,f.dependencies),/no longer visible/);
  }
});
test('native opening claims the ticket, confirms protected IDs, and acknowledges rendered metadata',async()=>{
  let handler,unlistened=false;
  const snapshot={editorId:'new',editorRevision:0,kind:'widget',dirty:false,busy:false},calls=[];
  const stop=connectDesignerOpen(async(received,confirm)=>{assert.deepEqual(received,ticket);assert.equal(await confirm(['existing']),true);return snapshot;},async(command,args)=>{
    calls.push({command,args});return command==='designer_editor_take_open'?ticket:true;
  },async callback=>{handler=callback;return ()=>{unlistened=true;};});
  handler('request');await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(calls.map(call=>call.command),['designer_editor_take_open','designer_editor_confirm_open','designer_editor_open_result']);
  assert.deepEqual(calls[1].args,{requestId:'request',protectedEditorIds:['existing']});
  assert.deepEqual(calls[2].args,{requestId:'request',snapshot});stop();await Promise.resolve();assert.equal(unlistened,true);
  handler('after-stop');await Promise.resolve();assert.equal(calls.length,3);
});
test('expired tickets do nothing and opening failures produce bounded errors without snapshots',async()=>{
  for(const reason of [new Error('a'.repeat(800)),'']) {
    let handler;const replies=[];
    const stop=connectDesignerOpen(async()=>{throw reason;},async(command,args)=>{if(command==='designer_editor_take_open')return args.requestId==='expired'?null:ticket;replies.push(args);return true;},async callback=>{handler=callback;return ()=>{};});
    handler('expired');handler('failed');await new Promise(resolve=>setImmediate(resolve));
    assert.equal(replies.length,1);assert.equal(replies[0].snapshot,null);assert.ok(replies[0].error.length>0&&replies[0].error.length<=512);stop();
  }
});
