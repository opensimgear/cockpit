import assert from 'node:assert/strict';
import { existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { resolve, join } from 'node:path';
import { createServer } from 'node:net';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import test from 'node:test';
import { nativePage, until } from '../../scripts/reactive/cdp.mjs';
import { verifyApprovalAudit } from './mcp-approval-audit-native.mjs';
import { verifySavedProfileNavigation } from './mcp-assistant-profile-navigation.mjs';
import { verifyAssistantNotifications } from './mcp-assistant-notifications.mjs';
const fixtureRoot = resolve(process.env.OSG_ACP_NATIVE_FIXTURE_DIR ?? '.tmp/acp-native');
const agents = [
  ['claude', 'acpClaude', 'claude-agent-acp', 'plan'],
  ['codex', 'acpCodex', 'codex-acp', 'read-only'],
  ['gemini', 'acpGemini', 'gemini', 'plan'],
  ['openCode', 'acpOpenCode', 'opencode', 'plan'],
  ['pi', 'acpPi', 'openma-pi-acp', null],
];
const records = provider => {
  const executable = agents.find(([agent]) => agent === provider)[2];
  const log = join(fixtureRoot, `${executable}.jsonl`);
  if (!existsSync(log)) return [];
  const lines = readFileSync(log, 'utf8').split(/\r?\n/);
  lines.pop(); // The fixture may still be writing the final line.
  return lines.map(line => JSON.parse(line));
};
const exited = pid => {
  try { process.kill(pid, 0); return false; } catch (error) {
    if (error.code === 'ESRCH') return true;
    throw error;
  }
};

async function verifyDestructiveDecisions({ page, invoke, fill, provider }) {
  const native = request => invoke('gateway_request', {
    request: { ...request, clientId: 'native-acp-destructive-acceptance' },
  });
  const dialog = '.approval-review[open]';
  const present = async id => (await native({ command: 'profile_list' })).state.profiles.profiles
    .find(profile => profile.id === id);
  for (const decision of ['decline', 'approve']) {
    const name = `ACP ${decision} disposable fixture`;
    const created = await native({ command: 'profile_create', name });
    assert.equal(created.ok, true, created.error);
    const profile = created.state.profiles.document;
    const operationId = crypto.randomUUID();
    const logStart = records(provider).length;
    const recorded = event => records(provider).slice(logStart)
      .find(record => record.event === event && record.operationId === operationId);
    const prompt = `SYNTHETIC_DELETE:${profile.id}:${profile.revision}:${operationId}`;
    await fill(prompt);
    await until(() => page.evaluate(`!!document.querySelector('#assistant-submit:not(:disabled)')`));
    await page.evaluate(`document.querySelector('#assistant-submit').click()`);

    const pending = await until(() => recorded('destructiveApprovalPending'));
    assert.equal(pending.profileId, profile.id);
    const review = await until(() => invoke('mcp_approval_review'), current => current?.proposalId === pending.proposalId);
    assert.equal(review.title, 'Approve profile deletion?');
    await until(() => page.evaluate(`document.querySelector('${dialog} h2')?.textContent === ${JSON.stringify(review.title)}`));
    await until(() => page.evaluate(`document.querySelector('#assistant-pending-approval h3')?.textContent === ${JSON.stringify(review.title)}`));
    assert.equal((await present(profile.id))?.revision, profile.revision, 'The profile stays saved before the desktop decision.');
    await page.evaluate(`document.querySelector('${dialog} button[value="${decision}"]').click()`);

    const outcome = await until(() => recorded('destructiveApprovalResolved'));
    assert.equal(outcome.profileId, profile.id);
    await verifyApprovalAudit({invoke,operationId,proposalId:pending.proposalId,target:profile.id,
      stages:decision==='approve'?['completed','approved','proposed']:['declined','proposed'],excluded:[prompt,'SYNTHETIC_DELETE:']});
    if (decision === 'approve') {
      assert.equal(outcome.state, 'completed');
      assert.equal(outcome.replay.ok, true, JSON.stringify(outcome.replay));
      assert.equal(outcome.replay.data?.deletedId, profile.id);
      assert.equal(await present(profile.id), undefined, 'Approval deletes the exact profile.');
    } else {
      assert.equal(outcome.state, 'rejected');
      assert.equal(outcome.replay.error?.code, 'approval_rejected', JSON.stringify(outcome.replay));
      assert.equal((await present(profile.id))?.revision, profile.revision, 'Denial leaves the profile unchanged.');
    }
    await assert.rejects(invoke('mcp_approval_respond', {
      proposalId: pending.proposalId, approved: true, password: null,
    }), /no longer pending/);
    await until(() => page.evaluate(`Array.from(document.querySelectorAll('#assistant-drawer [data-turn-outcome="completed"]'))
      .some(turn => turn.textContent.includes(${JSON.stringify(prompt)}))`));
  }
}

async function verifyProviderRetirement({page,invoke,fill,ensureDrawer}) {
  const native = request => invoke('gateway_request',{request:{...request,clientId:'acp-retirement-native'}});
  const select = async provider => invoke('mcp_assistant_settings_select',{
    provider,expectedRevision:(await invoke('mcp_assistant_settings_get')).selectionRevision,
  });
  for (const reason of ['provider switch','adapter disconnect']) {
    await ensureDrawer();
    const created = await native({command:'profile_create',name:`ACP ${reason} disposable fixture`});
    assert.equal(created.ok,true,created.error);
    const profile = created.state.profiles.document;
    const operationId = crypto.randomUUID();
    const logStart = records('claude').length;
    const observed = () => records('claude').slice(logStart);
    await fill(`SYNTHETIC_DELETE:${profile.id}:${profile.revision}:${operationId}`);
    await until(()=>page.evaluate('!!document.querySelector("#assistant-submit:not(:disabled)")'));
    await page.evaluate('document.querySelector("#assistant-submit").click()');
    const pending = await until(()=>observed().find(row=>row.event==='destructiveApprovalPending' && row.operationId===operationId));
    const adapter = observed().find(row=>row.event==='started');
    assert.ok(adapter?.pid && !exited(adapter.pid));
    assert.equal((await invoke('mcp_approval_review')).proposalId,pending.proposalId);
    await until(()=>page.evaluate('!!document.querySelector(".approval-review[open]")'));

    if (reason==='provider switch') assert.equal((await select('acpCodex')).provider,'acpCodex');
    else assert.equal(process.kill(adapter.pid,'SIGTERM'),true);
    await until(()=>exited(adapter.pid));
    await until(async()=>(await invoke('mcp_approval_review'))===null);
    await until(()=>page.evaluate('!document.querySelector(".approval-review[open]")'));
    await assert.rejects(invoke('mcp_approval_respond',{
      proposalId:pending.proposalId,approved:true,password:null,
    }),/no longer pending/);
    const preserved = await native({command:'profile_get',id:profile.id});
    assert.equal(preserved.ok,true,preserved.error);
    assert.equal(preserved.state.profiles.document.revision,profile.revision);
    const removed = await native({command:'profile_delete',id:profile.id,expectedRevision:profile.revision});
    assert.equal(removed.ok,true,removed.error);
    if (reason==='provider switch') await select('acpClaude');
  }
}

test('all supported installed ACP agents negotiate restricted sessions and use authenticated Cockpit tools', {
  skip: process.env.OSG_MCP_ACP_ASSISTANT_NATIVE !== '1', timeout: 120000,
}, async () => {
  const page = await nativePage();
  const invoke = (command, args = {}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`,
  );
  let original;
  let originalMcp, credentialId, directClient;
  const markers = [];
  try {
    await until(() => page.evaluate(`Boolean(document.querySelector('.cockpit'))
      && typeof window.__TAURI_INTERNALS__?.invoke === 'function'`), Boolean, 45000);
    for (const [,, executable] of agents) {
      assert.ok(existsSync(join(fixtureRoot, `${executable}.exe`)), 'Build the controlled Rust fixtures first.');
    }
    original = await invoke('mcp_assistant_settings_get');
    if (original.provider === 'acpClaude') {
      await invoke('mcp_assistant_settings_select', { expectedRevision: original.selectionRevision, provider: 'off' });
    }
    const providers = await invoke('mcp_managed_acp_providers');
    assert.deepEqual(providers.map(value => [value.provider, value.installed, value.requiredMode]),
      agents.map(([provider,,, requiredMode]) => [provider, true, requiredMode]));
    const openAiSettings = async () => {
      await until(() => page.evaluate(`(() => {
        const settings = [...document.querySelectorAll('.sidebar-bottom button')]
          .find(button => (button.title || button.textContent.trim()) === 'Settings');
        if (!settings) return false; settings.click(); return true;
      })()`));
      await until(() => page.evaluate(`!!document.querySelector('[aria-label="Settings sections"]')`));
      await page.evaluate(`Array.from(document.querySelectorAll('[aria-label="Settings sections"] [role="tab"]'))
        .find(button => button.textContent.trim() === 'AI integration').click()`);
      await until(() => page.evaluate(`!!document.querySelector('#assistant-provider:not(:disabled)')`));
    };
    const pressEnter = async (shift = false) => {
      const key = { key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13, modifiers: shift ? 8 : 0 };
      await page.call('Input.dispatchKeyEvent', { ...key, type: 'keyDown', text: '\r' });
      await page.call('Input.dispatchKeyEvent', { ...key, type: 'keyUp' });
    };
    const toggleDrawer = () => page.evaluate(`document.querySelector('#assistant-drawer-toggle').click()`);
    const ensureDrawer = async () => {
      if (await page.evaluate(`document.querySelector('#assistant-drawer-toggle').ariaExpanded === 'false'`)) await toggleDrawer();
      await until(() => page.evaluate(`!!document.querySelector('#assistant-drawer.open #assistant-draft')`));
    };

    for (const [provider, selection, executable, requiredMode] of agents) {
      // This refuses a real provider before exercising any test-only behavior.
      const probe = await invoke('mcp_managed_acp_probe', { provider });
      assert.equal(probe.agentName, `SYNTHETIC ${executable}`,
        'Launch the dev Cockpit with the controlled fixture directory first on PATH.');
      assert.match(probe.answer.text, /SYNTHETIC/);
      assert.equal(probe.answer.stopReason, 'end_turn');
      await openAiSettings();
      if (provider === 'claude') {
        await until(() => page.evaluate(`document.querySelector('#assistant-tool-calls:not(:disabled)')?.value === 'collapsed'`));
        assert.deepEqual(await page.evaluate(`Array.from(document.querySelectorAll('.assistant-provider button'),
          button => button.textContent.trim()).filter(label => ['Save', 'Turn off', 'Check again'].includes(label))`), []);
      }
      const options = await page.evaluate(`Array.from(document.querySelector('#assistant-provider').options,
        option => [option.value, option.disabled])`);
      assert.deepEqual(options, ['off', ...agents.map(([, selection]) => selection)].map(value => [value, false]));
      await page.evaluate(`(() => {
        const select = document.querySelector('#assistant-provider');
        select.value = ${JSON.stringify(selection)}; select.dispatchEvent(new Event('change', {bubbles:true}));
      })()`);
      const selected = await until(() => invoke('mcp_assistant_settings_get'), value => value.provider === selection && value.ready);
      assert.ok(selected.connectionRevision > 0);
      if (provider === 'claude') {
        await until(() => page.evaluate(`!!document.querySelector('#assistant-provider-test:not(:disabled)')`));
        assert.ok(await page.evaluate(`Array.from(document.querySelectorAll('.toast[role="status"]'))
          .some(toast => toast.textContent.includes('Assistant provider saved.'))`));
        await page.evaluate(`document.querySelector('#assistant-provider-test').click()`);
        await until(() => page.evaluate(`Array.from(document.querySelectorAll('.toast[role="status"]'))
          .some(toast => toast.textContent.includes('Claude via ACP passed the connection test.'))`));
        for (const [id, value, field] of [['assistant-chat-model','fixture-chat','chatModel'], ['assistant-auto-model','fixture-auto','autoModel']]) {
          await until(() => page.evaluate(`!!document.querySelector('#${id}:not(:disabled) option[value="${value}"]')`));
          await page.evaluate(`(() => {
            const select = document.getElementById('${id}');
            select.value = '${value}'; select.dispatchEvent(new Event('change', {bubbles:true}));
          })()`);
          await until(() => invoke('mcp_assistant_settings_get'), valueRead => valueRead[field] === value);
        }
      }
      await until(() => page.evaluate(`!!document.querySelector('#assistant-drawer-toggle')`));
      await page.evaluate(`(() => {
        const toggle = document.querySelector('#assistant-drawer-toggle');
        if (toggle.getAttribute('aria-expanded') !== 'true') toggle.click();
      })()`);
      await until(() => page.evaluate(`!!document.querySelector('#assistant-drawer.open #assistant-draft')`));
      if (await page.evaluate(`!!document.querySelector('#assistant-new-conversation:not(:disabled)')`)) {
        await page.evaluate(`document.querySelector('#assistant-new-conversation').click()`);
      }
      const mode = 'select[aria-label="Assistant permissions"]';
      await until(() => page.evaluate(`!document.querySelector(${JSON.stringify(mode)}).disabled`));
      const modes = await page.evaluate(`Array.from(document.querySelector(${JSON.stringify(mode)}).options).map(option => option.textContent.trim())`);
      assert.deepEqual(modes, ['Ask', 'Auto', 'Yolo']);
      if (provider === 'claude') {
        const picker = await page.call('Runtime.evaluate', { userGesture:true, expression:`(() => {
          const select = document.querySelector(${JSON.stringify(mode)});
          select.focus(); select.showPicker();
          return Array.from(select.options, option => option.querySelector('svg path')?.getAttribute('d'));
        })()`, returnByValue:true });
        assert.deepEqual(picker.result.value.map(path => path?.split(' ').slice(0, 2).join(' ')), ['M5 10h14v11H5zM8','m14 7','M12 17']);
        await page.call('Input.dispatchKeyEvent', {type:'keyDown', key:'Escape', code:'Escape', windowsVirtualKeyCode:27});
        await page.call('Input.dispatchKeyEvent', {type:'keyUp', key:'Escape', code:'Escape', windowsVirtualKeyCode:27});
        assert.equal(await page.evaluate(`document.querySelector(${JSON.stringify(mode)}).value`), 'ask');
        assert.ok(await page.evaluate(`!!document.querySelector('[title="Current page: Settings · AI integration"]')`));
        const compact = await page.evaluate(`(() => {
          const dock = document.querySelector('.assistant-dock');
          const shell = document.querySelector('.cockpit');
          shell.classList.add('light');
          try { return {height:dock.offsetHeight, color:getComputedStyle(dock).backgroundColor}; }
          finally { shell.classList.remove('light'); }
        })()`);
        assert.deepEqual(compact, { height: 30, color: 'rgb(20, 25, 31)' });
        assert.equal(await page.evaluate(`!!document.querySelector('[aria-label="Close assistant"], label[for="assistant-draft"]')`), false);
      }
      const view = provider === 'claude' ? 'Profiles' : 'Activity';
      await page.evaluate(`document.querySelector('nav[aria-label="Main navigation"] button[title="${view}"]').click()`);
      await ensureDrawer();
      await until(() => page.evaluate(`!!document.querySelector('[title="Current page: ${view}"]')`));
      const before = records(provider).length;
      const fill = message => page.evaluate(`(() => {
        const input = document.querySelector('#assistant-draft'); input.value = ${JSON.stringify(message)};
        input.dispatchEvent(new Event('input', {bubbles:true}));
      })()`);
      await fill('Check the controlled synthetic Cockpit transport.');
      await page.evaluate(`(() => {
        const input = document.querySelector('#assistant-draft'); input.focus();
        input.setSelectionRange(input.value.length, input.value.length);
      })()`);
      await pressEnter(true);
      assert.ok(await page.evaluate(`document.querySelector('#assistant-draft').value.endsWith(${JSON.stringify('\n')})`),
        'Shift+Enter inserts a newline without sending.');
      assert.ok(records(provider).slice(before).every(record => !record.bridgePresent),
        'Shift+Enter does not open an Assistant turn. Model discovery can finish in the background.');
      await until(async () => {
        if (await page.evaluate(`document.querySelector('#assistant-draft')?.value === ''`))
          await fill('Check the controlled synthetic Cockpit transport.\n');
        return page.evaluate(`!!document.querySelector('#assistant-submit:not(:disabled)')`);
      });
      await pressEnter();
      const result = await until(() => page.evaluate(`(() => {
        const turn = document.querySelector('#assistant-drawer [data-turn-outcome]:last-of-type');
        return turn && {outcome:turn.dataset.turnOutcome,text:turn.textContent};
      })()`));
      assert.equal(result.outcome, 'completed', result.text);
      assert.ok(result.text.includes(`SYNTHETIC ${executable}: restricted transport and authenticated Cockpit MCP bridge verified.`));
      assert.equal(await page.evaluate(`document.querySelector('#assistant-drawer .answer strong')?.textContent`), `SYNTHETIC ${executable}:`);
      if (provider === 'claude') {
        assert.equal(await page.evaluate(`document.querySelectorAll('#assistant-drawer ul[aria-label="Native operations"]').length`), 0,
          'Tool calls are collapsed by default.');
        await page.evaluate(`document.querySelector('#assistant-drawer details:not([open]) summary[aria-label="Tool calls"]').click()`);
        await until(() => page.evaluate(`!!document.querySelector('#assistant-drawer details[open] [aria-label="Native operations"] li')`));
        await page.evaluate(`(() => {
          const target = document.querySelector('.topbar');
          target.dispatchEvent(new PointerEvent('pointerdown', {bubbles:true,button:0}));
          target.click();
        })()`);
        assert.equal(await page.evaluate(`document.querySelector('#assistant-drawer-toggle').ariaExpanded`), 'true',
          'Clicking outside the panel keeps it open.');
        await openAiSettings();
        await page.evaluate(`(() => {
          const select = document.querySelector('#assistant-tool-calls');
          select.value = 'expanded'; select.dispatchEvent(new Event('change', {bubbles:true}));
        })()`);
        await until(() => page.evaluate(`document.querySelector('#assistant-tool-calls:not(:disabled)')?.value === 'expanded'`));
        await ensureDrawer();
        await until(() => page.evaluate(`!!document.querySelector('#assistant-drawer ul[aria-label="Native operations"] li')`));
        const release = join(fixtureRoot, `${executable}.release-background`);
        markers.push(release);
        const beforeBackground = records(provider).length;
        await fill('Finish this turn while hidden. SYNTHETIC_BACKGROUND');
        await page.evaluate(`document.querySelector('#assistant-submit').click()`);
        await until(() => records(provider).slice(beforeBackground).some(record => record.event === 'waitingInBackground'));
        await toggleDrawer();
        await until(() => page.evaluate(`document.querySelector('#assistant-drawer-toggle').ariaExpanded === 'false'
          && document.querySelector('#assistant-drawer-toggle').textContent.includes('Working')`));
        writeFileSync(release, 'continue the isolated fixture turn');
        await until(() => page.evaluate(`Array.from(document.querySelectorAll('#assistant-drawer [data-turn-outcome="completed"]'))
          .some(turn => turn.textContent.includes('SYNTHETIC_BACKGROUND'))`));
        assert.equal(await page.evaluate(`document.querySelector('#assistant-drawer-toggle').ariaExpanded`), 'false',
          'The turn completes while the panel stays hidden.');
        assert.ok(records(provider).slice(beforeBackground).some(record => record.event === 'finishedInBackground'));
        await ensureDrawer();
      }
      const observed = records(provider).slice(before);
      assert.ok(observed.some(record => record.event === 'restricted' && record.mode === requiredMode));
      assert.ok(observed.some(record => record.event === 'effectsDenied'));
      assert.ok(observed.some(record => record.event === 'bridgeVerified' && record.wrongTokenRejected && record.tool === 'profile_status'));
      assert.ok(observed.some(record => record.event === 'largeToolUpdate' && record.bytes > 64 * 1024));
      assert.ok(observed.some(record => record.event === 'pageContext' && record.view === view.toLowerCase()),
        'The next ACP prompt receives the current Cockpit route.');
      const started = observed.find(record => record.event === 'started');
      assert.ok(started);
      assert.notEqual(started.cwd.toLowerCase(), process.cwd().toLowerCase());
      await until(() => exited(started.pid));
      assert.equal(existsSync(started.cwd), false, 'The isolated turn workspace is removed.');
      if (provider !== 'claude' && provider !== 'codex') continue;
      if (provider === 'claude') {
        await verifyDestructiveDecisions({ page, invoke, fill, provider });
        await verifyProviderRetirement({page,invoke,fill,ensureDrawer});
      }

      const beforeWait = records(provider).length;
      await page.evaluate(`(() => {
        const select = document.querySelector(${JSON.stringify(mode)});
        select.value = ${JSON.stringify(provider === 'codex' ? 'yolo' : 'auto')};
        select.dispatchEvent(new Event('change', {bubbles:true}));
      })()`);
      await until(() => page.evaluate(`document.querySelector(${JSON.stringify(mode)} + ':not(:disabled)')?.value === ${JSON.stringify(provider === 'codex' ? 'yolo' : 'auto')}`));
      await fill(provider === 'codex' ? 'Verify the saved profile receipt. SYNTHETIC_RECEIPT'
        : 'Save a prepared profile, then review the disposable profile deletion. SYNTHETIC_AUTO');
      await until(() => page.evaluate(`document.querySelector('#assistant-submit:not(:disabled)')?.textContent.trim() === 'Send'`));
      await page.evaluate(`document.querySelector('#assistant-submit').click()`);
      if (provider === 'claude') {
        await until(() => records(provider).slice(beforeWait).some(record => record.event === 'autoRoutineComplete'));
        await verifyAssistantNotifications(page, toggleDrawer);
        const release = join(fixtureRoot, `${executable}.continue-auto-destructive`);
        markers.push(release);
        writeFileSync(release, 'continue to the destructive fixture action');
        const approval = await until(() => page.evaluate(`(() => {
          const section = document.querySelector('#assistant-pending-approval');
          return section && {title:section.querySelector('h3')?.textContent, summary:section.querySelector('p')?.textContent};
        })()`), value => value?.summary?.includes('Auto flagged this action as potentially destructive.'));
        assert.equal(approval.title, 'Approve profile deletion?');
        assert.equal(await page.evaluate(`document.querySelector('#assistant-submit').textContent.trim()`), 'Stop');
      } else {
        await until(() => page.evaluate(`document.querySelector('#assistant-streaming-text')?.textContent.includes('SYNTHETIC')`));
        assert.equal(await page.evaluate(`document.querySelector('#assistant-submit').textContent.trim()`), 'Stop');
      }
      await page.evaluate(`document.querySelector('#assistant-submit').click()`);
      await until(() => page.evaluate(`!!document.querySelector('#assistant-drawer [data-turn-outcome="stopped"]')`));
      await until(() => records(provider).slice(beforeWait).some(record => record.event === 'cancelled'));
      const waitRecords = records(provider).slice(beforeWait);
      if (provider === 'claude') {
        const ordinary = waitRecords.findIndex(record => record.event === 'autoRoutineComplete');
        const classifier = waitRecords.findIndex(record => record.event === 'classifier'
          && record.model === 'fixture-auto' && !record.bridgePresent && record.verdict === 'DESTRUCTIVE');
        assert.ok(ordinary >= 0 && classifier > ordinary,
          'Auto saves an ordinary prepared profile before classifying the later destructive action.');
        assert.equal(waitRecords.findIndex(record => record.event === 'classifier'), classifier,
          'The fixture receives one classifier call for the destructive action only.');
        assert.ok(waitRecords.some(record => record.event === 'modelSelected' && record.model === 'fixture-chat' && record.bridgePresent));
        const deletion = waitRecords.find(record => record.event === 'autoDeleteReturned');
        assert.ok(deletion && deletion.result.data?.state === 'awaiting-approval',
          'Auto publishes the destructive action for native review without approving it.');
        assert.equal(await invoke('mcp_approval_review'), null,
          'Stopping the turn removes the pending native review.');
        const retained = await invoke('gateway_request', { request: {
          command: 'profile_get', id: waitRecords.find(record => record.event === 'autoDeleteRequested').profileId,
          clientId: 'native-acp-auto-review-acceptance',
        } });
        assert.equal(retained.ok, true, retained.error);
        assert.equal(retained.state.profiles.document.id, waitRecords.find(record => record.event === 'autoDeleteRequested').profileId,
          'The disposable profile remains saved after the unapproved delete is cancelled.');
      }
      const stopped = waitRecords.findLast(record => record.event === 'started');
      await until(() => exited(stopped.pid));
      assert.equal(existsSync(stopped.cwd), false);
      if (provider === 'codex') {
        assert.ok(waitRecords.some(record => record.event === 'yoloProtectedComplete'),
          'Yolo completes a protected action with no confirmation in the isolated Cockpit.');
        const { profile, operationId } = records(provider).slice(beforeWait).find(record => record.event === 'profileCreated');
        await verifySavedProfileNavigation({ page, profile, operationId });
        await until(() => page.evaluate(`!!document.querySelector('[title="Current page: Profiles · ACP receipt fixture"]')`));
        const beforeProfile = records(provider).length;
        await fill('Check this profile.');
        await page.evaluate(`document.querySelector('#assistant-submit').click()`);
        await until(() => records(provider).slice(beforeProfile).some(record =>
          record.event === 'pageContext' && record.view === 'profiles' && record.entityId === profile.id));
        await until(() => page.evaluate(`document.querySelector('#assistant-submit').textContent.trim() === 'Send'`));
      }

      const marker = join(fixtureRoot, `${executable}.missing-mode`);
      markers.push(marker);
      writeFileSync(marker, 'controlled missing restricted mode');
      await assert.rejects(invoke('mcp_managed_acp_probe', { provider }), /does not advertise the required restricted mode/);
      rmSync(marker);
    }

    await page.evaluate('window.__assistantBeforeReload = true');
    await page.call('Page.reload', {});
    await until(() => page.evaluate(`!window.__assistantBeforeReload && !!document.querySelector('#assistant-drawer-toggle')`));
    await ensureDrawer();
    await until(() => page.evaluate(`document.querySelector('select[aria-label="Assistant permissions"]:not(:disabled)')?.value === 'yolo'`));
    assert.equal(await page.evaluate(`document.querySelector('select[aria-label="Assistant permissions"]').value`), 'yolo',
      'The selected permission mode returns after the Cockpit view reloads.');

    // An external Codex-equivalent client uses the public MCP transport
    // directly while the built-in assistant is off. No ACP turn is involved.
    const active = await invoke('mcp_assistant_settings_get');
    await invoke('mcp_assistant_settings_select', { expectedRevision: active.selectionRevision, provider: 'off' });
    assert.equal((await invoke('mcp_assistant_settings_get')).provider, 'off');
    originalMcp = await invoke('mcp_settings_get');
    const credential = await invoke('mcp_credential_create', {
      name: 'Synthetic ACP acceptance external operator', scope: 'write',
      expectedSettingsRevision: originalMcp.settingsRevision,
    });
    credentialId = credential.credential.id;
    const reservation = createServer();
    await new Promise(resolve => reservation.listen(0, '127.0.0.1', resolve));
    const port = reservation.address().port;
    await new Promise(resolve => reservation.close(resolve));
    const mcpCurrent = await invoke('mcp_settings_get');
    const listening = await invoke('mcp_settings_update', { settings: {
      enabled: true, port, expectedSettingsRevision: mcpCurrent.settingsRevision,
    } });
    await until(() => invoke('mcp_settings_get'), value => value.running);
    const beforeDirect = agents.map(([provider]) => records(provider).length);
    const requests = [];
    directClient = new Client({ name: 'Synthetic external MCP client', version: '1' }, { capabilities: {} });
    await directClient.connect(new StreamableHTTPClientTransport(new URL(listening.endpoint), {
      requestInit: { headers: { Authorization: `Bearer ${credential.token}` } },
      reconnectionOptions: { maxRetries: 0 },
      fetch: async (url, init) => {
        if (typeof init?.body === 'string') {
          const value = JSON.parse(init.body);
          for (const message of Array.isArray(value) ? value : [value]) {
            requests.push({ method: message.method, tool: message.params?.name });
          }
        }
        return fetch(url, init);
      },
    }));
    assert.ok((await directClient.listTools()).tools.some(tool => tool.name === 'profiles_list'));
    const profiles = await directClient.callTool({ name: 'profiles_list', arguments: { limit: 1 } });
    const result = profiles.structuredContent ?? JSON.parse(profiles.content.find(part => part.type === 'text').text);
    assert.equal(profiles.isError ?? false, false);
    assert.equal(result.ok, true);
    assert.ok(requests.some(request => request.method === 'tools/call' && request.tool === 'profiles_list'));
    assert.ok(requests.every(request => request.tool !== 'assistant_turn_start'));
    assert.deepEqual(agents.map(([provider]) => records(provider).length), beforeDirect,
      'Direct external MCP tools must not launch either ACP provider.');

    const disabled = await invoke('mcp_assistant_settings_get');
    const claude = await invoke('mcp_assistant_settings_select', { expectedRevision: disabled.selectionRevision, provider: 'acpClaude' });
    assert.deepEqual([claude.chatModel, claude.autoModel], ['fixture-chat','fixture-auto']);
    const discoveryStart = records('claude').length;
    const models = await directClient.callTool({ name: 'assistant_models_get', arguments: {
      selectionRevision: claude.selectionRevision, connectionRevision: claude.connectionRevision,
    } });
    const discovered = models.structuredContent ?? JSON.parse(models.content.find(part => part.type === 'text').text);
    assert.ok(discovered.data?.options.some(option => option.id === 'fixture-auto'), JSON.stringify(discovered));
    const discoveryRecords = records('claude').slice(discoveryStart);
    assert.ok(discoveryRecords.some(record => record.event === 'session' && !record.bridgePresent));
    assert.ok(discoveryRecords.every(record => !['modelSelected', 'preflight', 'effectsDenied'].includes(record.event)));
    const reset = await directClient.callTool({ name: 'assistant_models_save', arguments: {
      operationId: crypto.randomUUID(), selectionRevision: claude.selectionRevision, modelRevision: claude.modelRevision,
      models: { chatModel: null, autoModel: null },
    } });
    const resetResult = reset.structuredContent ?? JSON.parse(reset.content.find(part => part.type === 'text').text);
    assert.equal(resetResult.data?.chatModel, null, JSON.stringify(resetResult));
    assert.equal(resetResult.data?.autoModel, null, JSON.stringify(resetResult));
  } finally {
    for (const marker of markers) rmSync(marker, { force: true });
    if (directClient) await directClient.close();
    if (credentialId) {
      const current = await invoke('mcp_settings_get');
      await invoke('mcp_credential_revoke', { id: credentialId, expectedSettingsRevision: current.settingsRevision });
    }
    if (originalMcp) {
      const current = await invoke('mcp_settings_get');
      await invoke('mcp_settings_update', { settings: {
        enabled: originalMcp.enabled, port: originalMcp.port, expectedSettingsRevision: current.settingsRevision,
      } });
    }
    if (original) {
      const current = await invoke('mcp_assistant_settings_get');
      await invoke('mcp_assistant_settings_select', { expectedRevision: current.selectionRevision, provider: original.provider });
    }
    page.close();
  }
});
