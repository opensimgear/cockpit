import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {isAbsolute, join, resolve} from 'node:path';
import test from 'node:test';
import {nativePage, until} from '../../scripts/reactive/cdp.mjs';

const fixtureRoot = resolve(process.env.OSG_ACP_NATIVE_FIXTURE_DIR??'.tmp/acp-native');
const executable = 'claude-agent-acp';
const seed = 'Seed this private conversation. SYNTHETIC_RESET_SEED';
const waiting = 'Keep this read-only turn active. SYNTHETIC_RESET_WAIT';
const next = 'Start a clean private conversation. SYNTHETIC_RESET_NEXT';

function records() {
  const path = join(fixtureRoot,`${executable}.jsonl`);
  if (!existsSync(path)) return [];
  const lines = readFileSync(path,'utf8').split(/\r?\n/);
  lines.pop(); // A live adapter may be writing the final record.
  return lines.map(line=>JSON.parse(line));
}

function exited(pid) {
  try { process.kill(pid,0); return false; }
  catch (error) {
    if (error.code==='ESRCH') return true;
    throw error;
  }
}

test('New conversation retires a live read-only ACP turn and discards its late output and history', {
  skip: process.platform!=='win32' || process.env.OSG_MCP_ACP_NEW_CONVERSATION_NATIVE!=='1',
  timeout:60000,
}, async context => {
  assert.ok(process.env.OSG_SQLITE_DATABASE,'Use a disposable native database and controlled adapter PATH.');
  assert.ok(existsSync(join(fixtureRoot,`${executable}.exe`)),'Build the controlled Rust ACP fixtures first.');
  const page = await nativePage();
  const invoke = (command,args={}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  const select = async provider => invoke('mcp_assistant_settings_select',{
    provider,expectedRevision:(await invoke('mcp_assistant_settings_get')).selectionRevision,
  });
  const observedFrom = records().length;
  const observed = () => records().slice(observedFrom);
  let original;
  let oldAdapter;
  let selectedFixture=false;
  try {
    await until(()=>page.evaluate("typeof window.__TAURI_INTERNALS__?.invoke === 'function'"));
    const database = await invoke('persistence_status');
    assert.equal(resolve(database.path).toLowerCase(),resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    original = await invoke('mcp_assistant_settings_get');
    assert.equal(original.provider,'off','Start this focused fixture with the Assistant off in the disposable database.');
    const originalMode = (await invoke('persistence_ui_read')).entries['assistant-permission-mode'];
    const originalMcp = await invoke('mcp_settings_get');
    // The fixture launcher must prepend fixtureRoot to the native app's PATH.
    // Refuse an ordinary provider or an old fixture before sending a UI turn.
    const probe = await invoke('mcp_managed_acp_probe',{provider:'claude'});
    assert.equal(probe.agentName,`SYNTHETIC ${executable}`,'Use the controlled installed adapter.');
    assert.match(probe.answer.text,/SYNTHETIC/);
    await until(()=>observed().some(row=>row.event==='started' && row.conversationReset===true));
    await select('acpClaude');
    selectedFixture=true;
    await until(()=>invoke('mcp_assistant_settings_get'),settings=>settings.provider==='acpClaude'&&settings.ready);
    await until(()=>page.evaluate("!!document.querySelector('#assistant-drawer-toggle')"));
    await page.evaluate(`(() => {
      const toggle=document.querySelector('#assistant-drawer-toggle');
      if (toggle.getAttribute('aria-expanded')!=='true') toggle.click();
    })()`);
    await until(()=>page.evaluate("!!document.querySelector('#assistant-drawer.open #assistant-draft')"));
    const send = async prompt => {
      await page.evaluate(`(() => {
        const input=document.querySelector('#assistant-draft');
        input.value=${JSON.stringify(prompt)};
        input.dispatchEvent(new Event('input',{bubbles:true}));
      })()`);
      await until(()=>page.evaluate("document.querySelector('#assistant-submit:not(:disabled)')?.textContent.trim()==='Send'"));
      await page.evaluate("document.querySelector('#assistant-submit').click()");
    };

    await send(seed);
    const seeded = await until(()=>observed().find(row=>row.event==='resetHistory'&&row.phase==='seed'));
    assert.equal(seeded.historyTurns,0);
    await until(()=>page.evaluate("!!document.querySelector('#assistant-drawer [data-turn-outcome=completed]')"));
    await send(waiting);
    const active = await until(()=>observed().find(row=>row.event==='resetHistory'&&row.phase==='waiting'));
    assert.equal(active.historyTurns,1,'The control turn receives the completed seed history.');
    assert.equal(active.hasSeed,true);
    oldAdapter = observed().find(row=>row.event==='started'&&row.pid===active.pid);
    assert.ok(oldAdapter && isAbsolute(oldAdapter.cwd));
    assert.notEqual(resolve(oldAdapter.cwd).toLowerCase(),process.cwd().toLowerCase());
    assert.ok(existsSync(oldAdapter.cwd),'The exact old adapter still owns its private workspace.');
    assert.equal(exited(oldAdapter.pid),false);
    assert.equal(await page.evaluate("document.querySelector('#assistant-submit').textContent.trim()"),'Stop');
    const resetAt = performance.now();
    await page.evaluate("document.querySelector('#assistant-new-conversation:not(:disabled)').click()");
    await until(()=>page.evaluate(`(() => {
      const draft=document.querySelector('#assistant-draft');
      return draft?.value==='' && document.activeElement===draft
        && !!document.querySelector('#assistant-new-conversation:not(:disabled)')
        && !document.querySelector('#assistant-drawer .turn')
        && !document.querySelector('#assistant-streaming-text');
    })()`));

    // Start the replacement immediately: old cancellation/settlement may still
    // be finishing, and must not overwrite this new request's UI or authority.
    await send(next);
    const fresh = await until(()=>observed().find(row=>row.event==='resetHistory'&&row.phase==='next'));
    assert.notEqual(fresh.pid,oldAdapter.pid);
    assert.equal(fresh.historyTurns,0,'New conversation must omit the previous completed seed turn.');
    assert.equal(fresh.hasSeed,false);
    const cancelled = await until(()=>observed().find(row=>row.event==='resetCancelled'&&row.pid===oldAdapter.pid));
    assert.equal(cancelled.lateChunkSent,true,'The old adapter deliberately emits text after session/cancel.');
    await until(()=>exited(oldAdapter.pid)&&!existsSync(oldAdapter.cwd),Boolean,8000);
    const reapedMs = Math.round(performance.now()-resetAt);
    assert.ok(reapedMs<8000,`The old adapter and private workspace must be reaped promptly (${reapedMs} ms).`);
    await until(()=>page.evaluate(`(() => {
      const turns=document.querySelectorAll('#assistant-drawer [data-turn-outcome]');
      return turns.length===1 && turns[0].dataset.turnOutcome==='completed'
        && turns[0].textContent.includes(${JSON.stringify(next)});
    })()`));
    const transcript = await page.evaluate("document.querySelector('#assistant-drawer .conversation').textContent");
    for (const oldText of [seed,waiting,'SYNTHETIC_OLD_RESET_LATE']) assert.equal(transcript.includes(oldText),false);
    assert.equal(await invoke('mcp_approval_review'),null,'The read-only fixture creates no native review.');
    assert.deepEqual((await invoke('persistence_ui_read')).entries['assistant-permission-mode'],originalMode);
    const afterMcp = await invoke('mcp_settings_get');
    for (const field of ['enabled','port','settingsRevision','credentials']) assert.deepEqual(afterMcp[field],originalMcp[field]);
    context.diagnostic(JSON.stringify({retiredPid:oldAdapter.pid,replacementPid:fresh.pid,reapedMs,
      gracefulCancelAcknowledged:true,lateProviderChunkSent:true,lateOutputVisible:false,
      freshHistoryTurns:fresh.historyTurns}));
  } finally {
    try {
      if (selectedFixture) await select(original.provider);
      await until(()=>observed().filter(row=>row.event==='started').every(row=>
        exited(row.pid)&&!existsSync(row.cwd)),Boolean,8000);
    } finally { page.close(); }
  }
});
