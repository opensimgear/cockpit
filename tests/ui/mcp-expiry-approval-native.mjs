import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {resolve} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from '../../scripts/reactive/cdp.mjs';

test('native approval expiry closes review and fences late approval and duplicate submissions', {
  skip: process.env.OSG_MCP_EXPIRY_APPROVAL_NATIVE !== '1', timeout: 180000,
}, async context => {
  assert.ok(process.env.OSG_SQLITE_DATABASE, 'Use an isolated native database.');
  const page = await nativePage();
  const invoke = (command, args={}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  let client;
  let operation;
  let originalMcp;
  let credentialId;
  const observationKey = `expiry-acceptance-${randomUUID()}`;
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
      name:'Expiry approval acceptance',scope:'write',expectedSettingsRevision:originalMcp.settingsRevision,
    });
    credentialId = credential.credential.id;
    const current = await invoke('mcp_settings_get');
    const listening = await invoke('mcp_settings_update',{settings:{
      enabled:true,port:current.port,expectedSettingsRevision:current.settingsRevision,
    }});
    await until(async ()=>(await invoke('mcp_settings_get')).running);
    client = new Client({name:'Expiry approval acceptance',version:'1.0.0'});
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
    const submittedAt = performance.now();
    const pending = await call('local_settings_save',args);
    assert.equal(pending.data?.state,'awaiting-approval',JSON.stringify(pending));
    assert.equal(pending.data.operationId,args.operationId);
    const proposalId = pending.data.proposalId;
    const review = await invoke('mcp_approval_review');
    assert.equal(review.proposalId,proposalId);
    const remaining = review.expiresAtMs-Date.now();
    assert.ok(remaining>90000 && remaining<=120000,`Expected the real 120-second native expiry, got ${remaining} ms.`);
    await until(()=>page.evaluate("!!document.querySelector('.approval-review[open] button[value=approve]:not(:disabled)')"));
    await page.evaluate(`(async () => {
      const state = {closedAtMs:null,events:[]};
      state.observer = new MutationObserver(() => {
        if (!document.querySelector('.approval-review[open]')) {
          state.closedAtMs = Date.now();
          state.observer.disconnect();
        }
      });
      state.observer.observe(document.body,{subtree:true,childList:true,attributes:true,attributeFilter:['open']});
      window[${JSON.stringify(observationKey)}] = state;
      const api = window.__TAURI_INTERNALS__;
      state.handler = api.transformCallback(event => {
        state.events.push({event:event.event,payload:event.payload,receivedAtMs:Date.now()});
      });
      state.eventId = await api.invoke('plugin:event|listen',{
        event:'mcp-approval-review',target:{kind:'Any'},handler:state.handler,
      });
    })()`);
    assert.deepEqual(await call('local_settings_save',args),pending);
    assert.equal((await read()).revision,before.revision);

    // Let the real native timer expire. No operation_status or review IPC reads
    // during this interval: those can lazily expire an operation themselves.
    // The DOM also has its own expiry timer, so require a separate native
    // invalidation event before issuing any post-expiry fixture IPC.
    // Use bounded waits so the harness can report progress while this runs.
    const deadline = performance.now()+review.expiresAtMs-Date.now()+100;
    while (performance.now()<deadline) {
      await delay(Math.min(30000,Math.max(1,deadline-performance.now())));
      context.diagnostic(`Native expiry wait: ${Math.round(performance.now()-submittedAt)} ms elapsed.`);
    }
    const events = await until(()=>page.evaluate(`window[${JSON.stringify(observationKey)}].events`),
      events=>events.length>0,5000);
    assert.equal(events.length,1,JSON.stringify(events));
    assert.equal(events[0].event,'mcp-approval-review');
    // Native invalidations carry no proposal identity; this isolated fixture
    // keeps the exact initial proposal and no other review is submitted.
    assert.equal(events[0].payload,null);
    const publishedAtMs = events[0].receivedAtMs;
    assert.ok(publishedAtMs>=review.expiresAtMs-1000,
      `Native invalidation preceded expiry: ${publishedAtMs}, deadline ${review.expiresAtMs}.`);
    assert.ok(publishedAtMs<=review.expiresAtMs+5000,
      `Native invalidation missed expiry: ${publishedAtMs}, deadline ${review.expiresAtMs}.`);
    await until(()=>page.evaluate("!document.querySelector('.approval-review[open]')"));
    const closedAtMs = await page.evaluate(`window[${JSON.stringify(observationKey)}].closedAtMs`);
    assert.ok(closedAtMs>=review.expiresAtMs-1000,
      `Review closed before expiry: ${closedAtMs}, deadline ${review.expiresAtMs}.`);
    assert.ok(closedAtMs<=review.expiresAtMs+5000,
      `Review did not close promptly at expiry: ${closedAtMs}, deadline ${review.expiresAtMs}.`);
    const elapsedMs = Math.round(performance.now()-submittedAt);

    // Race a delayed trusted decision with an exact external retry after the
    // deadline. Neither path may resurrect the operation or write settings.
    const [late, duplicate] = await Promise.allSettled([
      invoke('mcp_approval_respond',{proposalId,approved:true,password:null}),
      call('local_settings_save',args),
    ]);
    assert.equal(late.status,'rejected');
    assert.match(String(late.reason),/no longer pending/);
    assert.equal(duplicate.status,'fulfilled');
    assert.equal(duplicate.value.ok,false);
    assert.equal(duplicate.value.error.code,'approval_expired',JSON.stringify(duplicate.value));
    assert.equal(duplicate.value.operationId,args.operationId);
    const expired = await call('operation_status',operation);
    assert.equal(expired.data?.state,'expired',JSON.stringify(expired));
    assert.equal(expired.data.operationId,args.operationId);
    assert.equal(expired.data.proposalId,proposalId);
    assert.equal(expired.data.result.error.code,'approval_expired');
    assert.deepEqual(await call('local_settings_save',args),duplicate.value);
    const changed = await call('local_settings_save',{
      ...args,settings:{enabled:false,scope:{kind:before.settings.scope.kind}},
    });
    assert.equal(changed.error.code,'operation_conflict',JSON.stringify(changed));
    assert.equal(await invoke('mcp_approval_review'),null);
    const after = await read();
    assert.equal(after.revision,before.revision);
    assert.deepEqual(after.settings,before.settings,'Expiry and late approval must preserve native settings.');
    assert.equal((await call('operation_cancel',operation)).data.state,'expired');
    context.diagnostic(JSON.stringify({operationId:args.operationId,proposalId,
      expiresAtMs:review.expiresAtMs,publishedAtMs,closedAtMs,elapsedMs,state:expired.data.state}));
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
        await page.evaluate(`(async () => {
          const state = window[${JSON.stringify(observationKey)}];
          if (!state) return;
          state.observer.disconnect();
          try {
            if (state.eventId !== undefined) {
              window.__TAURI_EVENT_PLUGIN_INTERNALS__?.unregisterListener('mcp-approval-review',state.eventId);
              await window.__TAURI_INTERNALS__.invoke('plugin:event|unlisten',{
                event:'mcp-approval-review',eventId:state.eventId,
              });
            }
          } finally {
            window.__TAURI_INTERNALS__.unregisterCallback?.(state.handler);
            delete window[${JSON.stringify(observationKey)}];
          }
        })()`).catch(()=>{});
        page.close();
      }
    }
  }
});
