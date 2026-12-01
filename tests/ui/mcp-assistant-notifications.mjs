import assert from 'node:assert/strict';
import { until } from '../../scripts/reactive/cdp.mjs';

const fixtureMessages = ['Cockpit notification during an assistant turn', 'Another Cockpit notification'];

export async function verifyAssistantNotifications(page, toggle) {
  assert.equal(await page.evaluate("document.querySelector('#local-assistant-stop').disabled"), false);
  const metrics = (width, height) => page.call('Emulation.setDeviceMetricsOverride', {
    width, height, deviceScaleFactor: 1, mobile: false,
  });
  const fixture = `import('/src/lib/notifications.ts').then(api => {
    const messages = ${JSON.stringify(fixtureMessages)};
    const ids = () => {
      let active;
      const unsubscribe = api.notifications.subscribe(items => { active = items; });
      unsubscribe();
      return active.filter(item => messages.includes(item.message)).map(item => item.id);
    };
    return { api, messages, ids };
  })`;
  const measure = `(() => {
    const hit = selector => {
      const control = document.querySelector(selector);
      const {x, y, width, height} = control.getBoundingClientRect();
      return control.contains(document.elementFromPoint(x + width / 2, y + height / 2));
    };
    const drawer = document.querySelector('#assistant-drawer').getBoundingClientRect();
    const toasts = document.querySelector('.notifications').getBoundingClientRect();
    return {
      overlap: Math.round(Math.max(0, Math.min(drawer.bottom, toasts.bottom) - Math.max(drawer.top, toasts.top))),
      message: hit('#assistant-draft'),
      ask: hit('#local-assistant-ask'),
      stop: hit('#local-assistant-stop'),
      toggle: hit('#assistant-drawer-toggle'),
      dismiss: hit('.notifications button'),
    };
  })()`;
  try {
    await metrics(800, 600);
    await page.evaluate(`${fixture}.then(({ api, messages, ids }) => {
      for (const message of messages) api.notify(message);
      for (const id of ids()) api.pauseNotification(id);
    })`);
    await until(() => page.evaluate(`document.querySelector('.notifications').textContent.includes(${JSON.stringify(fixtureMessages[0])})`));
    for (const [width, height] of [[800, 600], [480, 560]]) {
      await metrics(width, height);
      await until(() => page.evaluate(`window.innerWidth === ${width} && window.innerHeight === ${height}`));
      const layout = await page.evaluate(measure);
      assert.deepEqual(layout, { overlap: 0, message: true, ask: true, stop: true, toggle: true, dismiss: true },
        `Both notifications and assistant controls are reachable at ${width}×${height}.`);
    }
    await toggle();
    assert.ok(await page.evaluate(`${measure}.toggle`), 'Notifications leave the closed assistant toggle reachable.');
    await toggle();
  } finally {
    await page.evaluate(`${fixture}.then(({ api, ids }) => { for (const id of ids()) api.dismissNotification(id); })`);
    await page.call('Emulation.clearDeviceMetricsOverride');
  }
}
