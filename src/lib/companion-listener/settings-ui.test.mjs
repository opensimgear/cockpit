import assert from 'node:assert/strict';
import test from 'node:test';
import {readFile} from 'node:fs/promises';
import vm from 'node:vm';
import ts from 'typescript';
import {compile} from 'svelte/compiler';
import {render} from 'svelte/server';
import * as server from 'svelte/internal/server';
import * as svelte from 'svelte';
import {loadComponent} from '../test-component-loader.mjs';

const Switch=await loadComponent('./Switch.svelte');
const file=new URL('../CompanionListenerSettings.svelte',import.meta.url);
const original=await readFile(file,'utf8');
const source=original.replace('</script>',`
  hostState={listener:{enabled:true,configuredEnabled:true,settingsRevision:7,
    endpoint:'wss://obsolete-listener:54437',caSpkiSha256:'obsolete-fingerprint'},interfaces:['obsolete-address']};
  current=true;loaded=true;address='draft-address';port=54439;discovery=false;
  unavailable(reason);
  capture({hostState,current,loaded,address,port,discovery});
</script>`);
const {js}=compile(source,{filename:file.pathname,generate:'server'});
const code=ts.transpileModule(js.code,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText;

for (const [reason,status] of [['Companion listener settings are unavailable.','Unavailable'],['','Loading…']]) {
  test(`retired listener projection renders ${status} without stale status or identity and preserves the draft`,()=>{
    const exports={};let state;
    vm.runInNewContext(code,{exports,reason,capture:value=>{state=value;},require(name){
      if(name==='svelte/internal/server')return server;
      if(name==='svelte')return svelte;
      if(name==='./Switch.svelte')return {default:Switch};
      if(name.endsWith('.svelte'))return {default:()=>{}};
      if(name==='@tauri-apps/api/core')return {invoke:()=>assert.fail('Rendering cannot invoke native commands.')};
      if(name==='./notifications')return {notify:()=>{}};
      if(name==='./gateway')return {gatewayRequest:()=>assert.fail('Retirement cannot read a snapshot.')};
      if(name==='./streams/shared')return {SharedObservations:class{}};
      if(name==='./companion-listener/observation')return {observeCompanionListener:()=>assert.fail('Server rendering cannot subscribe.')};
      throw Error(name);
    }});
    const html=render(exports.default).body;
    assert.match(html,new RegExp(`role="status">${status}`));
    assert.doesNotMatch(html,/Listening|obsolete-listener|obsolete-fingerprint|obsolete-address/);
    assert.match(html,/aria-label="Enable companion listener"[^>]*disabled/);
    assert.equal(state.current,false);assert.equal(state.loaded,true);
    assert.equal(state.address,'draft-address');assert.equal(state.port,54439);assert.equal(state.discovery,false);
    assert.deepEqual(Object.keys(state.hostState),[]);
  });
}
