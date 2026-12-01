import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {resolve} from 'node:path';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from '../../scripts/reactive/cdp.mjs';

test('desktop restore retires MCP reviews and allows a new restart review', {
  skip: process.env.OSG_MCP_RESTORE_FENCE !== '1',
  timeout: 120000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE, 'Use an isolated native database.');
  const page = await nativePage();
  const invoke = (command, args={}, timeout) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
    timeout,
  );
  const client = new Client({name:'Restore fence acceptance',version:'1.0.0'});
  const call = async (name, args={}) => {
    const reply = await client.callTool({name,arguments:args});
    return reply.structuredContent ?? JSON.parse(reply.content.find(item=>item.type==='text').text);
  };
  try {
    await until(()=>page.evaluate("typeof window.__TAURI_INTERNALS__?.invoke === 'function'"));
    const persistence = await invoke('persistence_status');
    assert.equal(resolve(persistence.path).toLowerCase(),resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    const initial = await invoke('mcp_settings_get');
    const credential = await invoke('mcp_credential_create',{
      name:'Restore fence acceptance',scope:'write',expectedSettingsRevision:initial.settingsRevision,
    });
    const ready = await invoke('mcp_settings_get');
    const settings = await invoke('mcp_settings_update',{settings:{
      enabled:true,port:ready.port,expectedSettingsRevision:ready.settingsRevision,
    }});
    await until(async()=>(await invoke('mcp_settings_get')).running);
    await client.connect(new StreamableHTTPClientTransport(new URL(settings.endpoint),{
      requestInit:{headers:{Authorization:`Bearer ${credential.token}`}},
    }));

    const status = await call('storage_status');
    assert.equal(status.ok,true,JSON.stringify(status));
    const backup = await call('storage_create',{
      expectedRevision:status.data.revision,operationId:randomUUID(),
    });
    assert.equal(backup.ok,true,JSON.stringify(backup));
    const request = {
      expectedSettingsRevision:settings.settingsRevision,
      operationId:randomUUID(),name:'Unavailable after restore',scope:'read',
    };
    const operationStatus = operationId => call('operation_status',{operationId});
    const propose = async args => {
      const pending = await call('mcp_credential_create',args);
      assert.equal(pending.data.state,'awaiting-approval',JSON.stringify(pending));
      const review = await until(() => invoke('mcp_approval_review'),
        current => current?.proposalId === pending.data.proposalId);
      await until(() => page.evaluate(`document.querySelector('.approval-review[open] h2')?.textContent === ${JSON.stringify(review.title)}`));
      return review;
    };
    const declinedRequest = {...request,operationId:randomUUID(),name:'Declined before restore'};
    await propose(declinedRequest);
    await page.evaluate("document.querySelector('.approval-review[open] button[value=decline]').click()");
    const declined = await until(() => operationStatus(declinedRequest.operationId),
      reply => reply.data?.state === 'rejected');
    assert.equal(declined.data.result.error.code,'approval_rejected');
    await until(() => page.evaluate("document.querySelector('.approval-review[open]') === null"));

    const pending = await propose(request);
    const waiting = await operationStatus(request.operationId);
    assert.equal(waiting.data.proposalId,pending.proposalId,JSON.stringify(waiting));
    assert.equal(waiting.data.state,'awaiting-approval',JSON.stringify(waiting));

    const restored = await invoke('gateway_request',{request:{
      command:'storage_restore',clientId:'desktop-restore-fence-acceptance',
      id:backup.data.backup.id,expectedRevision:backup.data.status.revision,confirmed:true,
    }},90000).catch(cause=>{throw new Error('The desktop restore request did not return.',{cause});});
    assert.equal(restored.ok,true,JSON.stringify(restored));
    await until(()=>page.evaluate("document.querySelector('.approval-review[open]') === null"));
    const retired = await operationStatus(request.operationId);
    assert.equal(retired.data.proposalId,pending.proposalId,JSON.stringify(retired));
    assert.equal(retired.data.state,'stale',JSON.stringify(retired));
    assert.equal(retired.data.result.error.code,'approval_stale');
    assert.deepEqual(await operationStatus(declinedRequest.operationId),declined,
      'Restore preserves the rejected receipt from the original desktop decision.');
    assert.equal((await call('mcp_credential_create',{...request,operationId:randomUUID()})).error.code,'runtime_stopped');
    assert.equal((await invoke('mcp_settings_get')).settingsRevision,settings.settingsRevision);

    const operationId = randomUUID();
    const restart = await call('storage_restart',{operationId});
    assert.equal(restart.data.state,'awaiting-approval',JSON.stringify(restart));
    const late = await invoke('mcp_approval_respond',{
      proposalId:pending.proposalId,approved:true,password:null,
    }).then(()=>null,error=>String(error));
    assert.match(late,/no longer pending/);
    assert.equal((await invoke('mcp_approval_review')).proposalId,restart.data.proposalId);
    assert.equal((await call('operation_cancel',{operationId})).data.state,'cancelled');
    assert.equal((await call('storage_status')).data.pendingRestore,backup.data.backup.id);
  } finally {
    await client.close().catch(()=>{});
    page.close();
  }
});
