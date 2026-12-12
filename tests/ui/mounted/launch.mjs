import assert from 'node:assert/strict';
import test from 'node:test';
import { componentPage, expect, render } from './browser.mjs';

const game = {
  id: 'dcs', name: 'DCS World', provider: 'dcs-bios', installed: true,
  executable: 'C:/Games/DCS/bin/DCS.exe', launchSupported: true,
  integrationSetup: { state: 'setup-required', message: 'Not configured' },
};
const rig = '11111111-1111-4111-8111-111111111111';
const other = '33333333-3333-4333-8333-333333333333';
const semanticHash = 'sha256:' + '1'.repeat(64);
const profiles = [rig, other].map((id, i) => ({
  id, name: i ? 'Other DCS rig' : 'DCS rig', revision: 7, isDefault: false, semanticHash, gameIds: ['dcs'],
}));
const stopped = { state: 'stopped', owner: null, appliedSnapshot: null, degradation: [], fault: null };
function running(profileId = rig) {
  return {
    state: 'running', appliedSnapshot: { profileId, revision: 7, semanticHash },
    owner: { session: '22222222-2222-4222-8222-222222222222', generation: 3, profileId, profileRevision: 7, gameId: 'dcs' },
    degradation: [], fault: null,
  };
}
function completed(profileId = rig) {
  return {
    launch: { gameId: 'dcs', profileId, selectedGameId: 'dcs', state: 'started' },
    profileSession: running(profileId),
  };
}
const find = { command: 'profile_game_candidates', gameId: 'dcs' };
const inspect = { command: 'profile_status' };
const start = { command: 'profile_game_launch', gameId: 'dcs', expectedActiveOwner: null };
const button = (root, name) => root.getByRole('button', { name, exact: true });

async function launchPage(t, options = {}) {
  const page = await componentPage(t);
  const calls = [];
  const service = {
    candidates: { gameId: 'dcs', profiles: [], preferredProfileId: null },
    active: stopped, completion: completed(),
  };
  await page.exposeFunction('launchRequest', async ({ clientId, ...request }) => {
    calls.push(request);
    let response;
    switch (request.command) {
      case 'profile_game_candidates': response = await service.candidates; break;
      case 'profile_status': {
        const status = await service.active;
        response = status instanceof Error ? status : { profileSession: status };
        break;
      }
      case 'profile_game_launch': response = await service.completion; break;
      default: throw Error('Unexpected game operation ' + request.command);
    }
    return response instanceof Error
      ? { ok: false, error: response.message }
      : { ok: true, state: { profiles: response } };
  });
  await page.evaluate(() => {
    window.isTauri = true;
    window.__TAURI_INTERNALS__ = {
      invoke(method, args) {
        if (method !== 'gateway_request') throw Error('Unexpected desktop command ' + method);
        return window.launchRequest(args.request);
      },
    };
  });
  await render(page, 'GameProfileLaunch', { game, ...options });
  return { page, service, calls, launch: button(page, 'Launch DCS World') };
}

test('Launch waits for native completion and sends no extra launch or cleanup request', async t => {
  const { page, service, calls, launch } = await launchPage(t);
  await expect(launch).toBeEnabled();
  await expect(button(page, 'Deactivate profile')).toHaveCount(0);
  assert.deepEqual(calls, []);
  const pending = Promise.withResolvers();
  service.completion = pending.promise;
  await launch.dblclick();
  await expect(launch).toBeDisabled();
  await expect(launch).toHaveText('Preparing launch…');
  await expect(page.getByRole('status')).toContainText('waiting for the verified game');
  await expect.poll(() => calls).toEqual([find, inspect, start]);
  pending.resolve(completed());
  await expect(page.getByRole('status')).toContainText('Game launch completed. Profile active.');
  await expect(page.getByRole('status')).not.toContainText('running');
  await expect(launch).toBeEnabled();
  assert.deepEqual(calls, [find, inspect, start]);
});

