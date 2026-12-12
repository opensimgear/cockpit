import assert from 'node:assert/strict';
import test from 'node:test';
import { textRunFrames, validateTextRuns } from '@opensimgear/widget-runtime/text-runs';

const signals = [
  { id: 'value', type: 'text', source: 'feedback', initial: '', characters: '01 ', maxLength: 3 },
  { id: 'unit', type: 'text', source: 'feedback', initial: '', characters: 'm', maxLength: 1 },
];
const runs = [
  { signal: 'value', positions: [
    { '0': 'left-zero', '1': 'left-one' },
    { '0': 'middle-zero', '1': 'middle-one' },
    { '0': 'right-zero', '1': 'right-one' },
  ] },
  { signal: 'unit', positions: [{ m: 'metres' }] },
];
const frames = [
  { id: 'background', selector: { enabled: true } },
  { id: 'left-zero' }, { id: 'left-one' }, { id: 'middle-zero' }, { id: 'middle-one' },
  { id: 'right-zero' }, { id: 'right-one' }, { id: 'metres' },
];

test('positioned text preserves spaces and paints runs in display order', () => {
  validateTextRuns(runs, signals, frames);
  const render = (value, unit) => textRunFrames(runs, { values: { value, unit } });
  assert.deepEqual(render(' 10', 'm'), ['middle-one', 'right-zero', 'metres']);
  assert.deepEqual(render('1 1', ''), ['left-one', 'right-one']);
  assert.deepEqual(render('', 'm'), ['metres']);
  assert.deepEqual(render('   ', ''), []);
  assert.deepEqual(textRunFrames(undefined, { values: {} }), []);
});

test('compiled text requires a complete glyph bank in every position and rejects selector frames', () => {
  const cases = [
    run => { run.signal = 'missing'; },
    run => { run.positions.pop(); },
    run => { delete run.positions[1]['0']; },
    run => { run.positions[0]['1'] = 'absent-frame'; },
    run => { run.positions[2]['0'] = 'background'; },
  ];
  for (const change of cases) {
    const candidate = structuredClone(runs);
    change(candidate[0]);
    assert.throws(() => validateTextRuns(candidate, signals, frames));
  }
});

test('invalid live text never silently truncates a value or leaves a partial overlay', () => {
  for (const value of ['0110', '10?', 10, undefined]) {
    assert.throws(() => textRunFrames(runs, { values: { value, unit: 'm' } }));
  }
  assert.deepEqual(textRunFrames(runs, { values: { value: '01', unit: 'm' } }),
    ['left-zero', 'middle-one', 'metres']);
});
