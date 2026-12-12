// Run against pnpm style-guide. This checks rendered sizes that SSR cannot measure.
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import test from 'node:test';

const require = createRequire(import.meta.url);
const { chromium, webkit } = require(process.env.OSG_PLAYWRIGHT_MODULE ?? 'playwright');
const origin = process.env.OSG_STYLE_GUIDE_URL ?? 'http://127.0.0.1:6006';

test('native selects and file buttons match the form fields in both themes', async t => {
  const channel = process.env.OSG_BROWSER_CHANNEL;
  const browser = channel === 'webkit' ? await webkit.launch() : await chromium.launch({ channel });
  t.after(() => browser.close());
  const page = await browser.newPage();
  await page.goto(origin + '/style-guide.html#fields');
  page.setDefaultTimeout(7500);
  const direction = page.getByRole('combobox', { name: 'Direction' });
  const file = page.getByLabel('Recording file');
  const installation = page.getByRole('combobox', { name: 'Detected installations' });
  const name = page.getByLabel('Device name');
  await direction.waitFor();
  for (const theme of ['dark', 'light']) {
    await page.setViewportSize({ width: theme === 'dark' ? 1280 : 390, height: 900 });
    if (theme === 'light') await page.getByRole('button', { name: 'Use light theme' }).click();
    const height = await name.evaluate(el => parseFloat(getComputedStyle(el).getPropertyValue('--ui-control-height')));
    for (const control of [direction, file, installation]) {
      assert.equal(await control.evaluate(el => el.offsetHeight), height, theme + ' ' + control);
    }
    const fieldStyle = el => {
      const { color, backgroundColor, borderRadius, fontSize } = getComputedStyle(el);
      return { color, backgroundColor, borderRadius, fontSize };
    };
    assert.deepEqual(await direction.evaluate(fieldStyle), await name.evaluate(fieldStyle));
    assert.deepEqual(await installation.evaluate(fieldStyle), await name.evaluate(fieldStyle));
  }
  await direction.selectOption({ label: 'Inverted' });
  assert.equal(await direction.inputValue(), 'Inverted');
  await file.setInputFiles({ name: 'recording.json', mimeType: 'application/json', buffer: Buffer.from('{}') });
  assert.equal(await file.evaluate(el => el.files[0].name), 'recording.json');
});
