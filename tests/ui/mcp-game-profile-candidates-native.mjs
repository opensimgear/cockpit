import assert from 'node:assert/strict';
import { dirname, resolve } from 'node:path';
import test from 'node:test';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import { nativePage, until } from '../../scripts/reactive/cdp.mjs';

test('read-only MCP lists the saved choices used by the native game launch workflow', {
  skip: process.env.OSG_MCP_GAME_PROFILE_CANDIDATES !== '1', timeout: 60000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE, 'Use an isolated native database.');
  assert.ok(process.env.OSG_GAME_CANDIDATES_FIXTURE_EXE, 'Supply a private fixture executable.');
  const executable = resolve(process.env.OSG_GAME_CANDIDATES_FIXTURE_EXE);
  const page = await nativePage();
  const client = new Client({ name: 'Game profile candidates acceptance', version: '1' });
  let gameId;
  const invoke = (command, args = {}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`,
  );
  const native = async (command, args = {}, section = 'profiles') => {
    const reply = await invoke('gateway_request', {
      request: { command, ...args, clientId: 'game-profile-candidates-acceptance' },
    });
    assert.equal(reply.ok, true, reply.error);
    return reply.state[section];
  };
  const nativeCandidates = () => native('profile_game_candidates', { gameId });
  const read = async (args = {}) => {
    const { structuredContent } = await client.callTool({
      name: 'game_profile_candidates', arguments: { gameId, ...args },
    });
    assert.equal(structuredContent.ok, true, JSON.stringify(structuredContent.error));
    return structuredContent.data;
  };
  try {
    await until(() => page.evaluate("typeof window.__TAURI_INTERNALS__?.invoke === 'function'"));
    const databasePath = (await invoke('persistence_status')).path;
    assert.equal(resolve(databasePath).toLowerCase(), resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    const added = await native('game_add', {
      name: 'Candidate fixture', installPath: dirname(executable), executable,
    }, 'games');
    gameId = added.addedGameId;
    assert.ok(gameId);
    const before = (await native('profile_status')).profileSession;
    const { port, settingsRevision } = await invoke('mcp_settings_get');
    const enabled = await invoke('mcp_settings_update', { settings: { enabled: true, port, expectedSettingsRevision: settingsRevision } });
    const credential = await invoke('mcp_credential_create', {
      name: 'Game profile candidates reader', scope: 'read',
      expectedSettingsRevision: (await invoke('mcp_settings_get')).settingsRevision,
    });
    await until(async () => (await invoke('mcp_settings_get')).running);
    await client.connect(new StreamableHTTPClientTransport(new URL(enabled.endpoint), {
      requestInit: { headers: { Authorization: `Bearer ${credential.token}` } },
    }));

    const initial = await read();
    assert.match(initial.candidatesHash, /^sha256:[a-f0-9]{64}$/);
    assert.deepEqual(initial.profiles, []);
    assert.equal(initial.preferredProfileId, null);
    const matches = [];
    for (const name of ['Candidate A', 'Candidate B']) {
      const { document } = await native('profile_create', { name });
      await native('profile_editor_save', {
        document: { ...document, eligibility: { gameIds: [gameId] } },
        assignments: (await native('profile_assignments_get', { id: document.id })).assignments,
        expectedRevision: document.revision,
      });
      matches.push(document.id);
    }

    const nativeChoices = await nativeCandidates();
    const first = await read({ limit: 1 });
    const second = await read({ offset: first.nextOffset, limit: 1 });
    assert.equal(first.total, 2);
    assert.equal(first.candidatesHash, second.candidatesHash);
    assert.equal(first.candidatesHash, nativeChoices.candidatesHash);
    assert.notEqual(first.candidatesHash, initial.candidatesHash);
    assert.deepEqual([...first.profiles, ...second.profiles], nativeChoices.profiles);
    assert.deepEqual(nativeChoices.profiles.map(profile => profile.id), matches);

    await native('profile_game_preference_save', { gameId, profileId: matches[1] });
    const remembered = await read();
    assert.equal(remembered.preferredProfileId, matches[1]);
    assert.notEqual(remembered.candidatesHash, first.candidatesHash);
    assert.equal(remembered.candidatesHash, (await nativeCandidates()).candidatesHash);
    const after = (await native('profile_status')).profileSession;
    assert.deepEqual(after.owner, before.owner);
    assert.equal(after.state, before.state);
  } finally {
    await client.close();
    page.close();
  }
});
