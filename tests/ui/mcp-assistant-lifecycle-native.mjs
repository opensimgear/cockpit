import assert from 'node:assert/strict';
import {execFileSync, spawn} from 'node:child_process';
import {once} from 'node:events';
import {existsSync, readFileSync} from 'node:fs';
import {createServer} from 'node:net';
import {join, resolve} from 'node:path';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from './mcp-approval-page.mjs';

async function loopbackPort() {
  const reservation = createServer();
  await new Promise((ok,fail)=>reservation.once('error',fail).listen(0,'127.0.0.1',ok));
  const {port} = reservation.address();
  await new Promise(ok=>reservation.close(ok));
  return port;
}

test('Assistant preserves a live turn and draft across navigation, fences Stop and restores modes independently of MCP', {
  skip: process.platform!=='linux' || process.env.OSG_MCP_ASSISTANT_LIFECYCLE!=='1',
  timeout:135000,
}, async context => {
  const executable = process.env.OSG_MCP_RESTART_EXECUTABLE;
  const root = process.env.OSG_ACP_NATIVE_FIXTURE_DIR;
  const adapter = 'claude-agent-acp';
  assert.ok(executable && root && process.env.OSG_SQLITE_DATABASE && process.env.OSG_MCP_WEBKIT_URL);
  assert.equal(root,process.env.HOME,'Use the disposable Linux approval runner.');
  assert.equal(process.env.PATH.split(':')[0],root);
  assert.ok(existsSync(join(root,adapter)));
  const records = () => {
    const file = join(root,adapter+'.jsonl');
    return existsSync(file) ? readFileSync(file,'utf8').split(/\r?\n/).slice(0,-1).map(row=>JSON.parse(row)) : [];
  };
  let app, page, reader;
  const invoke = (command,args={})=>page.evaluate(
    'window.__TAURI_INTERNALS__.invoke('+JSON.stringify(command)+','+JSON.stringify(args)+')',
  );
  const external = ()=>invoke('mcp_settings_get');
  const assistant = ()=>invoke('mcp_assistant_settings_get');
  const select = async provider=>invoke('mcp_assistant_settings_select',{
    provider,expectedRevision:(await assistant()).selectionRevision,
  });
  const waitFor = expression=>until(()=>page.evaluate(expression));
  async function start() {
    app = spawn(executable,[],{stdio:'ignore'});
    await once(app,'spawn');
    page = await nativePage();
    await waitFor("typeof window.__TAURI_INTERNALS__?.invoke === 'function' && !!document.querySelector('.cockpit')");
    const db = await invoke('persistence_status');
    assert.equal(db.processId,app.pid);
    assert.equal(resolve(db.path),resolve(process.env.OSG_SQLITE_DATABASE));
  }
  async function close() {
    await reader?.close().catch(()=>{});
    page?.close();
    if (app && app.exitCode===null && app.signalCode===null) {
      const exited = once(app,'exit');
      assert.ok(app.kill(),'Only interrupt the child launched by the isolated fixture.');
      await exited;
    }
  }
  context.after(close);

  // The runner creates a private Xvfb display. Address the exact window owned
  // by this process so key events cannot reach an unrelated desktop client.
  const key = name=>{
    const x11 = (...args)=>execFileSync('xdotool',args,{encoding:'utf8',timeout:3000}).trim();
    const [window] = x11('search','--onlyvisible','--pid',String(app.pid)).split('\n');
    assert.equal(x11('getwindowpid',window),String(app.pid));
    x11('windowfocus','--sync',window,'key','--window',window,name);
  };
  const draft = ()=>page.evaluate("document.querySelector('#assistant-draft').value");
  const fill = message=>page.evaluate("(() => {const input=document.querySelector('#assistant-draft');"
    +"input.focus();input.value="+JSON.stringify(message)+";input.setSelectionRange(input.value.length,input.value.length);"
    +"input.dispatchEvent(new Event('input',{bubbles:true}));})()");
  async function open() {
    await waitFor("!!document.querySelector('#assistant-drawer-toggle')");
    await page.evaluate("document.querySelector('#assistant-drawer-toggle[aria-expanded=false]').click()");
    await waitFor("document.querySelector('#assistant-drawer.open #assistant-draft')===document.activeElement");
  }
  async function navigate(view) {
    const selector = 'nav[aria-label="Main navigation"] button[title="'+view+'"]';
    await page.evaluate('document.querySelector('+JSON.stringify(selector)+').click()');
    await waitFor('!!document.querySelector('+JSON.stringify('[title="Current page: '+view+'"]')+')');
  }

  await start();
  assert.equal((await assistant()).provider,'off');
  assert.equal(await page.evaluate("document.querySelector('#assistant-drawer-toggle')===null"),true);
  assert.deepEqual(records(),[],'Disabled Assistant must not start an adapter.');
  const credential = await invoke('mcp_credential_create',{
    name:'Independent reader',scope:'read',expectedSettingsRevision:(await external()).settingsRevision,
  });
  const initial = await invoke('mcp_settings_update',{settings:{
    enabled:true,port:await loopbackPort(),expectedSettingsRevision:(await external()).settingsRevision,
  }});
  async function connect() {
    await until(async()=>(await external()).running);
    reader = new Client({name:'Independent reader',version:'1'});
    await reader.connect(new StreamableHTTPClientTransport(new URL(initial.endpoint),{
      requestInit:{headers:{Authorization:'Bearer '+credential.token}},reconnectionOptions:{maxRetries:0},
    }));
  }
  async function readOnly() {
    const config = await external();
    assert.equal(config.endpoint,initial.endpoint);
    assert.equal(config.settingsRevision,initial.settingsRevision);
    const reply = await reader.callTool({name:'profile_status',arguments:{}});
    assert.equal(reply.structuredContent.ok,true);
    assert.equal((await reader.listTools()).tools.some(tool=>tool.name==='profile_create'),false);
  }
  await connect();
  await readOnly();
  const probe = await invoke('mcp_managed_acp_probe',{provider:'claude'});
  assert.equal(probe.agentName,'SYNTHETIC '+adapter);
  await select('acpClaude');
  await until(assistant,value=>value.ready && value.provider==='acpClaude');
  await open();
  await navigate('Profiles');

  const picker = 'select[aria-label="Assistant permissions"]';
  const mode = ()=>page.evaluate('document.querySelector('+JSON.stringify(picker+':not(:disabled)')+')?.value');
  await until(mode,value=>value==='ask');
  const first = records().length;
  const observed = ()=>records().slice(first);
  const marker = 'Hold this read-only request.';
  await fill(marker);
  key('shift+Return');
  await until(draft,text=>text===marker+'\n');
  assert.equal(observed().some(row=>row.bridgePresent),false);
  await fill((await draft())+'SYNTHETIC_RESET_WAIT');
  await waitFor("!!document.querySelector('#assistant-submit:not(:disabled)')");
  key('Return');
  const active = await until(()=>observed().find(row=>row.event==='resetHistory' && row.phase==='waiting'));
  assert.equal(active.historyTurns,0);
  assert.deepEqual(observed().filter(row=>row.event==='pageContext').map(row=>row.view),['profiles']);
  await waitFor("document.querySelector('#assistant-streaming-text')?.textContent.includes('SYNTHETIC')");
  assert.equal(await page.evaluate('document.querySelector('+JSON.stringify(picker)+').disabled'),true);
  const followup = 'Continue in the new view. SYNTHETIC_RESET_NEXT';
  await fill(followup);
  key('Escape');
  await waitFor("document.querySelector('#assistant-drawer-toggle[aria-expanded=false]')===document.activeElement");
  assert.ok(await page.evaluate("document.querySelector('#assistant-drawer[aria-hidden=true]').inert"));
  await navigate('Activity');
  await waitFor("document.querySelector('#assistant-drawer-toggle[aria-expanded=false]')?.textContent.includes('Working')");
  await readOnly();
  await open();
  assert.equal(await draft(),followup);
  assert.equal(observed().some(row=>row.event==='resetCancelled'),false);
  assert.equal(await page.evaluate("document.querySelector('#assistant-submit').textContent.trim()"),'Stop');
  await page.evaluate("document.querySelector('#assistant-submit').click()");
  const late = await until(()=>observed().find(row=>row.event==='resetCancelled' && row.pid===active.pid));
  assert.equal(late.lateChunkSent,true);
  await waitFor("!!document.querySelector('[data-turn-outcome=stopped]')");
  assert.equal(await draft(),followup);
  await waitFor("document.querySelector('#assistant-submit:not(:disabled)')?.textContent.trim()==='Send'");
  await page.evaluate("document.querySelector('#assistant-draft').focus()");
  key('Return');
  await waitFor("!!document.querySelector('[data-turn-outcome=completed]')");
  const replacement = observed().find(row=>row.event==='resetHistory' && row.phase==='next');
  assert.notEqual(replacement.pid,active.pid);
  assert.equal(replacement.historyTurns,0,'A stopped turn must stay out of subsequent adapter history.');
  const verified = ()=>observed().filter(row=>row.event==='bridgeVerified' && row.tool==='profile_status' && row.wrongTokenRejected);
  assert.equal(verified().length,2,'Each turn must access the authenticated native tool.');
  assert.deepEqual(observed().filter(row=>row.event==='pageContext').map(row=>row.view),['profiles','activity']);
  assert.deepEqual(await page.evaluate("Array.from(document.querySelectorAll('#assistant-drawer [data-turn-outcome]'),node=>node.dataset.turnOutcome)"),
    ['stopped','completed']);
  const transcript = await page.evaluate("document.querySelector('#assistant-drawer .conversation').textContent");
  assert.equal(transcript.includes('SYNTHETIC_OLD_RESET_LATE'),false);
  assert.ok(transcript.includes(followup));
  assert.ok(transcript.includes('Any completed native actions are listed below.'));
  assert.equal(await page.evaluate("document.querySelector('[data-turn-outcome=completed] .answer strong')?.textContent"),'SYNTHETIC '+adapter+':');
  const turn = '#assistant-drawer [data-turn-outcome=completed]';
  assert.equal(await page.evaluate('document.querySelector('+JSON.stringify(turn+' [aria-label="Native operations"]')+')===null'),true);
  await page.evaluate('document.querySelector('+JSON.stringify(turn+' details:not([open]) summary[aria-label="Tool calls"]')+').click()');
  await waitFor('!!document.querySelector('+JSON.stringify(turn+' [aria-label="Native operations"] li')+')');
  assert.equal(await invoke('mcp_approval_review'),null);
  await readOnly();

  // Exercise the real picker, interrupt only our process and check what the
  // new renderer displays from the same database. No turn runs under Yolo.
  for (const permission of ['auto','yolo','ask']) {
    await page.evaluate('(() => {const node=document.querySelector('+JSON.stringify(picker)+');'
      +'if (node.disabled) throw Error("Permission selector is disabled");'
      +'node.value='+JSON.stringify(permission)+';node.dispatchEvent(new Event("change",{bubbles:true}));})()');
    await until(mode,value=>value===permission);
    const previous = app.pid;
    await close();
    await start();
    assert.notEqual(app.pid,previous);
    await connect();
    await readOnly();
    await open();
    await until(mode,value=>value===permission);
    assert.equal(await draft(),'');
    assert.equal(await page.evaluate("document.querySelectorAll('#assistant-drawer [data-turn-outcome]').length"),0);
  }
  assert.equal(verified().length,2,'Restoring an access mode must not open another turn.');
  await select('off');
  await waitFor("document.querySelector('#assistant-drawer-toggle')===null");
  await readOnly();
  await reader.close();
  await invoke('mcp_credential_revoke',{id:credential.credential.id,expectedSettingsRevision:(await external()).settingsRevision});
  context.diagnostic(JSON.stringify({pages:['profiles','activity'],lateChunkExcluded:true,restoredModes:['auto','yolo','ask'],
    directReadWhileDisabled:true}));
});
