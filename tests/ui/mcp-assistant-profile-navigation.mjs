import assert from 'node:assert/strict';
import { until } from '../../scripts/reactive/cdp.mjs';

export async function verifySavedProfileNavigation({page, profile, operationId}) {
  assert.ok(profile, 'The fixture committed the exact profile before opening its receipt.');
  const click = selector => until(() => page.evaluate(`(() => {
    const button = document.querySelector(${JSON.stringify(selector)});
    if (!button || button.disabled || !button.getClientRects().length) return false;
    button.click();
    return true;
  })()`));
  const toggle = '#assistant-drawer-toggle';
  const receipt = `[data-turn-outcome="stopped"] [data-operation-id="${operationId}"][data-phase="completed"] button`;
  await click(toggle);
  await click('nav[aria-label="Main navigation"] button[title="Profiles"]');
  await click('section.profiles-workspace .page-actions button.primary-button');
  await until(() => page.evaluate(`!!document.querySelector('input[aria-label="Profile name"]')`));
  await page.evaluate(`(() => {
    const name = document.querySelector('input[aria-label="Profile name"]');
    name.value = 'Unsaved receipt-navigation fixture';
    name.dispatchEvent(new Event('input',{bubbles:true}));
    name.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true}));
  })()`);
  const title = () => page.evaluate(`document.querySelector('button[aria-label="Edit profile name"] span')?.textContent`);
  await until(title, value => value === 'Unsaved receipt-navigation fixture');
  await click(toggle);
  await click(receipt);
  const decision = (label) => until(() => page.evaluate(`(() => {
    const button = [...document.querySelectorAll('dialog[open][aria-labelledby="leave-profile-title"] button')]
      .find(button => button.textContent.trim() === ${JSON.stringify(label)});
    if (!button || button.disabled) return false;
    button.click();
    return true;
  })()`));
  await decision('Keep editing');
  assert.equal(await title(), 'Unsaved receipt-navigation fixture');
  await click(receipt);
  await decision('Discard and continue');
  await until(title, value => value === profile.name);
  await until(() => page.evaluate(`document.querySelector('#assistant-drawer-toggle').getAttribute('aria-expanded') === 'false'`));
  assert.equal(await page.evaluate('history.state.osgCockpit.route.profileId'), profile.id,
    'The receipt opens the exact saved profile without bypassing the unsaved draft prompt.');
  await click(toggle);
}
