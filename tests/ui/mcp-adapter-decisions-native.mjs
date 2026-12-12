import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {existsSync, readFileSync} from 'node:fs';
import {join, resolve} from 'node:path';
import test from 'node:test';
import {nativePage, until} from './mcp-approval-page.mjs';
import {verifyApprovalAudit} from './mcp-approval-audit-native.mjs';

const providers = [
  ['claude', 'acpClaude', 'claude-agent-acp', 'plan'],
  ['codex', 'acpCodex', 'codex-acp', 'read-only'],
  ['gemini', 'acpGemini', 'gemini', 'plan'],
  ['openCode', 'acpOpenCode', 'opencode', 'plan'],
  ['pi', 'acpPi', 'openma-pi-acp', null],
];

test('native ACP adapters preserve Ask and Auto decisions and retire switched turns', {
  skip: process.env.OSG_MCP_ADAPTER_DECISIONS !== '1', timeout: 180_000,
}, async context => {
  const root = process.env.OSG_ACP_NATIVE_FIXTURE_DIR;
  assert.ok(root && process.env.OSG_SQLITE_DATABASE, 'Use an isolated ACP fixture and database.');
  const page = await nativePage();
  const invoke = (name, args = {}) => page.evaluate(
    'window.__TAURI_INTERNALS__.invoke(' + JSON.stringify(name) + ',' + JSON.stringify(args) + ')',
  );
  const settings = () => invoke('mcp_assistant_settings_get');
  const select = async provider => invoke('mcp_assistant_settings_select', {
    provider, expectedRevision:(await settings()).selectionRevision,
  });
  const native = async request => {
    const reply = await invoke('gateway_request',{request:{...request,clientId:'acp-decisions-fixture'}});
    assert.equal(reply.ok,true,reply.error);
    return reply.state.profiles;
  };
  const present = async id => (await native({command:'profile_list'})).profiles.find(item => item.id === id);
  const records = executable => {
    const path = join(root,executable + '.jsonl');
    if (!existsSync(path)) return [];
    return readFileSync(path,'utf8').split(/\r?\n/).slice(0,-1).map(line => JSON.parse(line));
  };

  async function decision(executable, mode, choice) {
    const profile = (await native({command:'profile_create',name:'ACP ' + choice + ' ' + randomUUID()})).document;
    const requestId = randomUUID();
    const operationId = randomUUID();
    const prompt = ['SYNTHETIC_DELETE',profile.id,profile.revision,operationId].join(':');
    const start = records(executable).length;
    const observed = () => records(executable).slice(start);
    const entry = event => observed().find(row => row.event === event && row.operationId === operationId);
    const current = await settings();
    const args = {requestId,selectionRevision:current.selectionRevision,expectedRevision:current.connectionRevision,
      modelRevision:current.modelRevision,permissionMode:mode,prompt};
    const key = 'decision-' + requestId;
    const answer = 'window[' + JSON.stringify(key) + ']';
    try {
      await page.evaluate('(() => {' + answer + ' = window.__TAURI_INTERNALS__.invoke("mcp_assistant_ask",'
        + JSON.stringify(args) + ').catch(error => ({error:String(error)}));})()');
      const pending = await until(() => entry('destructiveApprovalPending'));
      const review = await invoke('mcp_approval_review');
      assert.equal(review.proposalId,pending.proposalId);
      assert.equal(review.title,'Approve profile deletion?');
      assert.ok(observed().some(item => item.event === 'effectsDenied'));
      assert.ok(observed().some(item => item.event === 'bridgeVerified' && item.wrongTokenRejected));
      const selectedChat = observed().some(item => item.event === 'modelSelected'
        && item.model === 'fixture-chat' && item.bridgePresent);
      assert.equal(selectedChat,current.chatModel === 'fixture-chat');
      const classifiers = observed().filter(item => item.event === 'classifier');
      // Pi cannot switch away from its advertised default. Auto must still
      // require native review when no lightweight classifier is available.
      assert.equal(classifiers.length,mode === 'auto' && current.autoModel === 'fixture-auto' ? 1 : 0);
      for (const item of classifiers) {
        assert.equal(item.model,'fixture-auto');
        assert.equal(item.bridgePresent,false);
        assert.equal(item.verdict,'DESTRUCTIVE');
      }
      assert.equal((await present(profile.id)).revision,profile.revision);
      const state = () => invoke('mcp_assistant_approval_state',{
        requestIds:[requestId],operations:[{requestId,operationId}],
      });
      assert.equal((await state()).pending.operationId,operationId);
      await until(() => page.evaluate("!!document.querySelector('.approval-review[open]')"));
      if (choice === 'switch') {
        assert.equal((await select('acpCodex')).provider,'acpCodex');
        await until(async () => (await invoke('mcp_approval_review')) === null);
        assert.ok((await page.evaluate(answer)).error);
        assert.ok(['stale','cancelled'].includes((await state()).receipts[0].phase));
      } else {
        const button = '.approval-review[open] button[value=' + choice + ']:not(:disabled)';
        await until(() => page.evaluate('!!document.querySelector(' + JSON.stringify(button) + ')'));
        await page.evaluate('document.querySelector(' + JSON.stringify(button) + ').click()');
        const result = await page.evaluate(answer);
        assert.ok(!result.error,result.error);
        assert.match(result.text,/SYNTHETIC/);
        assert.doesNotMatch(JSON.stringify(result),/osg_mcp_/);
        const outcome = entry('destructiveApprovalResolved');
        const accepted = choice === 'approve';
        assert.equal(outcome.state,accepted ? 'completed' : 'rejected');
        assert.equal((await state()).receipts[0].phase,outcome.state);
        if (accepted) assert.equal(outcome.replay.data.deletedId,profile.id);
        else assert.equal(outcome.replay.error.code,'approval_rejected');
        await verifyApprovalAudit({invoke,operationId,proposalId:pending.proposalId,target:profile.id,
          stages:accepted ? ['completed','approved','proposed'] : ['declined','proposed'],
          excluded:[prompt,'SYNTHETIC_DELETE:']});
      }
      await assert.rejects(invoke('mcp_approval_respond',{
        proposalId:pending.proposalId,approved:true,password:null,
      }),/no longer pending/);
      assert.equal((await present(profile.id))?.revision,choice === 'approve' ? undefined : profile.revision);
    } finally {
      await invoke('mcp_assistant_stop',{requestId});
      await page.evaluate('delete ' + answer);
    }
  }

  try {
    await until(() => page.evaluate("typeof window.__TAURI_INTERNALS__?.invoke === 'function'"));
    assert.equal(resolve((await invoke('persistence_status')).path),resolve(process.env.OSG_SQLITE_DATABASE));
    assert.equal((await settings()).provider,'off');
    for (const [provider, selection, executable, required] of providers) {
      assert.ok(existsSync(join(root,executable + (process.platform === 'win32' ? '.exe' : ''))));
      const probe = await invoke('mcp_managed_acp_probe',{provider});
      assert.equal(probe.agentName,'SYNTHETIC ' + executable);
      assert.ok(records(executable).some(row => row.event === 'restricted' && row.mode === required));
      const selected = await select(selection);
      assert.equal(selected.provider,selection);
      assert.equal(selected.ready,true);
      const models = await invoke('mcp_assistant_models',{
        selectionRevision:selected.selectionRevision,connectionRevision:selected.connectionRevision,
      });
      for (const id of ['fixture-chat','fixture-auto']) assert.ok(models.options.some(model => model.id === id));
      const change = {selectionRevision:selected.selectionRevision,modelRevision:selected.modelRevision,
        models:{chatModel:'fixture-chat',autoModel:'fixture-auto'}};
      assert.equal(models.canSwitch,provider !== 'pi');
      if (models.canSwitch) {
        const saved = await invoke('mcp_assistant_models_save',change);
        assert.equal(saved.chatModel,'fixture-chat');
        assert.equal(saved.autoModel,'fixture-auto');
        await assert.rejects(invoke('mcp_assistant_models_save',change));
      } else {
        await assert.rejects(invoke('mcp_assistant_models_save',change),/model it advertises/);
        assert.equal((await settings()).modelRevision,selected.modelRevision);
      }
      await decision(executable,'ask','decline');
      await decision(executable,'auto','approve');
      context.diagnostic(executable + ' passed Ask, Auto, models, audit and replay');
    }
    const restored = await select('acpClaude');
    assert.equal(restored.chatModel,'fixture-chat');
    assert.equal(restored.autoModel,'fixture-auto');
    await decision('claude-agent-acp','ask','switch');
    assert.equal((await select('off')).provider,'off');
  } finally {
    page.close();
  }
});
