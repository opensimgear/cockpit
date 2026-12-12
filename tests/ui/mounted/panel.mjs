import assert from 'node:assert/strict';
import test from 'node:test';
import { componentPage, expect } from './browser.mjs';

const fixture = '/tests/ui/mounted/panel.svelte.js';
const changes = page => page.evaluate(async path => (await import(path)).changes, fixture);
const setGates = (page, enabled) => page.evaluate(async ([path, value]) => {
  (await import(path)).setGates(value, true);
}, [fixture, enabled]);

for (const cause of ['disabled', 'expired']) {
  test('a held control releases before its ' + cause + ' gate blocks input', async t => {
    const page = await componentPage(t);
    await page.clock.install({ time: new Date('2026-01-01T10:00:00Z') });
    await page.clock.pauseAt(new Date('2026-01-01T10:00:01Z'));
    await page.evaluate(async path => (await import(path)).showPanel(), fixture);
    const buttons = page.getByRole('button', { name: 'ENGINE', exact: true });
    await expect(buttons).toHaveCount(2);
    const first = buttons.first();
    const peer = buttons.last();
    await expect(first).toBeDisabled();
    await setGates(page, true);
    await expect(first).toBeEnabled();
    await expect(peer).toBeEnabled();
    // Two simultaneous keyboard contacts without shifting browser focus between them.
    const down = button => button.dispatchEvent('keydown', { key: 'Enter' });
    const up = button => button.dispatchEvent('keyup', { key: 'Enter' });
    await down(first);
    await down(peer);
    const held = [
      { index: 0, value: true, disabled: false },
      { index: 1, value: true, disabled: false },
    ];
    assert.deepEqual(await changes(page), held);
    await page.clock.fastForward(600);
    await setGates(page, true);
    await page.clock.fastForward(500);
    await expect(first).toBeEnabled();
    assert.deepEqual(await changes(page), held, 'refresh extends the deadline without releasing a contact');
    if (cause === 'expired') await page.clock.fastForward(500);
    else await setGates(page, false);
    await expect(first).toBeDisabled();
    const released = [...held, { index: 0, value: false, disabled: false }];
    if (cause === 'expired') {
      await expect(peer).toBeDisabled();
      released.push({ index: 1, value: false, disabled: false });
    } else {
      await expect(peer).toBeEnabled();
    }
    await up(first);
    assert.deepEqual(await changes(page), released);
    await setGates(page, true);
    await expect(first).toBeEnabled();
    assert.deepEqual(await changes(page), released, 'rearming never replays a held input');
    await down(first);
    await up(first);
    await up(peer);
    const expected = [...released, held[0], { index: 0, value: false, disabled: false }];
    if (cause === 'disabled') expected.push({ index: 1, value: false, disabled: false });
    assert.deepEqual(await changes(page), expected);
  });
}
