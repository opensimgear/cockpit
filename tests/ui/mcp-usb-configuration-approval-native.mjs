import test from 'node:test';
import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {resolve} from 'node:path';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from '../../scripts/reactive/cdp.mjs';

test('running Cockpit checks module drafts and companion firmware through native approval', {
  skip:process.env.OSG_MCP_USB_CONFIGURATION_APPROVAL !== '1',
  timeout:60000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE, 'Use an isolated native database.');
  const page = await nativePage();
  const invoke = (command, args={}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  const client = new Client({name:'USB approval acceptance',version:'1.0.0'});
  const call = async (name, args) => {
    const reply = await client.callTool({name,arguments:args});
    return reply.structuredContent ?? JSON.parse(reply.content.find(item=>item.type==='text').text);
  };
  try {
    await until(()=>page.evaluate("typeof window.__TAURI_INTERNALS__?.invoke === 'function'"));
    const database = await invoke('persistence_status');
    assert.equal(resolve(database.path).toLowerCase(), resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    const before = await invoke('mcp_settings_get');
    const credential = await invoke('mcp_credential_create', {
      name:'Isolated USB approval test',scope:'write',expectedSettingsRevision:before.settingsRevision,
    });
    const revisions = await invoke('mcp_settings_get');
    const settings = await invoke('mcp_settings_update', {settings:{
      enabled:true,port:revisions.port,expectedSettingsRevision:revisions.settingsRevision,
    }});
    await until(async ()=>(await invoke('mcp_settings_get')).running);
    await client.connect(new StreamableHTTPClientTransport(new URL(settings.endpoint), {
      requestInit:{headers:{Authorization:`Bearer ${credential.token}`}},
    }));
    const tool = (await client.listTools()).tools.find(item=>item.name==='usb_module_config_change');
    assert.match(tool.description, /desktop approval/);
    const fields = {key:`absent-${randomUUID()}`,expectedActiveOwner:null};
    for (const action of ['reset','discard']) {
      const operationId = randomUUID();
      const args = {...fields,action,operationId,route:{}};
      const malformed = await call(tool.name,args);
      assert.equal(malformed.error.code,'invalid_arguments');
      assert.match(malformed.error.message,/exact observed USB route/);
      args.route = {moduleId:'absent',serial:'absent',connectionGeneration:1,boot:1,configurationGeneration:1};
      const absent = await call(tool.name,args);
      assert.equal(absent.ok,false);
      assert.notEqual(absent.error.code,'approval_required');
      assert.equal((await call('operation_status',{operationId})).error.code,'operation_unknown');
      assert.equal((await call(tool.name,{...args,confirmed:true})).error.code,'invalid_arguments');
    }
    const gatewayTool = (await client.listTools()).tools.find(item=>item.name==='gateway_config_change');
    assert.match(gatewayTool.description,/desktop approval/);
    for (const action of ['reset','discard']) {
      const operationId = randomUUID();
      const args = {gatewayId:`stm32:${randomUUID().replaceAll('-','').slice(0,24)}`,
        moduleId:randomUUID().replaceAll('-',''),action,expectedActiveOwner:null,operationId};
      const absentGateway = await call(gatewayTool.name,args);
      assert.equal(absentGateway.error.code,'revision_conflict');
      assert.match(absentGateway.error.message,/gateway session/);
      assert.equal((await call('operation_status',{operationId})).error.code,'operation_unknown');
      assert.equal((await call(gatewayTool.name,{...args,confirmed:true})).error.code,'invalid_arguments');
    }
    const flashTool = (await client.listTools()).tools.find(item=>item.name==='companion_usb_flash');
    assert.match(flashTool.description,/desktop approval/);
    const operationId = randomUUID();
    const args = {operationId,port:`absent-${randomUUID()}`,profile:'waveshare-lcd7-s3'};
    const initial = (await call('companion_usb_status',{})).data.usb.flashId;
    const absentCompanion = await call(flashTool.name,args);
    assert.equal(absentCompanion.ok,false);
    assert.notEqual(absentCompanion.error.code,'approval_required');
    assert.equal((await call('operation_status',{operationId})).error.code,'operation_unknown');
    assert.equal((await call(flashTool.name,{...args,confirmed:true})).error.code,'invalid_arguments');
    assert.equal((await call('companion_usb_status',{})).data.usb.flashId,initial);
    const forgetTool = (await client.listTools()).tools.find(item=>item.name==='companion_usb_forget');
    assert.match(forgetTool.description,/desktop approval/);
    const forgetArgs = {companionId:`absent-${randomUUID()}`,operationId:randomUUID()};
    const absentForget = await call(forgetTool.name,forgetArgs);
    assert.equal(absentForget.ok,false);
    assert.notEqual(absentForget.error.code,'approval_required');
    assert.equal((await call('operation_status',{operationId:forgetArgs.operationId})).error.code,'operation_unknown');
    assert.equal((await call(forgetTool.name,{...forgetArgs,confirmed:true})).error.code,'invalid_arguments');
  } finally {
    await client.close().catch(()=>{});
    page.close();
  }
});
