import test from 'node:test';
import assert from 'node:assert/strict';
import { frame, game, summary } from '../../../src/lib/game-read-models/test-fixture.mjs';
import { componentPage, expect, render } from './browser.mjs';

async function desktop(t, catalogueState = {}) {
  const page = await componentPage(t);
  const scope = 'sha256:' + 'a'.repeat(64);
  const title = { ...game('dcs', 'DCS World'), provider: 'dcs-bios', detailsRevision: scope };
  const observations = {
    'games.state': frame({ value: { ...summary([title]), ...catalogueState } }),
    'games.detail.dcs': frame({ gameId: title.id, scope, value: title }, 'games.detail.dcs'),
  };
  await page.evaluate(observations => {
    window.isTauri = true;
    window.requests = [];
    window.subscriptions = new Map();
    window.returns = [];
    window.addEventListener('osg:return-from-game-settings', event => window.returns.push(event.detail));
    let next = 0;
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
      transformCallback: () => ++next,
      unregisterCallback() {},
      async invoke(method, args) {
        if (method === 'plugin:event|listen') return ++next;
        if (method === 'plugin:event|unlisten' || method === 'observation_acknowledge') return;
        if (method === 'observation_subscribe') {
          const subscriptionId = String(++next);
          window.subscriptions.set(subscriptionId, args.topic);
          const frame = observations[args.topic];
          if (frame) args.channel.onmessage({ subscriptionId, delivery: '1', frame: structuredClone(frame) });
          return subscriptionId;
        }
        if (method === 'observation_unsubscribe') {
          window.subscriptions.delete(args.subscriptionId);
          return;
        }
        window.requests.push(method === 'gateway_request' ? args.request.command : method);
        if (method === 'gateway_request') return { ok: false, error: 'Offline in fixture' };
        throw new Error('Unsupported desktop operation ' + method);
      },
    };
  }, observations);
  await render(page, 'App', {});
  await expect(page.getByRole('navigation', { name: 'Main navigation' })).toBeVisible();
  return page;
}

const sidebar = (page, name) => page.getByRole('navigation', { name: 'Main navigation' }).getByRole('button', { name, exact: true });
const button = (page, name) => page.getByRole('button', { name, exact: true });

test('Games tiles and details use unified launch alongside executable and integration settings', async t => {
  const page = await desktop(t, {
    cleanup: { phase: 'recovery-needed', gameId: 'dcs', error: 'Previous receipt needs restore.' },
  });
  await sidebar(page, 'Games').click();
  const launch = button(page, 'Launch DCS World');
  for (const view of ['tile', 'details']) {
    if (view === 'details') await button(page, 'Open DCS World details').click();
    await expect(launch).toBeEnabled();
    for (const label of [
      'Captured mapping', 'Captured companions', 'Select game profile', 'Capture settings', 'Activate profile',
      'Make default', 'Save your first profile', 'Deactivate profile', 'Unified profile selection',
      'Previous owned setup recovery', 'Recover setup', 'Keep current setup', 'Recheck readiness',
    ]) await expect(page.getByText(label, { exact: true })).toHaveCount(0);
    await launch.click();
    // The fixture rejects native preflight. Both launch surfaces must offer the same passive recovery.
    await expect(button(page, 'Refresh profile status')).toBeEnabled();
  }
  await expect(page.getByRole('textbox', { name: 'Game executable' })).toBeVisible();
  await expect(button(page, 'Choose DCS World executable')).toBeEnabled();
  const integration = page.getByRole('region', { name: 'Game integration setup' });
  await expect(integration.getByRole('heading', { name: 'Integration setup' })).toBeVisible();
  await expect(button(integration, 'Refresh state')).toBeVisible();
  const commands = await page.evaluate(() => window.requests);
  assert.ok(commands.includes('profile_game_candidates'));
  const retired = ['game_launch', 'game_activate', 'game_profile_save', 'game_profile_delete',
    'game_profile_default', 'mapping_capture', 'companion_game_capture'];
  assert.deepEqual(commands.filter(command => retired.includes(command) || command === 'profile_game_launch'), []);
});

