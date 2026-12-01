import test from 'node:test';
import assert from 'node:assert/strict';
import { runDesignerSave } from './save-workflow.ts';

function fixture(kind='widget') {
  let state={editorId:'editor',editorRevision:3,kind,busy:false,visible:true,artifactHash:'hash',target:{kind:'browser',motion:true,audio:false,...(kind==='widget'?{width:80,height:40}:{})}};
  const calls=[];
  const ticket={kind:'save',editorId:'editor',expectedEditorRevision:3,expectedWorkspaceRevision:2,expectedLibraryRevision:5,expectedBuild:{artifactHash:state.artifactHash,target:state.target,...(kind==='panel'?{expectedHostToken:'host'}:{})}};
  const actions={capture:()=>state,compile:async()=>{calls.push('compile');state={...state,artifactHash:'hash'};},hostToken:async()=>{calls.push('status');return 'host';},commit:async(check)=>{calls.push('validate');check();calls.push('write');return {revision:3,libraryRevision:6};},synchronize:async()=>({state:'committed'}),finish:()=>calls.push('finish')};
  return {ticket,actions,calls,get state(){return state;},patch:next=>state={...state,...next}};
}
for(const kind of ['widget','panel']) test(`${kind} Save uses pinned build and returns authoring commit separately`,async()=>{
 const f=fixture(kind);const result=await runDesignerSave(f.ticket,f.actions);
 assert.equal(result.revision,3);assert.equal(result.artifactHash,'hash');assert.equal(f.calls.includes('compile'),false);assert.equal(f.calls.at(-1),'finish');
 if(kind==='panel')assert.deepEqual(result.selection,{state:'committed'});
});
test('Prepare compiles through UI before observing panel host and never writes',async()=>{
 const f=fixture('panel');f.patch({artifactHash:undefined});f.ticket.kind='prepare';delete f.ticket.expectedBuild;
 const result=await runDesignerSave(f.ticket,f.actions);
 assert.deepEqual(f.calls,['compile','status']);assert.equal(result.expectedHostToken,'host');assert.equal(result.editorRevision,3);
});
test('Save rejects changed UUID, revision, visibility, busy, build and target',async()=>{
 for(const patch of [{editorId:'other'},{editorRevision:4},{visible:false},{busy:true},{artifactHash:'changed'},{target:{kind:'browser',motion:false,audio:false}}]){
  const f=fixture();f.patch(patch);await assert.rejects(runDesignerSave(f.ticket,f.actions));assert.equal(f.calls.includes('write'),false);
 }
 const f=fixture();delete f.ticket.expectedBuild;await assert.rejects(runDesignerSave(f.ticket,f.actions),/prepared/i);
});
test('async compile, host read and commit validation recheck the same mounted editor',async()=>{
 for(const stage of ['compile','hostToken','commit']){
  const f=fixture('panel');if(stage==='compile'){f.ticket.kind='prepare';f.patch({artifactHash:undefined});f.actions.compile=async()=>f.patch({artifactHash:'hash',editorRevision:4});}
  if(stage==='hostToken')f.actions.hostToken=async()=>{f.patch({visible:false});return 'host';};
  if(stage==='commit')f.actions.commit=async check=>{f.patch({editorRevision:4});check();throw Error('must not write');};
  await assert.rejects(runDesignerSave(f.ticket,f.actions));assert.equal(f.calls.includes('write'),false);
 }
});
test('panel Save never refreshes pinned selection and reports post-commit failures',async()=>{
 const stale=fixture('panel');stale.actions.hostToken=async()=> 'changed';await assert.rejects(runDesignerSave(stale.ticket,stale.actions),/assignments/i);
 const f=fixture('panel');f.actions.synchronize=async()=>{throw Error('network lost');};
 const result=await runDesignerSave(f.ticket,f.actions);assert.equal(result.revision,3);assert.deepEqual(result.selection,{state:'uncertain',message:'network lost'});assert.equal(f.calls.at(-1),'finish');
});

test('native target field order does not change the prepared target identity',async()=>{
 const f=fixture();f.ticket.expectedBuild.target={height:40,width:80,audio:false,motion:true,kind:'browser'};
 assert.equal((await runDesignerSave(f.ticket,f.actions)).revision,3);
});

test('Save reports the post-save revision of the same mounted panel and retains the closed widget receipt',async()=>{
 const panel=fixture('panel');panel.actions.finish=()=>({editorId:'editor',editorRevision:4});
 assert.equal((await runDesignerSave(panel.ticket,panel.actions)).editorRevision,4);
 const widget=fixture();widget.actions.finish=()=>({editorId:'underlying-panel',editorRevision:20});
 assert.equal((await runDesignerSave(widget.ticket,widget.actions)).editorRevision,3);
});
