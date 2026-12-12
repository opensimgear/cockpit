import assert from 'node:assert/strict';
import test from 'node:test';
import { componentPage, emitted, expect, render } from './browser.mjs';

const gateway = {
  id: 'desk', present: true, port: { backend: 'stm32', path: 'Desk port' },
  state: {
    backend: 'stm32', connected: true, protocolVersion: 3, lifecycle: 'automatic',
    modules: [
      { id: 'stick', name: 'Flight stick', kind: 'Joystick', enabled: true, active: true, online: true },
      { id: 'trim', name: 'Trim wheel', kind: 'Encoder', enabled: true, online: false },
      { id: 'brakes', name: 'Brake pedals', kind: 'Pedals', enabled: true, online: false },
    ],
  },
};

// Only the profile catalogue is available. The list still has to work with
// unrelated desktop providers offline and must recheck bindings on Confirm.
async function devices(t) {
  const page = await componentPage(t);
  const fixture = { assignments: [], forgotten: [], inspectionError: '', usb: [] };
  const catalogue = { session: 'desk', revision: '1', inventoryDiagnostics: [], readOnly: false };
  await page.exposeFunction('desktopRequest', async request => {
    const success = state => ({ ok: true, state });
    switch (request.command) {
      case 'module_usb_list':
        return success({ moduleUsb: { offset: 0, total: fixture.usb.length, modules: fixture.usb } });
      case 'profile_resources_list':
        return success({ profileResources: { ...catalogue, offset: 0, total: 0, resources: [] } });
      case 'profile_list':
        return success({ profiles: { profiles: [{ id: 'sim', name: 'Flight sim' }] } });
      case 'profile_assignments_get':
        return success({ profiles: { assignments: await fixture.assignments } });
      case 'system_inventory':
        return fixture.inspectionError ? { ok: false, error: fixture.inspectionError } : success({});
      case 'forget':
        fixture.forgotten.push([request.gatewayId, request.moduleId]);
        return success({});
      default:
        return { ok: false, error: 'Offline in fixture' };
    }
  });
  await page.evaluate(catalogue => {
    window.isTauri = true;
    let next = 0;
    window.__TAURI_INTERNALS__ = {
      transformCallback: () => ++next,
      unregisterCallback() {},
      async invoke(method, args) {
        if (method === 'gateway_request') return window.desktopRequest(args.request);
        if (method === 'observation_acknowledge' || method === 'observation_unsubscribe') return;
        if (method !== 'observation_subscribe' || args.topic !== 'profiles.resources') throw Error('Provider unavailable');
        const subscriptionId = String(++next);
        args.channel.onmessage({ subscriptionId, delivery: '1', frame: {
          topic: args.topic, source: 'profile-resources', session: 'desk', kind: 'snapshot',
          generation: '1', revision: '1', sequence: '1', capturedUs: '1', clockId: 'desk',
          continuity: 'baseline', payload: catalogue,
        } });
        return subscriptionId;
      },
    };
  }, catalogue);
  await render(page, 'SystemDevices', { active: true, entries: [gateway] },
    ['openModule', 'openCompanions', 'openIntegration', 'gatewayDetails', 'oninventory', 'onNavigate']);
  await expect(page.getByRole('button', { name: /^Flight stick .*Connected/ })).toBeVisible();
  return { page, fixture };
}

test('Devices combines search with status filters, then clears both from the empty result', async t => {
  const { page } = await devices(t);
  const stick = page.getByRole('button', { name: /^Flight stick/ });
  const trim = page.getByRole('button', { name: /^Trim wheel/ });
  await page.getByRole('button', { name: 'Filter', exact: true }).click();
  await page.getByRole('checkbox', { name: 'Offline' }).check();
  await expect(stick).toBeHidden();
  await expect(trim).toBeVisible();
  const search = page.getByLabel('Search components');
  await search.fill('STICK');
  await expect(page.getByText('No matching components')).toBeVisible();
  await page.getByRole('button', { name: 'Clear filters' }).click();
  await expect(search).toHaveValue('');
  await expect(page.getByRole('checkbox', { name: 'Offline' })).not.toBeChecked();
  await expect(stick).toBeVisible();
  await expect(trim).toBeVisible();
});

test('Devices shows the current route, opens the selected module and restores list focus on Back', async t => {
  const { page } = await devices(t);
  const stick = page.getByRole('button', { name: /^Flight stick/ });
  await stick.click();
  const details = page.getByRole('region', { name: 'Component details' });
  await expect(details.getByRole('heading', { name: 'Flight stick' })).toBeVisible();
  const connections = details.getByRole('region', { name: 'Device connections' });
  await expect(connections).toContainText('CAN · OpenSimGear CAN gateway');
  await expect(connections).toContainText('Current connection');
  await details.getByRole('button', { name: 'Configure device' }).click();
  await details.getByRole('button', { name: 'Back to Devices' }).click();
  await expect(stick).toBeFocused();
  assert.deepEqual((await emitted(page)).filter(event => event.name !== 'oninventory'), [
    { name: 'onNavigate', args: ['module:desk/stick'] },
    { name: 'openModule', args: ['desk', 'stick'] },
    { name: 'onNavigate', args: [null] },
  ]);
});