test('desktop startup observes the catalogue without restoring companion content or connecting devices', async t => {
  const page = await desktop(t);
  await sidebar(page, 'Games').click();
  await expect(button(page, 'Launch DCS World')).toBeVisible();
  await expect(sidebar(page, 'Mappings')).toHaveCount(0);
  await button(page, 'Open DCS World details').click();
  await expect(page.getByText('Matching profiles', { exact: true })).toBeVisible();
  await expect(page.getByText('DCS-BIOS locations', { exact: true })).toBeVisible();
  await expect(page.getByText('Network and timing', { exact: true })).toBeVisible();
  for (const action of ['Add hardware profile', 'Capture current mappings', 'Capture current companion',
    'Use default profile', 'Accept binding changes', 'Deactivate profile']) {
    await expect(button(page, action)).toHaveCount(0);
  }
  await expect(page).toHaveURL(/#games\/dcs\/integration$/);
  await page.goBack();
  await expect(button(page, 'Open DCS World details')).toBeVisible();
  await sidebar(page, 'Debug').click();
  await expect(page.getByRole('heading', { name: 'Debug', exact: true })).toBeVisible();
  await expect(page.getByRole('heading', { name: 'Profiles', exact: true })).toHaveCount(0);
  const commands = await page.evaluate(() => window.requests);
  assert.deepEqual(commands.filter(command =>
    command.startsWith('companion_') || ['ports', 'status', 'connect', 'start', 'config_read', 'game_get_state'].includes(command)
  ), []);
  const topics = () => page.evaluate(() => [...window.subscriptions.values()]);
  assert.ok((await topics()).includes('games.state'));
  assert.ok((await topics()).includes('workspace.state'));
  await page.evaluate(async () => (await import('/tests/ui/mounted/fixture.js')).dispose());
  await expect.poll(topics).not.toContain('games.state');
  await expect.poll(topics).not.toContain('workspace.state');
});

test('returning from linked game settings restores the original view and hands back the editor selection once', async t => {
  const page = await desktop(t);
  await sidebar(page, 'Debug').click();
  await expect(page.getByRole('heading', { name: 'Debug', exact: true })).toBeVisible();
  const returnState = { selected: 'input-1' };
  await page.evaluate(returnState => window.dispatchEvent(new CustomEvent('osg:open-game-settings', {
    detail: { gameId: 'dcs', returnState },
  })), returnState);
  await expect(page).toHaveURL(/#games\/dcs\/integration$/);
  await button(page, 'Return to Debug').click();
  await expect(page.getByRole('heading', { name: 'Debug', exact: true })).toBeVisible();
  assert.equal(new URL(page.url()).hash, '');
  assert.deepEqual(await page.evaluate(() => window.returns), [returnState]);
});

test('a named profile draft survives game settings and canceling a sidebar departure', async t => {
  const page = await desktop(t);
  await sidebar(page, 'Profiles').click();
  await expect(page.getByRole('heading', { name: 'Profiles', exact: true })).toBeVisible();
  await expect(sidebar(page, 'Mappings')).toHaveCount(0);
  const profiles = page.getByRole('region', { name: 'Profiles', exact: true });
  await expect(profiles).toBeVisible();
  await expect(sidebar(page, 'Debug')).toBeVisible();
  await expect(button(profiles, 'Debug')).toHaveCount(0);
  await button(page, 'Add').click();
  const title = button(page, 'Edit profile name');
  const name = page.getByRole('textbox', { name: 'Profile name', exact: true });
  await expect(name).toBeFocused();
  await expect(button(profiles, 'Debug')).toHaveCount(0);
  await expect(profiles.getByText('Applied port samples', { exact: true })).toHaveCount(0);
  await name.fill('Weekend setup');
  await name.press('Enter');
  await expect(title).toHaveText('Weekend setup');

  await page.evaluate(() => window.dispatchEvent(new CustomEvent('osg:open-game-settings', {
    detail: { gameId: 'dcs' },
  })));
  await expect(page).toHaveURL(/#games\/dcs\/integration$/);
  await expect(title).toBeHidden();
  await button(page, 'Return to Profiles').click();
  await expect(title).toBeVisible();
  await expect(title).toHaveText('Weekend setup');

  const confirm = page.getByRole('alertdialog', { name: 'Keep your unsaved changes?' });
  await sidebar(page, 'Games').click();
  await expect(confirm).toBeVisible();
  await button(confirm, 'Keep editing').click();
  await expect(confirm).toHaveCount(0);
  await expect(title).toHaveText('Weekend setup');
  await sidebar(page, 'Games').click();
  await button(confirm, 'Discard and continue').click();
  await expect(button(page, 'Open DCS World details')).toBeVisible();
  await sidebar(page, 'Profiles').click();
  await expect(button(page, 'Add')).toBeVisible();
  await expect(title).toHaveCount(0);
  const commands = await page.evaluate(() => window.requests);
  const forbidden = [
    'profile_draft_save', 'profile_editor_save', 'profile_save', 'profile_game_launch',
    'profile_select', 'profile_apply', 'dcs_start', 'integration_start', 'game_activate',
  ];
  assert.deepEqual(commands.filter(command => forbidden.includes(command)), []);
});
