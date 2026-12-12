import test from 'node:test';
import assert from 'node:assert/strict';
import {loadModules} from './test-module-loader.mjs';
const exported=(await loadModules(['./runtime-config'])).get('./runtime-config');
const {configurationError,resizeMappings}=exported;
const config=()=>({name:'Rig é',expanderMask:1,buttons:[[24,1,0]],axes:[[1,49,10,4000,32768,1,1000]],hats:[[0,1,2,3]],encoders:[[4,5]],selectors:[[6,7]]});
test('complete independent controls and calibrated axes validate',()=>assert.equal(configurationError(config()),''));
test('contact collisions, unavailable expansion and maintained conflicts explain the input error',()=>{
  const duplicate=config();duplicate.buttons[0][0]=0;assert.match(configurationError(duplicate),/more than one/);
  const expansion=config();expansion.expanderMask=0;assert.match(configurationError(expansion),/expansion bank 1/);
  const maintained=config();maintained.buttons[0][2]=1;assert.match(configurationError(maintained),/maintained switches/i);
});
test('invalid calibration and duplicate axis sources are rejected before transmission',()=>{
  const invalid=config();invalid.axes[0][2]=invalid.axes[0][3];assert.match(configurationError(invalid),/minimum must be below/);
  const duplicate=config();duplicate.axes.push([1,48,0,4095,0,0,0]);assert.match(configurationError(duplicate),/unique ADC channel/);
});
test('adding an axis after reordering preserves existing mappings and chooses unused channel and usage',()=>{
  const existing=config();resizeMappings(existing,'axes',2);assert.deepEqual(existing.axes[0],[1,49,10,4000,32768,1,1000]);
  assert.deepEqual(JSON.parse(JSON.stringify(existing.axes[1])),[0,48,0,4095,0,0,0]);assert.equal(configurationError(existing),'');
});


test('output-only configuration permits zero mapped inputs without a fabricated control',()=>{
  const value=config();for(const key of ['buttons','axes','hats','encoders','selectors'])value[key]=[];
  assert.equal(configurationError(value),'');value.name='';assert.notEqual(configurationError(value),'');
});

test('edits to a draft leave the applied configuration unchanged and restoring a value clears the difference', () => {
  const applied = config();
  const draft = exported.cloneConfig(applied);
  assert.equal(exported.configEqual(applied, draft), true);
  draft.axes[0][3] = 3600;
  assert.equal(applied.axes[0][3], 4000);
  assert.equal(exported.configEqual(applied, draft), false);
  draft.axes[0][3] = 4000;
  assert.equal(exported.configEqual(applied, draft), true);
});

test('name limits count UTF-8 bytes and invalid sizes do not change the draft', () => {
  const draft = { ...config(), name: '界'.repeat(21) };
  assert.equal(configurationError(draft), '');
  draft.name += 'a';
  assert.match(configurationError(draft), /63 UTF-8 bytes/);
  const original = structuredClone(draft);
  for (const n of [-1, 0.5, 9, NaN]) {
    resizeMappings(draft, 'axes', n);
    assert.deepEqual(draft, original);
  }
});

test('growing and shrinking a draft preserves unrelated controls and allocates disjoint contacts', () => {
  const draft = config();
  resizeMappings(draft, 'buttons', 2);
  resizeMappings(draft, 'selectors', 2);
  resizeMappings(draft, 'hats', 2);
  assert.equal(configurationError(draft), '');
  assert.deepEqual(draft.buttons[0], [24, 1, 0]);
  assert.deepEqual(draft.axes, config().axes);
  for (const key of ['buttons', 'selectors', 'hats']) resizeMappings(draft, key, 1);
  assert.equal(exported.configEqual(draft, config()), true);
});

test('distinguish duplicate HID usages, malformed rows and excess capacity', () => {
  const draft = config();
  draft.axes.push([2, 49, 0, 4095, 0, 0, 0]);
  assert.match(configurationError(draft), /unique HID usage/);
  draft.axes[1].pop();
  assert.match(configurationError(draft), /axes 2/i);
  draft.axes = Array.from({ length: 9 }, () => draft.axes[0]);
  assert.match(configurationError(draft), /too many axes/i);
  draft.buttons = Array.from({ length: 128 }, (_, n) => [n, 0, 0]);
  assert.match(configurationError(draft), /128 buttons/);
});
