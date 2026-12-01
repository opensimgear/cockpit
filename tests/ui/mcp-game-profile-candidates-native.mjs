import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { readFile, unlink, writeFile } from 'node:fs/promises';
import { dirname, resolve } from 'node:path';
import test from 'node:test';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import { nativePage, until } from '../../scripts/reactive/cdp.mjs';

test('native MCP gates a real fixture game launch on trusted approval and exact profile choices', {
  skip: process.env.OSG_MCP_GAME_PROFILE_CANDIDATES !== '1', timeout: 120000,
}, async () => {
  assert.equal(process.platform, 'win32', 'The running fixture executable and process-path proof are Windows-only.');
  assert.ok(process.env.OSG_SQLITE_DATABASE, 'Use an isolated native database.');
  assert.ok(process.env.OSG_GAME_CANDIDATES_FIXTURE_EXE, 'Supply a private fixture executable.');
  const executable = resolve(process.env.OSG_GAME_CANDIDATES_FIXTURE_EXE);
  const readyFile = executable.replace(/\.exe$/i, '.ready');
  const stopFile = executable.replace(/\.exe$/i, '.stop');
  const execute = promisify(execFile);
  const page = await nativePage();
  const reader = new Client({ name: 'Game profile candidates reader', version: '1' });
  const writer = new Client({ name: 'Game profile launch writer', version: '1' });
  let gameId;
  let isolated = false;
  let fixtureLaunched = false;
  const invoke = (command, args = {}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`,
  );
  const request = (command, args = {}) => invoke('gateway_request', {
      request: { command, ...args, clientId: 'game-profile-candidates-acceptance' },
  });
  const native = async (command, args = {}, section = 'profiles') => {
    const reply = await request(command, args);
    assert.equal(reply.ok, true, reply.error);
    return reply.state[section];
  };
  const nativeCandidates = () => native('profile_game_candidates', { gameId });
  const tool = async (client, name, args = {}) => {
    const { structuredContent } = await client.callTool({ name, arguments: args });
    return structuredContent;
  };
  const read = async (args = {}) => {
    const result = await tool(reader, 'game_profile_candidates', { gameId, ...args });
    assert.equal(result.ok, true, JSON.stringify(result.error));
    return result.data;
  };
  const fixtureProcesses = async () => {
    const { stdout } = await execute('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command',
      "$ErrorActionPreference='Stop'; $target=[System.IO.Path]::GetFullPath($env:OSG_GAME_FIXTURE_EXE); $items=@(Get-CimInstance Win32_Process | Where-Object {$_.ExecutablePath -and [string]::Equals([System.IO.Path]::GetFullPath($_.ExecutablePath),$target,[System.StringComparison]::OrdinalIgnoreCase)}); ConvertTo-Json -InputObject @($items | ForEach-Object {[pscustomobject]@{pid=$_.ProcessId;executable=$_.ExecutablePath;created=$_.CreationDate.ToUniversalTime().ToString('o')}}) -Compress"], {
      windowsHide: true,
      env: { ...process.env, OSG_GAME_FIXTURE_EXE: executable },
      maxBuffer: 1024 * 1024,
    });
    const parsed = JSON.parse(stdout.trim() || '[]');
    return Array.isArray(parsed) ? parsed : [parsed];
  };
  const waitUntilStopped = async () => {
    await writeFile(stopFile, 'stop');
    await until(fixtureProcesses, processes => processes.length === 0, 20000);
  };
  const launchArgs = (hash, profileId, expectedActiveOwner, rememberChoice = false) => ({
    operationId: randomUUID(), gameId, expectedCandidatesHash: hash,
    expectedActiveOwner, profileId, rememberChoice,
  });
  try {
    await until(() => page.evaluate("typeof window.__TAURI_INTERNALS__?.invoke === 'function'"));
    const databasePath = (await invoke('persistence_status')).path;
    assert.equal(resolve(databasePath).toLowerCase(), resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    isolated = true;
    await unlink(readyFile).catch(() => {});
    await unlink(stopFile).catch(() => {});
    assert.deepEqual(await fixtureProcesses(), [], 'Refuse to share a running fixture executable.');
    const added = await native('game_add', {
      name: 'Candidate fixture', installPath: dirname(executable), executable,
    }, 'games');
    gameId = added.addedGameId;
    assert.ok(gameId);
    await native('profile_stop');
    const before = (await native('profile_status')).profileSession;
    const { port, settingsRevision } = await invoke('mcp_settings_get');
    const enabled = await invoke('mcp_settings_update', { settings: { enabled: true, port, expectedSettingsRevision: settingsRevision } });
    const readerCredential = await invoke('mcp_credential_create', {
      name: 'Game profile candidates reader', scope: 'read',
      expectedSettingsRevision: (await invoke('mcp_settings_get')).settingsRevision,
    });
    const writerCredential = await invoke('mcp_credential_create', {
      name: 'Game profile launch writer', scope: 'write',
      expectedSettingsRevision: (await invoke('mcp_settings_get')).settingsRevision,
    });
    await until(async () => (await invoke('mcp_settings_get')).running);
    const transport = token => new StreamableHTTPClientTransport(new URL(enabled.endpoint), {
      requestInit: { headers: { Authorization: `Bearer ${token}` } },
    });
    await reader.connect(transport(readerCredential.token));
    await writer.connect(transport(writerCredential.token));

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

    const currentSnapshot = await read();
    const staleArgs = launchArgs(first.candidatesHash, matches[0], before.owner);
    const stale = await tool(writer, 'game_launch', staleArgs);
    assert.equal(stale.ok, false, JSON.stringify(stale));
    assert.equal(stale.error.code, 'revision_conflict', 'A stale snapshot must be rejected before creating a proposal.');
    assert.equal(await invoke('mcp_approval_review'), null);
    assert.equal((await read()).preferredProfileId, matches[1]);
    assert.deepEqual((await native('profile_status')).profileSession.owner, before.owner);
    await assert.rejects(() => readFile(readyFile), { code: 'ENOENT' });

    const freshArgs = launchArgs(currentSnapshot.candidatesHash, matches[0], before.owner, true);
    await assert.rejects(() => tool(reader, 'game_launch', freshArgs), /does not permit changes/i);
    assert.equal(await invoke('mcp_approval_review'), null);
    assert.deepEqual(await fixtureProcesses(), []);

    const declinedArgs = { ...freshArgs, operationId: randomUUID() };
    const declined = await tool(writer, 'game_launch', declinedArgs);
    assert.equal(declined.data.state, 'awaiting-approval');
    await until(() => page.evaluate("document.querySelector('.approval-review[open] button[value=decline]') !== null"));
    await page.evaluate("document.querySelector('.approval-review[open] button[value=decline]').click()");
    await until(() => tool(writer, 'operation_status', { operationId: declinedArgs.operationId }),
      value => value.ok && value.data.state === 'rejected');
    assert.deepEqual(await fixtureProcesses(), []);
    assert.equal((await read()).preferredProfileId, matches[1]);

    const pending = await tool(writer, 'game_launch', freshArgs);
    assert.equal(pending.ok, true, JSON.stringify(pending.error));
    assert.equal(pending.data.state, 'awaiting-approval');
    assert.deepEqual(await tool(writer, 'game_launch', freshArgs), pending, 'Identical replay must return the same approval proposal.');
    const changed = await tool(writer, 'game_launch', { ...freshArgs, profileId: matches[1] });
    assert.equal(changed.error.code, 'operation_conflict');
    const review = await invoke('mcp_approval_review');
    assert.equal(review.proposalId, pending.data.proposalId);
    assert.match(review.summary, /Candidate fixture/);
    assert.match(review.summary, /CustomGame\.exe/i);
    assert.match(review.summary, /Profile Candidate A/);
    assert.deepEqual(await fixtureProcesses(), [], 'A pending proposal must not launch the executable.');
    assert.deepEqual((await native('profile_status')).profileSession.owner, before.owner);
    await until(() => page.evaluate("document.querySelector('.approval-review[open] button[value=approve]') !== null"));
    fixtureLaunched = true;
    await page.evaluate("document.querySelector('.approval-review[open] button[value=approve]').click()");
    const completed = await until(async () => tool(writer, 'operation_status', { operationId: freshArgs.operationId }),
      value => value.ok && !['awaiting-approval', 'executing'].includes(value.data.state));
    assert.equal(completed.data.state, 'completed', JSON.stringify(completed));
    assert.equal(completed.data.result.ok, true, JSON.stringify(completed.data.result));
    assert.deepEqual(completed.data.result.data.launch, {
      gameId, profileId: matches[0], selectedGameId: gameId, state: 'started',
    });
    assert.match(completed.data.result.data.activationId, /^[0-9a-f-]{36}$/);
    const replay = await tool(writer, 'game_launch', freshArgs);
    assert.deepEqual(replay, completed.data.result, 'Replaying a completed launch must return its original result.');
    const markerPid = Number((await readFile(readyFile, 'utf8')).trim());
    assert.ok(Number.isSafeInteger(markerPid) && markerPid > 0);
    const processes = await until(fixtureProcesses, rows => rows.some(row => row.pid === markerPid), 20000);
    assert.deepEqual(processes.filter(row => row.pid === markerPid).map(row => resolve(row.executable).toLowerCase()), [executable.toLowerCase()]);
    assert.equal(processes.length, 1, 'The launch replay must not start a second fixture process.');
    const running = (await native('profile_status')).profileSession;
    assert.equal(running.owner.profileId, matches[0]);
    await until(async () => (await native('game_get_state', {}, 'games')).detectedGames.some(game => game.gameId === gameId));
    assert.equal((await read()).preferredProfileId, matches[0]);
    await waitUntilStopped();
    await until(async () => !(await native('game_get_state', {}, 'games')).detectedGames.some(game => game.gameId === gameId));
    await native('profile_stop');
  } finally {
    if (fixtureLaunched) {
      await writeFile(stopFile, 'stop').catch(() => {});
      await until(fixtureProcesses, processes => processes.length === 0, 20000).catch(() => {});
    }
    if (isolated) {
      await request('profile_stop').catch(() => {});
    }
    await reader.close().catch(() => {});
    await writer.close().catch(() => {});
    page.close();
  }
});