test('Devices topology keeps the upstream gateway when filtered and restores graph focus on Back', async t => {
  const { page } = await devices(t);
  await page.getByLabel('Search components').fill('stick');
  await page.getByRole('button', { name: 'Topology' }).click();
  const graph = page.getByRole('region', { name: /^Connection graph/ });
  await expect(graph.getByRole('button', { name: /CAN gateway, .*connection context/ })).toBeVisible();
  await expect(graph.getByRole('button', { name: /^Trim wheel/ })).toBeHidden();
  const zoom = page.getByLabel('Topology zoom');
  const fitted = await zoom.innerText();
  await page.getByRole('button', { name: 'Zoom out' }).click();
  await expect(zoom).not.toHaveText(fitted);
  await graph.press('Home');
  await expect(zoom).toHaveText(fitted);
  await graph.getByRole('button', { name: /^Flight stick/ }).click();
  await page.getByRole('button', { name: 'Back to Devices' }).click();
  await expect(graph).toBeFocused();
  await expect(page.getByLabel('Search components')).toHaveValue('stick');
});

test('Devices keeps the last inventory on inspection failure and shows new USB devices on retry', async t => {
  const { page, fixture } = await devices(t);
  fixture.usb.push({
    key: 'quadrant', port: { path: 'Auxiliary port', friendlyName: 'Throttle quadrant' },
    present: true, snapshot: { connected: true }, diagnostics: [],
  });
  fixture.inspectionError = 'Inventory inspection timed out';
  const refresh = page.getByRole('button', { name: 'Refresh' });
  const throttle = page.getByRole('button', { name: /^Throttle quadrant/ });
  await refresh.click();
  await expect(refresh).toBeEnabled();
  await expect(throttle).toBeHidden();
  await expect(page.getByRole('button', { name: /^Flight stick/ })).toBeVisible();
  fixture.inspectionError = '';
  await refresh.click();
  await expect(throttle).toBeVisible();
  await expect(refresh).toBeEnabled();
});

test('Cleanup protects assigned devices and forgets only the selected offline module', async t => {
  const { page, fixture } = await devices(t);
  fixture.assignments = [{ sourceId: 'trim', resourceId: 'pitch trim' }];
  await page.getByRole('button', { name: 'Cleanup (2)' }).click();
  const dialog = page.getByRole('dialog', { name: 'Cleanup devices' });
  await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused();
  await expect(dialog.getByText(/Flight sim \/ pitch trim/)).toBeVisible();
  await expect(dialog.getByRole('checkbox', { name: 'Select Trim wheel' })).toBeDisabled();
  await expect(dialog.getByRole('checkbox', { name: 'Select Flight stick' })).toHaveCount(0);
  await dialog.getByRole('checkbox', { name: 'Select all' }).check();
  await expect(dialog.getByRole('status')).toHaveText('1 of 2 selected');
  await dialog.getByRole('button', { name: 'Confirm' }).click();
  await expect(dialog.getByText('0 of 1 selected')).toBeVisible();
  await expect(dialog.getByRole('button', { name: 'Confirm' })).toBeDisabled();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole('button', { name: /^Brake pedals/ })).toBeHidden();
  await expect(page.getByRole('button', { name: /^Trim wheel/ })).toBeVisible();
  assert.deepEqual(fixture.forgotten, [['desk', 'brakes']]);
});

test('Cleanup rechecks profile assignments added between review and confirmation', async t => {
  const { page, fixture } = await devices(t);
  await page.getByRole('button', { name: 'Cleanup (2)' }).click();
  const dialog = page.getByRole('dialog', { name: 'Cleanup devices' });
  await dialog.getByRole('checkbox', { name: 'Select Trim wheel' }).check();
  const recheck = Promise.withResolvers();
  fixture.assignments = recheck.promise;
  await dialog.getByRole('button', { name: 'Confirm' }).click();
  await expect(dialog.getByRole('status', { name: 'Cleaning up Trim wheel' })).toBeVisible();
  recheck.resolve([{ sourceId: 'trim', resourceId: 'pitch trim' }]);
  await expect(dialog.getByText('1 of 2 selected')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect(page.getByRole('button', { name: /^Trim wheel/ })).toBeVisible();
  assert.deepEqual(fixture.forgotten, []);
});

test('Cleanup cancellation while rechecking assignments stops the whole selection', async t => {
  const { page, fixture } = await devices(t);
  await page.getByRole('button', { name: 'Cleanup (2)' }).click();
  const dialog = page.getByRole('dialog', { name: 'Cleanup devices' });
  await dialog.getByRole('checkbox', { name: 'Select all' }).check();
  await expect(dialog.getByText('2 of 2 selected')).toBeVisible();
  const recheck = Promise.withResolvers();
  fixture.assignments = recheck.promise;
  await dialog.getByRole('button', { name: 'Confirm' }).click();
  await expect(dialog.getByText('Cleaning up selected devices…')).toBeVisible();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog.getByRole('button', { name: 'Cancelling…' })).toBeDisabled();
  recheck.resolve([]);
  await expect(dialog.getByText('2 of 2 selected')).toBeVisible();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(page.getByRole('button', { name: 'Cleanup (2)' })).toBeEnabled();
  assert.deepEqual(fixture.forgotten, []);
});