test('Choosing and remembering a profile still requires an explicit switch from the active owner', async t => {
  const { page, service, calls, launch } = await launchPage(t);
  service.candidates.profiles = profiles;
  service.active = running(other);
  const owner = structuredClone(service.active.owner);
  await launch.click();
  const choice = page.getByRole('dialog', { name: 'Choose a profile for DCS World' });
  const select = choice.getByRole('combobox', { name: 'Profile for game launch' });
  await expect(button(choice, 'Launch')).toBeDisabled();
  await expect(select.getByRole('option')).toHaveText(['Choose a profile', 'DCS rig', 'Other DCS rig']);
  await select.selectOption({ label: 'DCS rig' });
  await choice.getByRole('checkbox', { name: 'Remember my choice' }).check();
  assert.deepEqual(calls, [find]);
  await button(choice, 'Launch').click();
  await expect(choice).toBeHidden();
  const confirmation = page.getByRole('alertdialog', { name: 'Switch active profile?' });
  await expect(confirmation).toContainText('will deactivate it');
  assert.deepEqual(calls, [find, inspect]);
  service.active.owner.generation++;
  await button(confirmation, 'Switch profile').click();
  await expect(page.getByRole('status')).toContainText('Game launch completed');
  assert.deepEqual(calls, [find, inspect, { ...start, expectedActiveOwner: owner, profileId: rig, rememberChoice: true }]);
});

test('Cancelling a launch at either dialog discards the choice and leaves the active profile alone', async t => {
  const { page, service, calls, launch } = await launchPage(t);
  service.candidates.profiles = profiles;
  service.active = running(other);
  const choice = page.getByRole('dialog');
  const select = choice.getByRole('combobox');
  const remember = choice.getByRole('checkbox', { name: 'Remember my choice' });
  await launch.click();
  await select.selectOption({ label: 'DCS rig' });
  await remember.check();
  await button(choice, 'Cancel').click();
  await expect(choice).toBeHidden();
  assert.deepEqual(calls, [find]);
  await launch.click();
  await expect(select).toHaveValue('');
  await expect(remember).not.toBeChecked();
  await select.selectOption({ label: 'DCS rig' });
  await button(choice, 'Launch').click();
  const confirmation = page.getByRole('alertdialog');
  await expect(confirmation).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(confirmation).toBeHidden();
  await expect(launch).toBeEnabled();
  assert.deepEqual(calls, [find, find, inspect]);
});

test('A failed game launch requires a user retry and status refresh never replays launch', async t => {
  const { page, service, calls, launch } = await launchPage(t);
  service.completion = new Error('Required device unavailable.');
  await launch.click();
  const error = page.getByRole('alert');
  await expect(error).toHaveText('Required device unavailable.');
  await expect(page.getByRole('status')).toContainText('A spawned game may remain open');
  await expect(launch).toBeEnabled();
  const refresh = button(page, 'Refresh profile status');
  const pending = Promise.withResolvers();
  service.active = pending.promise;
  await refresh.click();
  await expect(button(page, 'Reading status…')).toBeDisabled();
  pending.resolve(new Error('Read unavailable.'));
  await expect(error).toHaveText('Read unavailable.');
  service.active = stopped;
  await refresh.click();
  await expect(error).toBeHidden();
  await expect(page.getByText('No profile active')).toBeVisible();
  assert.deepEqual(calls, [find, inspect, start, inspect, inspect]);
  service.completion = completed();
  await launch.click();
  await expect(page.getByRole('status')).toContainText('Game launch completed');
  assert.deepEqual(calls, [find, inspect, start, inspect, inspect, find, inspect, start]);
});

test('A single match, remembered choice or matching active profile launches without a redundant dialog', async t => {
  const { page, service, calls, launch } = await launchPage(t);
  for (const [matches, preferred, active] of [
    [[profiles[0]], null, stopped],
    [profiles, other, stopped],
    [[profiles[0]], null, running()],
  ]) {
    const profileId = preferred ?? rig;
    service.candidates = { gameId: 'dcs', profiles: matches, preferredProfileId: preferred };
    service.active = active;
    service.completion = completed(profileId);
    await launch.click();
    await expect.poll(() => calls).toEqual([find, inspect, {
      ...start, expectedActiveOwner: active.owner, profileId, rememberChoice: false,
    }]);
    await expect(page.getByRole('status')).toContainText('Game launch completed');
    await expect(page.getByRole('dialog')).toHaveCount(0);
    await expect(page.getByRole('alertdialog')).toHaveCount(0);
    calls.length = 0;
  }
});

