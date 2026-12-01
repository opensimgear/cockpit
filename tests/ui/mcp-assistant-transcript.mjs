import assert from 'node:assert/strict';
import { until } from '../../scripts/reactive/cdp.mjs';

const transcript = "document.querySelector('#assistant-drawer .conversation')";

export async function reviewEarlierMessages(page) {
  // Constrain the scroll area so the keyboard scenario runs at any window size.
  assert.ok(await page.evaluate(`(() => {
    const region = ${transcript};
    region.style.maxBlockSize = '96px';
    region.scrollTop = region.scrollHeight;
    region.focus();
    return region.scrollTop > 0 && document.activeElement === region;
  })()`), 'The transcript is scrollable and can receive keyboard focus.');
  await page.call('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Home', code: 'Home', windowsVirtualKeyCode: 36 });
  await page.call('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Home', code: 'Home', windowsVirtualKeyCode: 36 });
  await until(() => page.evaluate(`${transcript}.scrollTop === 0`));
}

export async function verifyReadingPosition(page) {
  assert.equal(await page.evaluate(`${transcript}.scrollTop`), 0, 'Keep the earlier message visible.');
}

export async function finishTranscriptCheck(page) {
  await until(() => page.evaluate(`(() => {
    const region = ${transcript};
    return region.scrollTop > 0 && region.scrollHeight - region.scrollTop - region.clientHeight <= 1;
  })()`));
  await page.evaluate(`${transcript}.style.removeProperty('max-block-size')`);
}
