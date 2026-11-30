import assert from 'node:assert/strict';
import test from 'node:test';
import vm from 'node:vm';
import {readFile} from 'node:fs/promises';
import ts from 'typescript';
import {compile} from 'svelte/compiler';
import * as client from 'svelte/internal/client';
import {loadModules} from './test-module-loader.mjs';
const svelte=await import(new URL('../../index-client.js',import.meta.resolve('svelte/internal/client')));

const modules=await loadModules(['./games','./game-telemetry']);
const {GameTelemetryController}=modules.get('./game-telemetry');
const filename=new URL('./GameTelemetryInspector.svelte',import.meta.url);
const source=await readFile(filename,'utf8');
const script=source.slice(0,source.indexOf('</script>'))+`
  captureTelemetry({view:()=>view,game:()=>gameId,chooseGame,activate(value){active=value;}});
</script>`;
const code=ts.transpileModule(compile(script,{filename:filename.pathname,generate:'client'}).js.code,
  {compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText;
const report=(id='dcs')=>({schemaVersion:1,games:[{id,name:id,status:'live',source:'DCS-BIOS',context:null,
  groups:[],total:0,offset:0,limit:64,channels:[]}]});
const settle=async()=>{await new Promise(resolve=>setImmediate(resolve));svelte.flushSync();};

test('telemetry observations retain the current capture between revisions',async()=>{
  let handlers;const observers=new Set(),listeners=new Map(),calls=[];
  const catalogue=[{id:'assetto-corsa',name:'Assetto Corsa',provider:'assetto-corsa',installed:true},
    {id:'dcs',name:'DCS World',provider:'dcs-bios',installed:true,integrationContext:{processVerified:true}}];
  modules.get('./games').updateGameCatalogue(catalogue);
  const document={hidden:false,addEventListener:(name,listener)=>listeners.set(name,listener),removeEventListener:name=>listeners.delete(name)};
  const exports={};
  class SharedObservations {
    subscribe(_topic,listener){this.listener=listener;observers.add(this);this.deliver();}
    subscriptionId(){return 'telemetry-session';}
    deliver(){this.listener({status:'ready'});}
    close(){observers.delete(this);}
  }
  vm.runInNewContext(code,{exports,TextEncoder,document,captureTelemetry:value=>handlers=value,
    require(name){if(name==='svelte/internal/disclose-version')return{};if(name==='svelte/internal/client')return client;if(name==='svelte')return svelte;if(modules.has(name))return modules.get(name);if(name==='./gateway')return{gatewayRequest(){throw Error('No native request expected');}};if(name==='./streams/shared')return{SharedObservations};throw Error(`Unexpected dependency ${name}`);}},
    {filename:filename.pathname});
  const controller=new GameTelemetryController({inspect:async query=>{calls.push(query);return report(query.gameId??'dcs');}});
  const destroy=client.effect_root(()=>exports.default(null,{controller}));
  try{
    svelte.flushSync();await settle();await settle();
    assert.equal(handlers.game(),'dcs');assert.equal(handlers.view().stale,false);
    assert.equal(calls.length,1);assert.equal(calls[0].gameId,'dcs');
    const baseline=calls.length;
    assert.equal(observers.size,1);
    for(let index=0;index<3;index++){
      for(const observer of observers)observer.deliver();
      await settle();
      assert.ok(handlers.view().report);assert.equal(handlers.view().stale,false);
      assert.equal(calls.length,baseline+index+1);assert.equal(observers.size,1);
    }
    handlers.chooseGame('assetto-corsa');svelte.flushSync();await settle();
    assert.equal(handlers.game(),'assetto-corsa');
    modules.get('./games').updateGameCatalogue(catalogue.map(game=>({...game})));
    svelte.flushSync();await settle();
    assert.equal(handlers.game(),'assetto-corsa','Native refresh must retain a manual selection');
    assert.equal(handlers.view().report.games[0].id,'assetto-corsa');
  }finally{destroy();controller.dispose();}
});