test('Unavailable or invalid profile candidates stop before status and native launch', async t => {
  const { page, service, calls, launch } = await launchPage(t);
  service.candidates = new Error('Native launch unavailable.');
  await launch.click();
  await expect(page.getByRole('alert')).toHaveText('Native launch unavailable.');
  service.candidates = { gameId: 'dcs', profiles: [], preferredProfileId: rig };
  await launch.click();
  await expect(page.getByRole('alert')).toContainText('Matching profiles could not be verified');
  await expect(launch).toBeEnabled();
  assert.deepEqual(calls, [find, find]);
});

test('Compact launch reports unavailable branches and offers no profile deactivation', async t => {
  const { page, service, calls, launch } = await launchPage(t, { compact: true });
  const degradation = ['Optional companion is disconnected.', 'Simulator branch has no matching context.'];
  Object.assign(service.completion.profileSession, { state: 'degraded', degradation });
  await expect(button(page, 'Deactivate profile')).toHaveCount(0);
  await launch.click();
  await expect(page.getByRole('status')).toContainText('Game started with unavailable branches');
  await expect(page.getByText('Profile active with unavailable branches', { exact: true })).toBeVisible();
  await expect(page.getByRole('list', { name: 'Unavailable profile branches' }).getByRole('listitem')).toHaveText(degradation);
  await expect(button(page, 'Deactivate profile')).toHaveCount(0);
  await expect(page.getByRole('alert')).toHaveCount(0);
  assert.deepEqual(calls, [find, inspect, start]);
});

test('A launch with no game profile can switch the active owner and report hardware-only context', async t => {
  const { page, service, calls, launch } = await launchPage(t);
  service.active = running(other);
  service.completion.launch.selectedGameId = null;
  service.completion.profileSession.owner.gameId = null;
  const confirmation = page.getByRole('alertdialog', { name: 'Switch active profile?' });
  await launch.click();
  await button(confirmation, 'Cancel').click();
  await expect(launch).toBeEnabled();
  assert.deepEqual(calls, [find, inspect]);
  await launch.click();
  await button(confirmation, 'Switch profile').click();
  await expect(page.getByRole('status')).toContainText('Hardware context only');
  assert.deepEqual(calls, [find, inspect, find, inspect, { ...start, expectedActiveOwner: service.active.owner }]);
});

test('Incomplete, mismatched and inactive launch replies never claim success or trigger replay', async t => {
  const { page, service, calls, launch } = await launchPage(t);
  const receipt = changes => ({ profileSession: running(), launch: { ...completed().launch, ...changes } });
  const session = profileSession => ({ launch: completed().launch, profileSession });
  const invalid = {
    'missing receipt': { profileSession: running() },
    'wrong game': receipt({ gameId: 'x-plane-12' }),
    'malformed profile': receipt({ profileId: 'old-game-profile' }),
    'other active profile': receipt({ profileId: other }),
    'not started': receipt({ state: 'preparing' }),
    'unknown context': receipt({ selectedGameId: 'unknown' }),
    'other context': receipt({ selectedGameId: 'x-plane-12' }),
    'extra receipt field': receipt({ extra: 'authority' }),
    'missing status': { launch: completed().launch },
    'waiting': session({ ...running(), state: 'awaiting-game' }),
    'recovery': session({ ...stopped, state: 'recovery-needed', fault: 'Restore owned setup.' }),
    'stopped': session(stopped),
  };
  for (const [reason, reply] of Object.entries(invalid)) {
    service.completion = reply;
    await launch.click();
    await expect(page.getByRole('alert'), reason).toBeVisible();
    await expect(page.getByRole('status'), reason).toContainText('Launch did not complete successfully. A spawned game may remain open');
    await expect(page.getByText('Profile active', { exact: true }), reason).toHaveCount(0);
    await expect(launch).toBeEnabled();
    assert.deepEqual(calls, [find, inspect, start], reason);
    calls.length = 0;
  }
});

