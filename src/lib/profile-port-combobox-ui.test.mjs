import assert from 'node:assert/strict';
import test from 'node:test';
import { render } from 'svelte/server';
import { loadComponent } from './test-component-loader.mjs';

const Combobox = await loadComponent('./ProfilePortCombobox.svelte');
const view = props => render(Combobox, { props: { label: 'Input', ...props } }).body;

test('an empty value shows the placeholder instead of a legacy label', () => {
  const html = view({ options: [{ value: '', label: 'Legacy empty' }], allowEmpty: true, value: '' });
  assert.match(html, /placeholder="Search ports by name or ID"/);
  assert.match(html, /value=""/);
  assert.doesNotMatch(html, /Legacy empty/);
});

test('controller identity stays distinct from the label of the selected input', () => {
  const options = [{ value: 'button-1', label: 'Button 1', sourceNumber: 2, sourceName: 'Pedals' }];
  const selected = view({ options, value: 'button-1' });
  assert.match(selected, /value="Button 1"/);
  assert.match(selected, /aria-label="Controller 2: Pedals"/);
  assert.doesNotMatch(view({ options, value: '', allowEmpty: true }), /Controller 2: Pedals/);
});
