import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {join, resolve} from 'node:path';
import {createServer} from 'node:net';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from './mcp-approval-page.mjs';
import {verifyExternalMcpReadWhileAssistantOff, verifyExternalMcpRequiresApprovalUnderYolo} from './mcp-yolo-external-approval.mjs';

test('external MCP retains human approval while the controlled Assistant uses Yolo', {
  skip: process.env.OSG_MCP_YOLO_EXTERNAL_APPROVAL_NATIVE !== '1', timeout: 60000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE,'Use an isolated native database.');
  const fixtureRoot = resolve(process.env.OSG_ACP_NATIVE_FIXTURE_DIR??'.tmp/acp-native');
  const executable = process.platform === 'win32' ? 'claude-agent-acp.exe' : 'claude-agent-acp';
  assert.ok(existsSync(join(fixtureRoot,executable)),'Build the controlled ACP fixtures first.');
  const executables = ['claude-agent-acp','codex-acp','gemini','opencode','openma-pi-acp'];
  const records = executable => {
    const path = join(fixtureRoot,`${executable}.jsonl`);
    if (!existsSync(path)) return [];
    const lines = readFileSync(path,'utf8').split(/\r?\n/);
    lines.pop(); // Ignore an incomplete record while a fixture is writing it.
    return lines.map(line=>JSON.parse(line));
  };
  const bridgeCounts = () => executables.map(executable=>records(executable)
    .filter(record=>record.bridgePresent===true).length);
  const page = await nativePage();
  const invoke = (command,args={}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  const select = async provider => invoke('mcp_assistant_settings_select',{
    provider,expectedRevision:(await invoke('mcp_assistant_settings_get')).selectionRevision,
  });
  const mode = async value => {
    const snapshot = await invoke('persistence_ui_read');
    return invoke('persistence_assistant_mode_save',{
      expectedRevision:snapshot.entries['assistant-permission-mode']?.revision??0,value,
    });
  };
  let originalAssistant, originalMcp, originalMode, credentialId, client;
  try {
    await until(()=>page.evaluate("typeof window.__TAURI_INTERNALS__?.invoke === 'function'"));
    const database = await invoke('persistence_status');
    assert.equal(resolve(database.path).toLowerCase(),resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    originalAssistant = await invoke('mcp_assistant_settings_get');
    originalMcp = await invoke('mcp_settings_get');
    originalMode = (await invoke('persistence_ui_read')).entries['assistant-permission-mode']?.value??'ask';
    const probeStart = records('claude-agent-acp').length;
    const probe = await invoke('mcp_managed_acp_probe',{provider:'claude'});
    assert.equal(probe.agentName,'SYNTHETIC claude-agent-acp',
      'Launch the native Cockpit with the controlled fixture directory first on PATH.');
    assert.match(probe.answer.text,/SYNTHETIC/);
    assert.equal(probe.answer.stopReason,'end_turn');
    await until(()=>records('claude-agent-acp').slice(probeStart),observed=>
      observed.some(record=>record.event==='started'&&record.provider==='claude-agent-acp')
      &&observed.some(record=>record.event==='session'&&record.bridgePresent===false));
    const selected = await select('acpClaude');
    assert.equal(selected.provider,'acpClaude');
    await until(()=>invoke('mcp_assistant_settings_get'),value=>value.provider==='acpClaude'&&value.ready);
    await mode('yolo');
    assert.equal((await invoke('persistence_ui_read')).entries['assistant-permission-mode'].value,'yolo');

    // The real ACP child uses its authenticated private bridge. Even in Yolo
    // the native reviewer owns access grants and a rejection survives replay.
    const requestId = crypto.randomUUID();
    const operationId = crypto.randomUUID();
    const settings = await invoke('mcp_assistant_settings_get');
    const beforeAccess = await invoke('mcp_settings_get');
    const turn = {
      requestId, selectionRevision: settings.selectionRevision,
      expectedRevision: settings.connectionRevision, modelRevision: settings.modelRevision,
      permissionMode: 'yolo', prompt: `SYNTHETIC_ACCESS:${operationId}`,
    };
    const recorded = event => records('claude-agent-acp')
      .find(entry => entry.event === event && entry.operationId === operationId);
    const key = `access-${requestId}`;
    try {
      await page.evaluate(`(() => {
        window[${JSON.stringify(key)}] = window.__TAURI_INTERNALS__.invoke(
          'mcp_assistant_ask', ${JSON.stringify(turn)}
        ).catch(error => ({error:String(error)}));
      })()`);
      const pending = await until(() => recorded('accessPending'));
      const review = await invoke('mcp_approval_review');
      assert.equal(review.proposalId,pending.proposalId);
      assert.equal((await invoke('mcp_settings_get')).settingsRevision,beforeAccess.settingsRevision);
      await until(() => page.evaluate("!!document.querySelector('.approval-review[open] button[value=decline]')"));
      await page.evaluate("document.querySelector('.approval-review[open] button[value=decline]').click()");
      const answer = await page.evaluate(`window[${JSON.stringify(key)}]`);
      assert.ok(!answer.error,answer.error);
      assert.doesNotMatch(JSON.stringify(answer),/osg_mcp_/);
      assert.ok(recorded('accessRejected'));
      const afterAccess = await invoke('mcp_settings_get');
      assert.equal(afterAccess.settingsRevision,beforeAccess.settingsRevision);
      assert.deepEqual(afterAccess.credentials,beforeAccess.credentials);
      assert.equal(await invoke('mcp_approval_review'),null);
    } finally {
      await invoke('mcp_assistant_stop',{requestId});
      await page.evaluate(`delete window[${JSON.stringify(key)}]`);
    }

    const credential = await invoke('mcp_credential_create',{
      name:'Focused external Yolo approval acceptance',scope:'write',
      expectedSettingsRevision:(await invoke('mcp_settings_get')).settingsRevision,
    });
    credentialId = credential.credential.id;
    const reservation = createServer();
    await new Promise(resolve=>reservation.listen(0,'127.0.0.1',resolve));
    const port = reservation.address().port;
    await new Promise(resolve=>reservation.close(resolve));
    const listening = await invoke('mcp_settings_update',{settings:{enabled:true,port,
      expectedSettingsRevision:(await invoke('mcp_settings_get')).settingsRevision,
    }});
    await until(()=>invoke('mcp_settings_get'),value=>value.running);
    const beforeDirect = bridgeCounts();
    const requests = [];
    client = new Client({name:'Focused external Yolo approval acceptance',version:'1'});
    await client.connect(new StreamableHTTPClientTransport(new URL(listening.endpoint),{
      requestInit:{headers:{Authorization:`Bearer ${credential.token}`}},
      reconnectionOptions:{maxRetries:0},
      fetch:async (url,init) => {
        if (typeof init?.body==='string') {
          const payload = JSON.parse(init.body);
          for (const message of Array.isArray(payload)?payload:[payload]) {
            requests.push({method:message.method,tool:message.params?.name});
          }
        }
        return fetch(url,init);
      },
    }));
    await verifyExternalMcpRequiresApprovalUnderYolo({invoke,client});
    assert.equal((await invoke('mcp_assistant_settings_get')).provider,'acpClaude');
    await select('off');
    assert.equal((await invoke('mcp_assistant_settings_get')).provider,'off');
    await verifyExternalMcpReadWhileAssistantOff(client);
    for (const tool of ['profile_delete','operation_status','operation_cancel','profiles_list']) {
      assert.ok(requests.some(request=>request.method==='tools/call'&&request.tool===tool),tool);
    }
    assert.ok(requests.every(request=>request.tool!=='assistant_turn_start'));
    assert.deepEqual(bridgeCounts(),beforeDirect,
      'Direct external MCP tools must not open a controlled ACP Assistant bridge.');
  } finally {
    await client?.close().catch(()=>{});
    if (credentialId) {
      await invoke('mcp_credential_revoke',{id:credentialId,
        expectedSettingsRevision:(await invoke('mcp_settings_get')).settingsRevision,
      });
    }
    if (originalMcp) await invoke('mcp_settings_update',{settings:{
      enabled:originalMcp.enabled,port:originalMcp.port,
      expectedSettingsRevision:(await invoke('mcp_settings_get')).settingsRevision,
    }});
    if (originalMode!==undefined) await mode(originalMode);
    if (originalAssistant) await select(originalAssistant.provider);
    page.close();
  }
});
