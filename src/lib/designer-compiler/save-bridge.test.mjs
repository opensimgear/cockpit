import test from 'node:test';
import assert from 'node:assert/strict';
import { handleDesignerSave } from './save-bridge.ts';
test('native request contains no caller-provided draft and consumes only its ticket',async()=>{
 const calls=[],ticket={kind:'prepare',editorId:'visible'};
 const invoke=async(command,args)=>{calls.push({command,args});return command==='designer_editor_take_save'?ticket:undefined;};
 await handleDesignerSave('request',invoke,async value=>{assert.equal(value,ticket);return {artifactHash:'compiled'};});
 assert.deepEqual(calls,[{command:'designer_editor_take_save',args:{requestId:'request'}},{command:'designer_editor_save_result',args:{requestId:'request',result:{artifactHash:'compiled'}}}]);
});
test('expired tickets do nothing and failures return bounded errors without a result',async()=>{
 let applied=false;await handleDesignerSave('gone',async()=>null,async()=>{applied=true;});assert.equal(applied,false);
 const calls=[];await handleDesignerSave('bad',async(command,args)=>{calls.push({command,args});return {};},async()=>{throw Error('x'.repeat(1000));});
 assert.equal(calls[1].args.error.length,512);assert.equal(calls[1].args.result,null);
});

test('mounted connection dispatches trusted save events and disposes pending listeners',async()=>{
 const {connectDesignerSave}=await import('./save-bridge.ts');
 let callback,stops=0,saves=0;const calls=[];
 const native={enabled:()=>true,listen:async fn=>{callback=fn;return ()=>stops++;},invoke:async(command,args)=>{calls.push({command,args});return command==='designer_editor_take_save'?{kind:'prepare'}:undefined;}};
 const stop=connectDesignerSave(async()=>{saves++;return {artifactHash:'hash'};},native);
 await Promise.resolve();assert.equal(typeof callback,'function');callback({payload:{requestId:'live'}});for(let i=0;i<8;i++)await Promise.resolve();
 assert.equal(saves,1);assert.equal(calls.at(-1).command,'designer_editor_save_result');
 stop();await Promise.resolve();assert.equal(stops,1);callback({payload:{requestId:'late'}});await Promise.resolve();assert.equal(saves,1);
 assert.equal(typeof connectDesignerSave(async()=>{}),'function');
});

test('disconnect while taking a native ticket fails closed and failed registration is contained',async()=>{
 const {connectDesignerSave}=await import('./save-bridge.ts');
 let callback,release;const calls=[];
 const native={enabled:()=>true,listen:async fn=>{callback=fn;return ()=>{};},invoke:async(command,args)=>{calls.push({command,args});if(command==='designer_editor_take_save')return new Promise(resolve=>release=resolve);}};
 const stop=connectDesignerSave(async()=>{throw Error('must not save after unmount');},native);
 await Promise.resolve();callback({payload:{requestId:'pending'}});stop();release({kind:'save'});for(let i=0;i<8;i++)await Promise.resolve();
 assert.match(calls.at(-1).args.error,/no longer mounted/);
 const failed=connectDesignerSave(async()=>{}, {...native,listen:async()=>{throw Error('unavailable');}});failed();
 const disabled=connectDesignerSave(async()=>{}, {...native,enabled:()=>false});disabled();
 await Promise.resolve();await Promise.resolve();
});
