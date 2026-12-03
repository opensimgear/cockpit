import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {resolve} from 'node:path';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from '../../scripts/reactive/cdp.mjs';

test('native Stop fences a pending desktop-output approval before any settings write', {
  skip: process.env.OSG_MCP_STOP_APPROVAL_NATIVE !== '1', timeout: 60000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE, 'Use an isolated native database.');
  const page = await nativePage();
  const invoke = (command, args={}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  let client;
  let operation;
  let originalMcp;
  let credentialId;
  const call = async (name, args) => {
    const reply = await client.callTool({name,arguments:args});
    return reply.structuredContent ?? JSON.parse(reply.content.find(part=>part.type==='text').text);
  };
  const read = async () => {
    const reply = await call('local_settings_get',{scope:'desktop'});
    assert.equal(reply.ok,true,JSON.stringify(reply));
    return reply.data;
  };
  try {
    await until(()=>page.evaluate("typeof window.__TAURI_INTERNALS__?.invoke === 'function'"));
    const database = await invoke('persistence_status');
    assert.equal(resolve(database.path).toLowerCase(),resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    originalMcp = await invoke('mcp_settings_get');
    const credential = await invoke('mcp_credential_create',{
      name:'Stop approval acceptance',scope:'write',expectedSettingsRevision:originalMcp.settingsRevision,
    });
    credentialId = credential.credential.id;
    const current = await invoke('mcp_settings_get');
    const listening = await invoke('mcp_settings_update',{settings:{
      enabled:true,port:current.port,expectedSettingsRevision:current.settingsRevision,
    }});
    await until(async ()=>(await invoke('mcp_settings_get')).running);
    client = new Client({name:'Stop approval acceptance',version:'1.0.0'});
    await client.connect(new StreamableHTTPClientTransport(new URL(listening.endpoint),{
      requestInit:{headers:{Authorization:`Bearer ${credential.token}`}},
    }));

    const before = await read();
    assert.equal(before.settings.enabled,false,'Start with disabled desktop outputs in the isolated database.');
    assert.equal(before.profileSession.owner??null,null,'Start without an active output owner.');
    const args = {scope:'desktop',operationId:randomUUID(),expectedSettingsRevision:before.revision,
      expectedActiveOwner:null,settings:{enabled:false,scope:{
        kind:before.settings.scope.kind==='desktop-wide'?'application':'desktop-wide',
      }}};
    operation = {operationId:args.operationId};
    const pending = await call('local_settings_save',args);
    assert.equal(pending.data?.state,'awaiting-approval',JSON.stringify(pending));
    const proposalId = pending.data.proposalId;
    assert.equal((await invoke('mcp_approval_review')).proposalId,proposalId);
    await until(()=>page.evaluate("!!document.querySelector('.approval-review[open]')"));
    assert.equal((await read()).revision,before.revision);

    const stopped = await invoke('gateway_request',{request:{
      command:'profile_desktop_stop',clientId:'native-stop-approval-acceptance',
    }});
    assert.equal(stopped.ok,true,JSON.stringify(stopped));
    const afterStop = await read();
    assert.equal(afterStop.settings.enabled,false);
    assert.equal(afterStop.revision,before.revision);
    assert.deepEqual(afterStop.settings,before.settings);

    // The old review can still be displayed, but its captured native admission
    // generation must fail at commit after Stop advanced that generation.
    await until(()=>page.evaluate("!!document.querySelector('.approval-review[open] button[value=approve]:not(:disabled)')"));
    await page.evaluate("document.querySelector('.approval-review[open] button[value=approve]').click()");
    const stale = await until(()=>call('operation_status',operation),reply=>reply.data?.state==='stale');
    assert.equal(stale.data.proposalId,proposalId);
    assert.equal(stale.data.result.ok,false);
    assert.equal(stale.data.result.error.code,'revision_conflict',JSON.stringify(stale));
    assert.match(stale.data.result.error.message,/newer native control/);
    assert.deepEqual(await call('local_settings_save',args),stale.data.result);
    await assert.rejects(()=>invoke('mcp_approval_respond',{
      proposalId,approved:true,password:null,
    }),/no longer pending/);
    assert.equal(await invoke('mcp_approval_review'),null);
    await until(()=>page.evaluate("!document.querySelector('.approval-review[open]')"));
    const after = await read();
    assert.equal(after.revision,afterStop.revision);
    assert.deepEqual(after.settings,afterStop.settings,'Late approval must not apply the proposed settings.');
  } finally {
    try {
      if (client && operation) await call('operation_cancel',operation).catch(()=>{});
      await client?.close().catch(()=>{});
      if (credentialId) {
        const current = await invoke('mcp_settings_get');
        await invoke('mcp_credential_revoke',{
          id:credentialId,expectedSettingsRevision:current.settingsRevision,
        });
      }
    } finally {
      try {
        if (originalMcp) {
          const current = await invoke('mcp_settings_get');
          await invoke('mcp_settings_update',{settings:{
            enabled:originalMcp.enabled,port:originalMcp.port,
            expectedSettingsRevision:current.settingsRevision,
          }});
        }
      } finally {
        page.close();
      }
    }
  }
});
