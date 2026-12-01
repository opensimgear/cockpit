import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {createServer} from 'node:net';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from '../../scripts/reactive/cdp.mjs';

async function freePort() {
  const server = createServer();
  await new Promise((resolve,reject) => server.once('error',reject).listen(0,'127.0.0.1',resolve));
  const {port} = server.address();
  await new Promise(resolve => server.close(resolve));
  return port;
}

test('running Cockpit selects an exact saved profile without changing the applied owner', {
  skip:process.env.OSG_MCP_PROFILE_SELECT_NATIVE !== '1', timeout:60_000,
}, async () => {
  const page = await nativePage();
  const invoke = (command,args = {}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  const settings = () => invoke('mcp_settings_get');
  const configure = async (enabled,port) => invoke('mcp_settings_update', {settings:{
    enabled,port,expectedSettingsRevision:(await settings()).settingsRevision,
  }});
  const credentials = [];
  const clients = [];
  let initial, writer;
  const connect = async (endpoint,scope) => {
    const record = await invoke('mcp_credential_create', {
      name:`Profile selection ${scope} fixture`,scope,expectedSettingsRevision:(await settings()).settingsRevision,
    });
    credentials.push(record.credential.id);
    const client = new Client({name:`Profile selection ${scope} fixture`,version:'1'});
    clients.push(client);
    await client.connect(new StreamableHTTPClientTransport(new URL(endpoint), {
      requestInit:{headers:{Authorization:`Bearer ${record.token}`}},reconnectionOptions:{maxRetries:0},
    }));
    return client;
  };
  const call = async (client,name,args = {}) => (await client.callTool({name,arguments:args})).structuredContent;
  const mutate = args => ({...args,operationId:randomUUID()});
  const ok = async (name,args = {}) => {
    const reply = await call(writer,name,args);
    assert.equal(reply.ok,true,JSON.stringify(reply.error));
    return reply.data;
  };
  try {
    await until(() => page.evaluate('typeof window.__TAURI_INTERNALS__?.invoke === "function"'));
    initial = await settings();
    assert.equal(initial.enabled,false,'Use an isolated dev Cockpit instance');
    const {endpoint} = await configure(true,await freePort());
    const reader = await connect(endpoint,'read');
    writer = await connect(endpoint,'write');
    const tool = (await writer.listTools()).tools.find(entry => entry.name === 'profile_select');
    assert.ok(tool && tool.annotations.readOnlyHint === false,'The write client can discover profile_select');
    assert.ok(!(await reader.listTools()).tools.some(entry => entry.name === 'profile_select'));

    const active = (await ok('profile_create',mutate({name:'Applied profile fixture'}))).document;
    const selection = (await ok('profile_create',mutate({name:'Selected profile fixture'}))).document;
    const fields = {id:selection.id,expectedRevision:selection.revision,expectedActiveOwner:null};
    await assert.rejects(() => call(reader,'profile_select',mutate(fields)),/does not permit changes/i);
    assert.equal((await call(writer,'profile_select',mutate({...fields,expectedRevision:2}))).error.code,'revision_conflict');
    assert.equal((await ok('profile_status')).profileSession.owner,null);

    const applied = await ok('profile_apply',mutate({
      id:active.id,expectedRevision:active.revision,expectedActiveOwner:null,
    }));
    const before = await ok('profile_status');
    assert.equal(applied.profileSession.owner.profileId,active.id);
    assert.equal((await call(writer,'profile_select',mutate(fields))).error.code,'ownership_conflict');
    assert.equal((await ok('profile_status')).session.selectedProfileId,active.id);
    const select = mutate({...fields,expectedActiveOwner:before.profileSession.owner});
    const selected = await call(writer,'profile_select',select);
    assert.equal(selected.ok,true,JSON.stringify(selected.error));
    assert.equal(selected.data.selectedRevision,selection.revision);
    assert.equal(selected.data.session.selectedProfileId,selection.id);
    assert.equal(selected.data.session.selectionMode,'manual');
    assert.deepEqual(selected.data.profileSession.owner,before.profileSession.owner);
    assert.deepEqual(selected.data.profileSession.appliedSnapshot,before.profileSession.appliedSnapshot);
    assert.deepEqual(await call(writer,'profile_select',select),selected);
    const refreshed = await ok('profile_status');
    assert.equal(refreshed.session.selectedProfileId,selection.id);
    assert.deepEqual(refreshed.profileSession.owner,before.profileSession.owner);
    if (process.env.OSG_MCP_PROFILE_RESET_NATIVE === '1') {
      assert.ok((await reader.listTools()).tools.some(entry => entry.name === 'profile_reset_preview'));
      assert.ok(!(await reader.listTools()).tools.some(entry => entry.name === 'profile_reset'));
      const activeReview = await call(reader,'profile_reset_preview');
      assert.equal(activeReview.data?.eligible,false,JSON.stringify(activeReview));
      await ok('profile_stop',mutate({}));
      const preview = async () => {
        const reply = await call(reader,'profile_reset_preview');
        assert.equal(reply.ok,true,JSON.stringify(reply.error));
        assert.equal(reply.data.eligible,true,JSON.stringify(reply.data));
        assert.match(reply.data.expectedLibraryHash,/^sha256:[a-f0-9]{64}$/);
        assert.equal(reply.data.expectedActiveOwner,null);
        return reply.data;
      };
      const args = evidence => mutate({
        expectedLibraryHash:evidence.expectedLibraryHash,expectedActiveOwner:evidence.expectedActiveOwner,
      });
      const first = await preview();
      assert.ok(first.profileCount >= 3);
      const denied = args(first);
      await assert.rejects(() => call(reader,'profile_reset',denied),/does not permit changes/i);
      const approve = async (proposal,approved) => {
        assert.equal(proposal.data?.state,'awaiting-approval',JSON.stringify(proposal));
        const review = await until(() => invoke('mcp_approval_review'),
          current => current?.proposalId === proposal.data.proposalId);
        await invoke('mcp_approval_respond',{proposalId:review.proposalId,approved,password:null});
      };
      const status = command => until(() => call(writer,'operation_status',{operationId:command.operationId}),
        current => !['awaiting-approval','executing'].includes(current?.data?.state));
      await approve(await call(writer,'profile_reset',denied),false);
      assert.equal((await status(denied)).data.state,'rejected');
      assert.equal((await preview()).expectedLibraryHash,first.expectedLibraryHash);

      const stale = args(first);
      const waiting = await call(writer,'profile_reset',stale);
      await ok('profile_rename',mutate({id:selection.id,name:'Edited after reset review',expectedRevision:selection.revision}));
      await approve(waiting,true);
      assert.equal((await status(stale)).data.state,'stale');
      const current = await preview();
      assert.notEqual(current.expectedLibraryHash,first.expectedLibraryHash);
      const reset = args(current);
      await approve(await call(writer,'profile_reset',reset),true);
      const completed = await status(reset);
      assert.equal(completed.data?.state,'completed',JSON.stringify(completed));
      assert.equal((await preview()).profileCount,1);
      assert.equal((await ok('profile_status')).profileSession.owner,null);
      assert.deepEqual(await call(writer,'profile_reset',reset),completed.data.result);
    }
    console.log(JSON.stringify({profileSelectionVerified:true,writeScopeVerified:true,appliedOwnerUnchanged:true,
      replayVerified:true,profileResetVerified:process.env.OSG_MCP_PROFILE_RESET_NATIVE === '1'}));
  } finally {
    if (writer) await call(writer,'profile_stop',mutate({})).catch(() => {});
    await Promise.allSettled(clients.map(client => client.close()));
    try {
      for (const id of credentials) {
        await invoke('mcp_credential_revoke',{id,expectedSettingsRevision:(await settings()).settingsRevision});
      }
      if (initial && (await settings()).enabled) await configure(false,initial.port);
    } finally { page.close(); }
  }
});
