import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {spawn,execFile} from 'node:child_process';
import {mkdir,writeFile} from 'node:fs/promises';
import {dirname,resolve} from 'node:path';
import {promisify} from 'node:util';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage,until} from '../../scripts/reactive/cdp.mjs';

const execute=promisify(execFile);

test('running Cockpit requires approval for observed game process monitoring',{
  skip:process.env.OSG_MCP_PROCESS_MONITOR_APPROVAL!=='1',timeout:120000,
},async()=>{
  assert.equal(process.platform,'win32','This acceptance requires Windows process discovery.');
  assert.ok(process.env.OSG_SQLITE_DATABASE,'Use an isolated native database.');
  const page=await nativePage();
  const invoke=(command,args={})=>page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  const client=new Client({name:'Process monitor approval acceptance',version:'1.0.0'});
  const call=async(name,args)=>{
    const reply=await client.callTool({name,arguments:args});
    return reply.structuredContent??JSON.parse(reply.content.find(item=>item.type==='text').text);
  };
  const directory=resolve(dirname(process.env.OSG_SQLITE_DATABASE),'process-monitor-fixture');
  const installation=resolve(directory,'X-Plane 12');
  const executable=resolve(installation,'X-Plane.exe');
  let child,gameId;
  const native=async request=>{
    const result=await invoke('gateway_request',{request:{...request,clientId:'process-monitor-approval-live-portal'}});
    assert.equal(result.ok,true,`${request.command}: ${result.error}`);
    return result.state.games;
  };
  const stop=async()=>{
    if(!child)return;
    const running=child;
    child=undefined;
    if(running.exitCode!==null||running.signalCode!==null)return;
    const exited=new Promise(resolve=>running.once('exit',resolve));
    running.kill();
    await exited;
  };
  try{
    await until(()=>page.evaluate("typeof window.__TAURI_INTERNALS__?.invoke==='function'"));
    const database=await invoke('persistence_status');
    assert.equal(resolve(database.path).toLowerCase(),resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    const {settingsRevision}=await invoke('mcp_settings_get');
    const credential=await invoke('mcp_credential_create',{
      name:'Process monitor approval acceptance',scope:'write',expectedSettingsRevision:settingsRevision,
    });
    const revisions=await invoke('mcp_settings_get');
    const settings=await invoke('mcp_settings_update',{settings:{
      enabled:true,port:revisions.port,expectedSettingsRevision:revisions.settingsRevision,
    }});
    await until(async()=>(await invoke('mcp_settings_get')).running);
    await client.connect(new StreamableHTTPClientTransport(new URL(settings.endpoint),{
      requestInit:{headers:{Authorization:`Bearer ${credential.token}`}},
    }));

    await mkdir(resolve(installation,'Resources/plugins'),{recursive:true});
    await writeFile(resolve(installation,'Resources/plugins/DataRefs.txt'),
      '2 1200 Wed Jun 24 15:46:43 2026\n\nsim/flightmodel/position/indicated_airspeed float y knots Fixture speed\n');
    await execute('rustc',['+1.90.0','scripts/fixtures/custom-game-native.rs','-o',executable],{windowsHide:true});
    const added=await native({command:'game_add',name:'X-Plane 12',installPath:installation,executable});
    gameId=added.addedGameId;
    assert.equal(gameId,'x-plane-12');

    const absentArgs={gameId,operationId:randomUUID()};
    const absent=await call('game_process_monitor_enable',absentArgs);
    assert.ok(absent.error,'An unobserved process must not create an approval proposal.');
    assert.notEqual(absent.error.code,'approval_required',JSON.stringify(absent));
    assert.equal((await call('operation_status',{operationId:absentArgs.operationId})).error.code,'operation_unknown');

    child=spawn(executable,[],{cwd:installation,windowsHide:true,stdio:'ignore'});
    await new Promise((resolve,reject)=>{child.once('spawn',resolve);child.once('error',reject);});
    await until(async()=>{
      const read=await call('games_list',{offset:0,limit:64});
      return read.ok===true&&read.data.detectedGames?.some(game=>game.gameId===gameId);
    },Boolean,15000);
    const proof=await call('games_list',{offset:0,limit:64});
    assert.equal(proof.ok,true,JSON.stringify(proof.error));
    assert.ok(proof.data.detectedGames.some(game=>game.gameId===gameId),
      'Read proof must show the exact authored X-Plane process before requesting approval.');

    const args={gameId,operationId:randomUUID()};
    const forged=await call('game_process_monitor_enable',{...args,confirmed:true});
    assert.equal(forged.error.code,'invalid_arguments',JSON.stringify(forged));
    const pending=await call('game_process_monitor_enable',args);
    assert.equal(pending.data.state,'awaiting-approval',JSON.stringify(pending.error));
    assert.deepEqual(await call('game_process_monitor_enable',args),pending,
      'Retrying the same operation must replay the same approval proposal.');
    const cancelled=await call('operation_cancel',{operationId:args.operationId});
    assert.equal(cancelled.data.state,'cancelled',JSON.stringify(cancelled));
    const monitorCancel=await call('game_process_monitor_cancel',{gameId,operationId:randomUUID()});
    assert.equal(monitorCancel.ok,true,JSON.stringify(monitorCancel.error));
  }finally{
    await stop();
    await client.close().catch(()=>{});
    try{if(gameId)await native({command:'game_remove',gameId});}finally{page.close();}
  }
});
