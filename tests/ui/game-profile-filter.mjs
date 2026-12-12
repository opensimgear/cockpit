import assert from 'node:assert/strict';
import test from 'node:test';
import { componentPage, emitted, expect, render } from './mounted/browser.mjs';

const props = {
  busy: false,
  status: { catalogue: [
    { id: 'racer', name: 'Racing game', source: 'steam', installed: true, launchSupported: false },
    { id: 'local', name: 'Local game', source: 'local', installed: true, launchSupported: false },
  ] },
  profiles: [
    { id: 'fixture', name: 'Racing profile', isDefault: false, gameIds: ['racer'] },
    { id: 'default', name: 'Default', isDefault: true, gameIds: [] },
  ],
};

test('game filters open, combine profile choices with search, and clear locally', async t => {
  const page = await componentPage(t);
  await render(page, 'GamesPanel', props, ['request']);
  const toggle = page.getByRole('button', { name: 'Filter games', exact: true });
  const filters = page.getByRole('region', { name: 'Game filters' });
  const details = page.getByRole('button', { name: /^Open .* details$/ });
  const search = filters.getByRole('searchbox', { name: 'Name' });
  const group = filters.getByRole('group', { name: 'Has profile' });
  const yes = group.getByRole('checkbox', { name: 'Yes' });
  const no = group.getByRole('checkbox', { name: 'No' });

  await expect(details).toHaveCount(2);
  await expect(toggle).toHaveAttribute('aria-expanded', 'false');
  await expect(filters).toHaveCount(0);
  await toggle.click();
  await expect(toggle).toHaveAttribute('aria-expanded', 'true');
  await expect(search).toBeVisible();
  await yes.check();
  await expect(details).toHaveCount(1);
  await expect(details).toHaveAccessibleName('Open Racing game details');
  await no.check();
  await expect(details).toHaveCount(2);
  await yes.uncheck();
  await expect(details).toHaveCount(1);
  await expect(details).toHaveAccessibleName('Open Local game details');

  await search.fill('  RACING  ');
  await expect(details).toHaveCount(0);
  await expect(page.getByText('No games match these filters')).toBeVisible();
  await toggle.click();
  await expect(filters).toHaveCount(0);
  await toggle.click();
  await expect(no).toBeChecked();
  await expect(search).toHaveValue('  RACING  ');
  await filters.getByRole('button', { name: 'Clear', exact: true }).click();
  await expect(toggle).toHaveAttribute('aria-expanded', 'false');
  await expect(filters).toHaveCount(0);
  await expect(details).toHaveCount(2);
  assert.deepEqual(await emitted(page), [], 'Filtering must not issue native commands');
});

test('filter fields display the selected values and emit no changes during initial rendering', async t => {
  const page = await componentPage(t);
  await render(page, 'GameListFilters', {
    games: props.status.catalogue,
    tags: { simulation: 'Simulation', racing: 'Racing' },
    filters: {
      name: 'Simulator', tags: ['simulation'], libraries: ['steam'],
      integrations: ['available'], profiles: ['yes'],
    },
  }, ['manageTags', 'onclear']);
  await expect(page.getByRole('searchbox', { name: 'Name' })).toHaveValue('Simulator');
  await expect(page.getByRole('combobox', { name: 'Tags' })).toHaveAttribute('aria-expanded', 'false');
  await expect(page.getByRole('button', { name: 'Remove Simulation' })).toBeVisible();
  for (const [label, selected] of [
    ['Library', 'Steam'], ['Integration available', 'Available'], ['Has profile', 'Yes'],
  ]) {
    const group = page.getByRole('group', { name: label, exact: true });
    await expect(group.getByRole('checkbox', { name: selected, exact: true })).toBeChecked();
  }
  assert.deepEqual(await emitted(page), []);
  await page.getByRole('button', { name: 'Manage tags' }).click();
  assert.deepEqual((await emitted(page)).map(event => event.name), ['manageTags']);
});

test('a tag can be removed or selected by name, and a disabled tag field stays read only', async t => {
  const page = await componentPage(t);
  const tags = { racing: 'Racing', sim: 'Simulation' };
  const initial = { tags, values: ['racing'], label: 'Game tags' };
  const input = page.getByRole('combobox', { name: 'Game tags' });
  const remove = page.getByRole('button', { name: 'Remove Racing' });
  await render(page, 'GameTagInput', initial, ['onchange']);
  await remove.click();
  assert.deepEqual(await emitted(page), [{ name: 'onchange', args: [[]] }]);
  await render(page, 'GameTagInput', initial, ['onchange']);
  await input.fill('sim');
  await page.getByRole('option', { name: 'Simulation' }).click();
  assert.deepEqual(await emitted(page), [{ name: 'onchange', args: [['racing', 'sim']] }]);
  await render(page, 'GameTagInput', { ...initial, disabled: true }, ['onchange']);
  await expect(input).toBeDisabled();
  await expect(remove).toBeDisabled();
  assert.deepEqual(await emitted(page), []);
});

test('editing a large tag set preserves IDs and failed saves keep the draft available for retry', async t => {
  const page = await componentPage(t);
  const tags = Object.fromEntries(Array.from({ length: 47 }, (_, i) => ['tag-' + i, 'Genre ' + i]));
  await render(page, 'GameTagsDialog', { games: [{ tagIds: ['tag-1'] }], tags }, ['request', 'close', 'saved']);
  const dialog = page.getByRole('dialog', { name: 'Game tags' });
  await expect(dialog.getByRole('button', { name: /^Rename / })).toHaveCount(47);
  await dialog.getByRole('button', { name: 'Rename Genre 0', exact: true }).click();
  const name = dialog.getByRole('textbox', { name: 'New name for Genre 0' });
  await name.fill('  Genre 1  ');
  await name.press('Enter');
  await expect(dialog.getByRole('alert')).toContainText('distinct names');
  await name.fill('Renamed');
  await name.press('Enter');
  await expect(dialog.getByRole('button', { name: 'Rename Renamed' })).toBeVisible();

  await dialog.getByRole('button', { name: 'Delete Genre 1', exact: true }).click();
  const confirm = page.getByRole('alertdialog');
  await expect(confirm).toContainText('from 1 game');
  await confirm.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog.getByRole('button', { name: 'Rename Genre 1', exact: true })).toBeVisible();
  assert.deepEqual(await emitted(page), []);
  await dialog.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(dialog.getByRole('alert')).toContainText('Tags were not saved');
  await expect(dialog.getByRole('button', { name: 'Save', exact: true })).toBeEnabled();
  const expected = { command: 'game_tag_definitions_save', tags: { ...tags, 'tag-0': 'Renamed' }, expectedTags: tags };
  assert.deepEqual(await emitted(page), [{ name: 'request', args: [expected] }]);
  await expect(dialog.getByRole('button', { name: 'Rename Renamed' })).toBeVisible();
});
