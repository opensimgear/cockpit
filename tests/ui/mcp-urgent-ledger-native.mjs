import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {resolve} from 'node:path';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from './mcp-approval-page.mjs';

test('running Cockpit accepts urgent Stop after the ordinary MCP ledger fills', {
  skip: process.env.OSG_MCP_URGENT_LEDGER !== '1',
  timeout: 90000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE, 'Use an isolated native database.');
  const page = await nativePage();
  const invoke = (command, args={}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  const client = new Client({name:'Urgent ledger acceptance',version:'1.0.0'});
  const call = async (name, args) => {
    const reply = await client.callTool({name,arguments:args});
    return reply.structuredContent ?? JSON.parse(reply.content.find(item=>item.type==='text').text);
  };
  try {
    await until(()=>page.evaluate("typeof window.__TAURI_INTERNALS__?.invoke === 'function'"));
    const persistence = await invoke('persistence_status');
    assert.equal(resolve(persistence.path).toLowerCase(),resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    const initial = await invoke('mcp_settings_get');
    const credential = await invoke('mcp_credential_create',{
      name:'Urgent ledger acceptance',scope:'write',expectedSettingsRevision:initial.settingsRevision,
    });
    const ready = await invoke('mcp_settings_get');
    const settings = await invoke('mcp_settings_update',{settings:{
      enabled:true,port:ready.port,expectedSettingsRevision:ready.settingsRevision,
    }});
    await until(async()=>(await invoke('mcp_settings_get')).running);
    await client.connect(new StreamableHTTPClientTransport(new URL(settings.endpoint),{
      requestInit:{headers:{Authorization:`Bearer ${credential.token}`}},
    }));

    const upload = await call('companion_publish_begin',{operationId:randomUUID(),size:1});
    assert.equal(upload.ok,true,JSON.stringify(upload));
    const absent = randomUUID();
    const rename = () => call('profile_rename',{
      id:absent,name:'Unwritten fixture',expectedRevision:1,operationId:randomUUID(),
    });
    // One upload and 127 terminal failures fill the ordinary receipt quota.
    for (let index=0; index<127; index++) {
      const failed = await rename();
      assert.equal(failed.ok,false,JSON.stringify(failed));
      assert.ok(failed.operationId,JSON.stringify(failed));
      assert.notEqual(failed.error.code,'capacity',JSON.stringify(failed));
    }
    assert.equal((await rename()).error.code,'capacity');

    const abort = {operationId:randomUUID(),uploadId:upload.data.uploadId};
    const aborted = await call('companion_publish_abort',abort);
    assert.equal(aborted.ok,true,JSON.stringify(aborted));
    assert.deepEqual(await call('companion_publish_abort',abort),aborted);
    const cancel = {operationId:randomUUID(),createId:randomUUID()};
    const absentBackup = await call('storage_cancel_create',cancel);
    assert.equal(absentBackup.ok,false);
    assert.match(absentBackup.error.message,/backup creation is no longer active/);
    assert.deepEqual(await call('storage_cancel_create',cancel),absentBackup);

    const args = {operationId:randomUUID()};
    const stop = await call('profile_stop',args);
    assert.equal(stop.ok,true,JSON.stringify(stop));
    assert.deepEqual(await call('profile_stop',args),stop);
    assert.equal((await call('operation_status',args)).data.state,'completed');
    assert.equal((await call('profile_recover',args)).error.code,'operation_conflict');
    assert.equal((await rename()).error.code,'capacity');
  } finally {
    await client.close().catch(()=>{});
    page.close();
  }
});
