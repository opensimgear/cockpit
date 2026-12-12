import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {resolve} from 'node:path';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from './mcp-approval-page.mjs';
import {verifyApprovalAudit} from './mcp-approval-audit-native.mjs';

test('running Cockpit asks for desktop permission before saving output settings', {
  skip: process.env.OSG_MCP_DESKTOP_SETTINGS_APPROVAL !== '1',
  timeout: 60000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE, 'Use an isolated native database.');
  const page = await nativePage();
  const invoke = (command, args={}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  let client;
  let independent;
  const connect = async (endpoint, token) => {
    const connected = new Client({name:'Desktop setting approval acceptance',version:'1.0.0'});
    await connected.connect(new StreamableHTTPClientTransport(new URL(endpoint), {
      requestInit:{headers:{Authorization:`Bearer ${token}`}},
    }));
    return connected;
  };
  const call = async (name, args, connection = client) => {
    const reply = await connection.callTool({name,arguments:args});
    return reply.structuredContent ?? JSON.parse(reply.content.find(item=>item.type==='text').text);
  };
  const read = async () => {
    const result = await call('local_settings_get',{scope:'desktop'});
    assert.equal(result.ok,true,JSON.stringify(result.error));
    return result.data;
  };
  try {
    await until(()=>page.evaluate("typeof window.__TAURI_INTERNALS__?.invoke === 'function'"));
    const database = await invoke('persistence_status');
    assert.equal(resolve(database.path).toLowerCase(),resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    const {settingsRevision} = await invoke('mcp_settings_get');
    const credential = await invoke('mcp_credential_create', {
      name:'Desktop setting approval acceptance',scope:'write',expectedSettingsRevision:settingsRevision,
    });
    const revisions = await invoke('mcp_settings_get');
    const settings = await invoke('mcp_settings_update',{settings:{
      enabled:true,port:revisions.port,expectedSettingsRevision:revisions.settingsRevision,
    }});
    await until(async ()=>(await invoke('mcp_settings_get')).running);
    client = await connect(settings.endpoint, credential.token);
    const otherCredential = await invoke('mcp_credential_create',{
      name:'Independent desktop settings writer',scope:'write',
      expectedSettingsRevision:(await invoke('mcp_settings_get')).settingsRevision,
    });
    independent = await connect(settings.endpoint, otherCredential.token);

    const before = await read();
    assert.equal(before.settings.enabled,false);
    const outputAvailable = process.platform === 'win32';
    const args = {scope:'desktop',operationId:randomUUID(),expectedSettingsRevision:before.revision,
      expectedActiveOwner:before.profileSession.owner??null,
      settings:{enabled:outputAvailable,scope:{kind:'desktop-wide'}}};
    if (!outputAvailable) {
      const unsupported = await call('local_settings_save',{
        ...args,operationId:randomUUID(),settings:{...args.settings,enabled:true},
      });
      assert.equal(unsupported.error.code,'native_rejected');
      assert.match(unsupported.error.message,/available on Windows only/);
      assert.equal(await invoke('mcp_approval_review'),null);
      assert.equal((await read()).revision,before.revision);
    }
    assert.equal((await call('local_settings_save',{...args,confirmed:true})).error.code,'invalid_arguments');
    const rejected = await call('local_settings_save',{
      ...args,operationId:randomUUID(),expectedSettingsRevision:`sha256:${'0'.repeat(64)}`,
    });
    assert.equal(rejected.error.code,'revision_conflict',JSON.stringify(rejected));
    const pending = await call('local_settings_save',args);
    assert.equal(pending.data.state,'awaiting-approval',JSON.stringify(pending.error));
    assert.deepEqual(await call('local_settings_save',args),pending);
    const operation = {operationId:args.operationId};
    const waiting = await call('operation_status',operation);
    assert.equal(waiting.data.state,'awaiting-approval');
    assert.equal(waiting.data.proposalId,pending.data.proposalId);
    assert.equal((await call('local_settings_save',{...args,settings:{enabled:false,scope:{kind:'application'}}})).error.code,
      'operation_conflict');
    for (const command of ['operation_status','operation_cancel']) {
      assert.equal((await call(command,operation,independent)).error.code,'operation_unknown');
    }
    assert.deepEqual(await call('operation_status',operation),waiting);
    await independent.close();
    independent = undefined;
    assert.deepEqual((await read()).settings,before.settings);
    const activeReview = await invoke('mcp_approval_review');
    assert.equal(activeReview.proposalId,pending.data.proposalId);
    await until(()=>page.evaluate("document.querySelector('.approval-review[open]') !== null"));
    const status = await call('operation_cancel',{operationId:args.operationId});
    assert.equal(status.data.state,'cancelled');
    assert.equal((await read()).revision,before.revision);
    assert.equal(await invoke('mcp_approval_review'),null);
    await until(()=>page.evaluate("document.querySelector('.approval-review[open]') === null"));

    const next = {...args,operationId:randomUUID(),settings:{...args.settings,enabled:false}};
    const nextPending = await call('local_settings_save',next);
    assert.equal(nextPending.data.state,'awaiting-approval',JSON.stringify(nextPending));
    const oldDecision = await invoke('mcp_approval_respond',{
      proposalId:pending.data.proposalId,approved:true,password:null,
    }).then(()=>null,error=>String(error));
    assert.match(oldDecision,/no longer pending/);
    assert.equal((await invoke('mcp_approval_review')).proposalId,nextPending.data.proposalId);
    await until(()=>page.evaluate("document.querySelector('.approval-review[open] button[value=approve]') !== null"));
    await page.evaluate("document.querySelector('.approval-review[open] button[value=approve]').click()");
    const completed = await until(()=>call('operation_status',{operationId:next.operationId}),
      reply=>reply.data?.state==='completed');
    assert.deepEqual(await call('local_settings_save',next),completed.data.result);
    const after = await read();
    assert.equal(after.settings.enabled,false);
    assert.equal(after.settings.scope.kind,'desktop-wide');
    assert.notEqual(after.revision,before.revision);
    await verifyApprovalAudit({invoke,operationId:next.operationId,proposalId:nextPending.data.proposalId,
      target:'desktop-output-settings',stages:['completed','approved','proposed'],excluded:[credential.token]});

    const interrupted = {...args,operationId:randomUUID(),expectedSettingsRevision:after.revision};
    const interruptedReview = await call('local_settings_save',interrupted);
    assert.equal(interruptedReview.data.state,'awaiting-approval');
    assert.equal((await invoke('mcp_approval_review')).proposalId,interruptedReview.data.proposalId);
    const setListener = async enabled => {
      const {port,settingsRevision} = await invoke('mcp_settings_get');
      return invoke('mcp_settings_update',{settings:{enabled,port,expectedSettingsRevision:settingsRevision}});
    };
    await setListener(false);
    await until(async () => !(await invoke('mcp_settings_get')).running);
    assert.equal(await invoke('mcp_approval_review'),null);
    await until(()=>page.evaluate("document.querySelector('.approval-review[open]') === null"));
    await client.close().catch(()=>{});

    const resumed = await setListener(true);
    await until(async () => (await invoke('mcp_settings_get')).running);
    client = await connect(resumed.endpoint,credential.token);
    await assert.rejects(async () => invoke('mcp_approval_respond',{
      proposalId:interruptedReview.data.proposalId,approved:true,password:null,
    }),/no longer pending/);
    const retired = await call('operation_status',{operationId:interrupted.operationId});
    assert.equal(retired.data.state,'stale');
    assert.equal((await call('local_settings_save',interrupted)).error.code,'approval_stale');
    assert.equal(await invoke('mcp_approval_review'),null);

    const revokedOperation = {...interrupted,operationId:randomUUID()};
    const revokedReview = await call('local_settings_save',revokedOperation);
    assert.equal(revokedReview.data.state,'awaiting-approval');
    assert.equal((await invoke('mcp_approval_review')).proposalId,revokedReview.data.proposalId);
    await until(()=>page.evaluate("document.querySelector('.approval-review[open]') !== null"));
    const beforeRevocation = await invoke('mcp_settings_get');
    const revoked = await invoke('mcp_credential_revoke',{
      id:credential.credential.id,expectedSettingsRevision:beforeRevocation.settingsRevision,
    });
    assert.equal(revoked.running,true);
    assert.ok(!revoked.credentials.some(entry=>entry.id===credential.credential.id));
    await assert.rejects(()=>client.listTools());
    assert.equal(await invoke('mcp_approval_review'),null);
    await until(()=>page.evaluate("document.querySelector('.approval-review[open]') === null"));
    await assert.rejects(async () => invoke('mcp_approval_respond',{
      proposalId:revokedReview.data.proposalId,approved:true,password:null,
    }),/no longer pending/);
    await client.close().catch(()=>{});

    const reader = await invoke('mcp_credential_create',{
      name:'Desktop settings readback',scope:'read',expectedSettingsRevision:revoked.settingsRevision,
    });
    client = await connect(resumed.endpoint,reader.token);
    const unchanged = await read();
    assert.equal(unchanged.revision,after.revision);
    assert.deepEqual(unchanged.settings,after.settings);
  } finally {
    await independent?.close().catch(()=>{});
    await client?.close().catch(()=>{});
    page.close();
  }
});
