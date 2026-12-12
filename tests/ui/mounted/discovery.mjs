import test from 'node:test';
import assert from 'node:assert/strict';
import { componentPage, emitted, expect, render } from './browser.mjs';

const image = 'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==';
const candidates = ['C:/Games/New/app.exe', 'C:/Games/New/bin/game.exe'];

async function review(t, { busy = false, status = 'ready' } = {}) {
  const page = await componentPage(t);
  const entries = [
    { id: 'add', action: 'add', gameId: 'new', name: 'New title', image, installPath: 'C:/Games/New', executableCandidates: candidates },
    { id: 'update', action: 'update', name: 'Changed title', executableCandidates: [] },
    { id: 'remove', action: 'remove', name: 'Gone title', executableCandidates: [] },
  ].map(entry => ({ library: 'steam', installPath: 'C:/Install root hidden', previousPath: 'C:/Previous root hidden', ...entry }));
  const discovery = {
    scanId: 'fixture', status, entries,
    libraries: [{ id: 'steam', name: 'Steam', status: 'complete', found: 3 }], diagnostics: [],
  };
  await render(page, 'GameDiscoveryView', { gameState: { catalogue: [], discovery }, busy }, ['request', 'close']);
  return page;
}

const button = (page, name) => page.getByRole('button', { name, exact: true });
const select = (page, name) => page.getByRole('checkbox', { name, exact: true });

test('discovery shows the artwork, title and action without exposing installation roots', async t => {
  const page = await review(t);
  const title = page.getByText('New title', { exact: true });
  const image = page.getByRole('article').filter({ has: title }).locator('img');
  const action = select(page, 'Add New title');
  await expect(image).toBeVisible();
  await expect(image).toHaveJSProperty('naturalWidth', 1);
  const [art, text, choice] = await Promise.all([image, title, action].map(item => item.boundingBox()));
  assert.ok(art.x + art.width <= text.x && text.x + text.width <= choice.x);
  await expect(page.getByText(/Install root hidden|Previous root hidden/)).toHaveCount(0);
  await expect(page.getByRole('combobox', { name: 'Changed title executable' })).toContainText('No executable found');
  await expect(page.getByRole('combobox', { name: 'Gone title executable' })).toHaveCount(0);
  await expect(page.getByRole('switch', { name: 'Show all games in Steam' })).not.toBeChecked();
  await expect(action).toBeChecked();
  await expect(select(page, 'Remove Gone title')).not.toBeChecked();
  assert.deepEqual(await emitted(page), []);
});

test('bulk selection preserves the chosen executable and submits only the reviewed actions', async t => {
  const page = await review(t);
  const executable = page.getByRole('combobox', { name: 'New title executable' });
  await executable.selectOption(candidates[1]);
  const all = select(page, 'Select all games in Steam');
  await expect(all).toBeChecked({ indeterminate: true });
  await all.click();
  await expect(select(page, 'Remove Gone title')).toBeChecked();
  await all.uncheck();
  await expect(executable).toBeDisabled();
  await select(page, 'Add New title').check();
  await expect(executable).toHaveValue(candidates[1]);
  await button(page, 'Apply').click();
  assert.deepEqual(await emitted(page), [{ name: 'request', args: [{
    command: 'game_discovery_apply', scanId: 'fixture', actions: [
      { id: 'add', selected: true, executable: candidates[1] },
      { id: 'update', selected: false },
      { id: 'remove', selected: false },
    ],
  }] }]);
});

test('invalid locations never start a scan and a corrected path is trimmed before submission', async t => {
  const page = await review(t);
  await button(page, 'Add location').click();
  const field = page.getByLabel('Discovery folder');
  await field.fill('relative/path');
  await button(page, 'Add').click();
  await expect(page.getByRole('alert')).toBeVisible();
  assert.deepEqual(await emitted(page), []);
  await field.fill('  C:/Games  ');
  await field.press('Enter');
  await expect(page.getByRole('alert')).toHaveCount(0);
  assert.deepEqual(await emitted(page), [{ name: 'request', args: [{ command: 'game_discovery_start', paths: ['C:/Games'] }] }]);
});

for (const options of [{ busy: true }, { status: 'scanning' }]) {
  test('review cannot submit or change choices when ' + (options.status ?? 'busy'), async t => {
    const page = await review(t, options);
    await expect(button(page, 'Apply')).toBeDisabled();
    await expect(button(page, 'Rescan')).toBeDisabled();
    await expect(select(page, 'Add New title')).toBeDisabled();
    assert.deepEqual(await emitted(page), []);
  });
}