test('Launch is disabled with an explanation for missing installations and unsupported platforms', async t => {
  const { page, calls, launch } = await launchPage(t, { game: { ...game, installed: false } });
  await expect(launch).toBeDisabled();
  await expect(page.getByText('Choose the game executable first.')).toBeVisible();
  await render(page, 'GameProfileLaunch', {
    game: { ...game, launchSupported: false, launchUnavailableReason: 'Native process spawn is unavailable.' },
  });
  await expect(launch).toBeDisabled();
  await expect(page.getByText('Native process spawn is unavailable.')).toBeVisible();
  assert.deepEqual(calls, []);
});

async function controlledLaunch(t) {
  const page = await componentPage(t);
  await page.evaluate(async game => {
    const { showLaunch } = await import('/tests/ui/mounted/launch.svelte.js');
    window.fixture = showLaunch(game);
  }, game);
  return {
    page,
    launch: button(page, 'Launch DCS World'),
    calls: () => page.evaluate(() => window.fixture.calls),
    replace: next => page.evaluate(game => window.fixture.replace(game), next),
    close: () => page.evaluate(() => window.fixture.close()),
    answer: (index, value) => page.evaluate(([i, value]) => window.fixture.answer(i, value), [index, value]),
    fail: (index, message) => page.evaluate(([i, message]) => window.fixture.answer(i, null, message), [index, message]),
  };
}

for (const [change, replacement] of [
  ['game', { ...game, id: 'x-plane-12', name: 'X-Plane 12', provider: 'x-plane' }],
  ['installation', { ...game, executable: 'D:/Other DCS/bin/DCS.exe' }],
]) {
  test('Replacing the ' + change + ' discards pending launch choices and resets the UI', async t => {
    const { page, launch, replace, answer, calls } = await controlledLaunch(t);
    await launch.click();
    await expect(page.getByRole('status')).toHaveText('Finding matching profiles…');
    await replace(replacement);
    const next = button(page, 'Launch ' + replacement.name);
    await expect(next).toBeEnabled();
    await expect(page.getByRole('status')).toHaveCount(0);
    await answer(0, { gameId: 'dcs', profiles, preferredProfileId: null });
    await expect(next).toBeEnabled();
    await expect(page.getByRole('dialog')).toHaveCount(0);
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(page.getByRole('status')).toHaveCount(0);
    assert.deepEqual(await calls(), [find]);
  });
}

for (const result of ['success', 'failure']) {
  test('Closing the launch view ignores a late ' + result + ' without activating or stopping anything', async t => {
    const { page, launch, close, answer, fail, calls } = await controlledLaunch(t);
    await launch.click();
    await expect(launch).toBeDisabled();
    await close();
    await expect(launch).toHaveCount(0);
    if (result === 'failure') await fail(0, 'Previous launch failed.');
    else await answer(0, { gameId: 'dcs', profiles: [], preferredProfileId: null });
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(page.getByRole('status')).toHaveCount(0);
    assert.deepEqual(await calls(), [find]);
  });
}

test('A delayed status refresh cannot overwrite the result of a newer launch', async t => {
  const { page, launch, answer, fail, calls } = await controlledLaunch(t);
  await launch.click();
  await fail(0, 'Catalogue unavailable.');
  await expect(page.getByRole('alert')).toHaveText('Catalogue unavailable.');
  await button(page, 'Refresh profile status').dblclick();
  await expect(button(page, 'Reading status…')).toBeDisabled();
  assert.deepEqual(await calls(), [find, inspect]);

  await launch.click();
  await answer(2, { gameId: 'dcs', profiles: [], preferredProfileId: null });
  await expect(page.getByRole('status')).toHaveText('Checking the active profile…');
  await answer(3, { profileSession: stopped });
  await expect(page.getByRole('status')).toContainText('waiting for the verified game');
  await answer(4, completed());
  const active = page.getByText('Profile active', { exact: true });
  await expect(active).toBeVisible();
  await answer(1, { profileSession: stopped });
  await expect(active).toBeVisible();
  await expect(page.getByText('No profile active')).toHaveCount(0);
  await expect(button(page, 'Refresh profile status')).toBeEnabled();
  await expect(page.getByRole('status')).toContainText('Game launch completed');
  assert.deepEqual(await calls(), [find, inspect, find, inspect, start]);
});
