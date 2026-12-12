import assert from 'node:assert/strict';
import test from 'node:test';
import { componentPage, emitted, expect, render } from './browser.mjs';

const options = [
  { value: 'port-a', label: 'Port Alpha' },
  { value: 'port-b', label: 'Port Beta', description: 'Elevator' },
];
const props = { label: 'Input', allowEmpty: true, options };

test('typing and pressing Enter selects a port, and None clears it exactly once', async t => {
  const page = await componentPage(t);
  await render(page, 'ProfilePortCombobox', {
    ...props, options: [{ value: '', label: 'Legacy empty' }, ...options],
  }, ['onselect']);
  const input = page.getByRole('combobox', { name: 'Input' });
  const choices = page.getByRole('option');
  await expect(input).toHaveValue('');
  await expect(input).toHaveAttribute('aria-expanded', 'false');
  await input.click();
  await expect(choices).toHaveCount(3);
  await expect(choices.first()).toHaveAccessibleName('None');
  await input.fill('beta');
  await expect(choices).toHaveCount(2);
  await expect(choices.first()).toHaveAccessibleName('None');
  await expect(choices.last()).toHaveAccessibleName(/Port Beta/);
  await input.press('Enter');
  await expect(input).toHaveValue('Port Beta');
  await expect(page.getByRole('listbox')).toHaveCount(0);
  await input.click();
  await page.getByRole('option', { name: 'None', exact: true }).click();
  await expect(input).toHaveValue('');
  assert.deepEqual(await emitted(page), [
    { name: 'onselect', args: ['port-b'] },
    { name: 'onselect', args: [''] },
  ]);
});

test('arrow navigation can be cancelled without committing and wraps through the list', async t => {
  const page = await componentPage(t);
  await render(page, 'ProfilePortCombobox', { ...props, value: 'port-a' }, ['onselect']);
  const input = page.getByRole('combobox', { name: 'Input' });
  await input.click();
  await input.press('ArrowDown');
  await input.press('Escape');
  await expect(input).toHaveValue('Port Alpha');
  await expect(input).toHaveAttribute('aria-expanded', 'false');
  assert.deepEqual(await emitted(page), []);
  await input.press('ArrowUp');
  await input.press('ArrowDown');
  await input.press('Enter');
  assert.deepEqual(await emitted(page), [{ name: 'onselect', args: [''] }]);
});

test('disabled ports do not open or emit a change', async t => {
  const page = await componentPage(t);
  await render(page, 'ProfilePortCombobox', { ...props, disabled: true }, ['onselect']);
  const input = page.getByRole('combobox', { name: 'Input' });
  await expect(input).toBeDisabled();
  await input.click({ force: true });
  await page.keyboard.press('Enter');
  await expect(page.getByRole('listbox')).toHaveCount(0);
  assert.deepEqual(await emitted(page), []);
});

test('clear action requires a callback and can remove an empty row without a selection', async t => {
  const page = await componentPage(t);
  const label = 'Remove Input 3 input';
  const remove = page.getByRole('button', { name: label });
  const empty = { ...props, clearLabel: label, showClearWhenEmpty: true };
  await render(page, 'ProfilePortCombobox', empty);
  await expect(remove).toHaveCount(0);
  await render(page, 'ProfilePortCombobox', { ...empty, showClearWhenEmpty: false }, ['onclear']);
  await expect(remove).toHaveCount(0);
  await render(page, 'ProfilePortCombobox', empty, ['onclear', 'onselect']);
  await remove.click();
  assert.deepEqual(await emitted(page), [{ name: 'onclear', args: [] }]);
});

test('option search includes descriptions and unknown choices never commit', async t => {
  const page = await componentPage(t);
  await render(page, 'ProfilePortCombobox', { ...props, allowEmpty: false }, ['onselect']);
  const input = page.getByRole('combobox', { name: 'Input' });
  await input.click();
  await input.fill('absent');
  await expect(page.getByRole('status')).toContainText('No matching ports');
  await input.press('Enter');
  assert.deepEqual(await emitted(page), []);
  await input.fill('ELEVATOR');
  await page.getByRole('option', { name: /Port Beta/ }).click();
  await expect(input).toHaveValue('Port Beta');
  assert.deepEqual(await emitted(page), [{ name: 'onselect', args: ['port-b'] }]);
});
