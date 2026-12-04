import assert from 'node:assert/strict';
import test from 'node:test';
import { browserPage, nativePage, until } from '../../scripts/reactive/cdp.mjs';

const browserUrl = process.env.OSG_DESKTOP_PREFERENCES_BROWSER_URL;
const transport = browserUrl ? 'browser-dev' : 'native';
const topic = 'settings.desktop-behavior';

test(`${transport} General uses retained desktop status across visibility and reopen`, {
  skip: !browserUrl && process.env.OSG_DESKTOP_PREFERENCES_NATIVE !== '1',
  timeout: 60_000,
}, async () => {
  const page = browserUrl ? await browserPage(browserUrl) : await nativePage();
  const request = value => page.evaluate(`import('/src/lib/gateway.ts')
    .then(({gatewayRequest}) => gatewayRequest(${JSON.stringify(value)}))`);
  const read = async key => (await request({command:'ui_preferences_get', key})).uiPreferences;
  const write = (key, expectedRevision, value) => request({command:'ui_preferences_save', key, expectedRevision, value});
  const tab = id => page.evaluate(`document.querySelector('#settings-tab-${id}').click()`);
  const visibility = hidden => page.evaluate(`(() => {
    if (${hidden}) Object.defineProperty(document, 'hidden', {configurable:true, value:true});
    else delete document.hidden;
    document.dispatchEvent(new Event('visibilitychange'));
  })()`);
  const desktopPane = () => page.evaluate(`!!document.querySelector('#settings-panel-general:not([hidden]) [aria-label="Desktop behavior"]')`);
  const settingsButton = `Array.from(document.querySelectorAll('.sidebar-bottom button'))
    .find(button => button.textContent.trim() === 'Settings')`;
  const trayValue = () => page.evaluate(`document.querySelector('[aria-label="Close to tray"]')?.getAttribute('aria-checked')`);
  const progressValue = () => page.evaluate(`document.querySelector('[aria-label="Progress notification position"]')?.value`);
  let reads = 0;
  const opening = new Set(), tokens = [], retired = new Set(), errors = [];
  const stopTrace = page.listen(({method, params}) => {
    if (method === 'Network.loadingFinished' && opening.delete(params.requestId)) {
      void page.call('Network.getResponseBody', {requestId:params.requestId})
        .then(({body}) => tokens.push(JSON.parse(body))).catch(error => errors.push(error));
    }
    if (method !== 'Network.requestWillBeSent' || params.request.method !== 'POST') return;
    const path = new URL(params.request.url).pathname;
    if (path === '/desktop_preferences') reads++;
    if (path === '/observation_subscribe' && JSON.parse(params.request.postData).topic === topic) opening.add(params.requestId);
    if (path === '/observation_unsubscribe') retired.add(JSON.parse(params.request.postData).subscriptionId);
  });
  const restore = new Map();
  async function commit(key, value) {
    const current = await read(key);
    if (!restore.has(key)) restore.set(key, current.value);
    return write(key, current.revision, value);
  }
  try {
    await until(() => page.evaluate(`!!(${settingsButton})`));
    await page.call('Network.enable', {maxPostDataSize:65536});
    await page.evaluate(`(${settingsButton}).click()`);
    await until(desktopPane);
    const progress = (await read('progress')).value;
    const progressPosition = progress.position === 'top-left' ? 'bottom-right' : 'top-left';
    if (browserUrl) {
      assert.equal(await page.evaluate(`document.querySelector('[aria-label="Progress notification position"]').disabled`), true);
      assert.match(await page.evaluate(`document.querySelector('[aria-label="Desktop behavior"]').textContent`), /available in the Cockpit desktop app/);
      await tab('styling');
      assert.equal(await desktopPane(), false);
      await commit('progress', {...progress, position:progressPosition});
      await tab('general');
      await until(progressValue, position => position === progressPosition);
      assert.equal(reads, 0);
      assert.equal(opening.size + tokens.length, 0, 'Browser dev must not subscribe to native desktop status');
      return;
    }

    const tray = (await read('tray')).value;
    await until(trayValue, value => value === String(tray.closeToTray));
    await until(() => tokens.length === 1);
    await visibility(true);
    await until(() => retired.has(tokens[0]));
    assert.equal(await trayValue(), undefined, 'Hidden General must withdraw desktop status');
    await tab('styling');
    assert.equal(await desktopPane(), false);
    await commit('tray', {...tray, closeToTray:!tray.closeToTray});
    await commit('progress', {...progress, position:progressPosition});
    await tab('general');
    assert.equal(await trayValue(), undefined, 'Hidden reopen must not restore retired status');
    assert.equal(tokens.length, 1);

    await visibility(false);
    await until(trayValue, value => value === String(!tray.closeToTray));
    await until(progressValue, position => position === progressPosition);
    await until(() => tokens.length === 2);
    assert.notEqual(tokens[0], tokens[1], 'Visible reopen needs a fresh retained baseline');
    await commit('tray', tray);
    await commit('progress', progress);
    await until(trayValue, value => value === String(tray.closeToTray));
    await until(progressValue, position => position === progress.position);
    assert.equal(tokens.length, 2, 'Preference commits must not reopen desktop status');
    await tab('styling');
    await until(() => retired.has(tokens[1]));
    assert.equal(await trayValue(), undefined);
    await tab('general');
    await until(trayValue, value => value === String(tray.closeToTray));
    await until(() => tokens.length === 3);
    assert.equal(reads, 0, 'Mount, visibility and reopen must never read desktop_preferences');
    assert.deepEqual(errors, []);
    console.log(JSON.stringify({transport,desktopReads:reads,retainedBaselines:tokens.length}));
  } finally {
    try {
      await visibility(false);
      for (const [key, value] of restore) {
        const current = await read(key);
        if (JSON.stringify(current.value) !== JSON.stringify(value)) await write(key, current.revision, value);
      }
    } finally { stopTrace(); await page.close(); }
  }
});
