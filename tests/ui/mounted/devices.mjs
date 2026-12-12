import assert from 'node:assert/strict';
import test from 'node:test';
import { componentPage, expect, render } from './browser.mjs';

// No service runs in this fixture. A failed observation connection exercises
// the fallback status read, and all gateway traffic terminates in this page.
async function devicePage(t, prefix, respond) {
  const page = await componentPage(t);
  const calls = [];
  await page.route('**/api/observe/**', route => route.fulfill({ status: 503 }));
  await page.route('**/api/gateway/', async route => {
    const { clientId, ...request } = route.request().postDataJSON();
    if (!request.command.startsWith(prefix)) {
      return route.fulfill({ json: { ok: false, error: 'Service unavailable in fixture' } });
    }
    calls.push(request);
    const controllers = await respond(request);
    const json = controllers instanceof Error
      ? { ok: false, error: controllers.message }
      : { ok: true, state: { controllers } };
    await route.fulfill({ json });
  });
  return { page, calls };
}

test('Debug opens a live HID interface only on request and closes it when leaving the tab', async t => {
  const live = { interfaceId: 'live:1', product: 'Throttle', contractFingerprint: 'contract' };
  const cached = { interfaceId: 'old', product: 'Pedals' };
  const { page, calls } = await devicePage(t, 'controller_hid_', request => {
    switch (request.command) {
      case 'controller_hid_list': return { interfaces: [live] };
      case 'controller_hid_catalog': return { snapshots: [cached] };
      case 'controller_hid_record_list': return { recordings: [] };
      case 'controller_hid_snapshot': return cached;
      case 'controller_hid_inspect': return live;
      case 'controller_hid_open': return { ...live, generation: '7' };
      case 'controller_hid_close': return { interfaceId: live.interfaceId, generation: '7' };
      default: return Error('Unexpected HID command');
    }
  });
  await page.clock.install();
  await render(page, 'DebugPanel', { runtimeState: { stale: true, status: null } });
  const tab = page.getByRole('tab', { name: 'HID interfaces' });
  const panel = page.getByRole('region', { name: 'HID service inspection' });
  await expect(panel).toBeHidden();
  await tab.click();
  const open = panel.getByRole('button', { name: 'Open', exact: true });
  await expect(open).toBeDisabled();
  assert.deepEqual(calls, []);

  await panel.getByRole('button', { name: 'Refresh' }).click();
  const picker = panel.getByRole('combobox', { name: 'HID interface' });
  await picker.selectOption({ label: 'Pedals · last observed' });
  await expect(panel.getByText(/Last observed descriptor · offline/)).toBeVisible();
  await expect(open).toBeDisabled();
  await picker.selectOption({ label: 'Throttle · unprobed' });
  await expect(open).toBeEnabled();
  assert.deepEqual(calls.map(call => call.command), [
    'controller_hid_list', 'controller_hid_catalog', 'controller_hid_record_list',
    'controller_hid_snapshot', 'controller_hid_inspect',
  ]);
  await open.click();
  await expect(panel.getByText(/Live capture generation: 7/)).toBeVisible();
  await expect(panel.getByLabel('HID GET report ID')).toBeEnabled();
  await page.clock.fastForward(5000);
  await page.getByRole('tab', { name: 'Incoming telemetry' }).click();
  await expect(panel).toBeHidden();
  await expect.poll(() => calls.at(-1)?.command).toBe('controller_hid_close');
  assert.deepEqual(calls.slice(5), [
    { command: 'controller_hid_open', interfaceId: live.interfaceId, contractFingerprint: 'contract' },
    { command: 'controller_hid_close', interfaceId: live.interfaceId, generation: '7' },
  ]);
});

test('recording import rejects oversized files before reading and can retry and seek offline', async t => {
  const { page, calls } = await devicePage(t, 'controller_hid_', request => {
    const replayId = 'offline';
    if (request.command === 'controller_hid_replay_import') return { replayId, metadata: { generation: '3' } };
    if (request.command === 'controller_hid_replay_read') return { replayId, records: [], positionUs: request.elapsedUs };
    if (request.command === 'controller_hid_replay_close') return { replayId };
    return Error('Unexpected live HID operation');
  });
  await render(page, 'DebugHidInspector', {});
  const input = page.getByLabel('Import HID recording');
  const read = await input.evaluate(async element => {
    // Simulate file metadata without allocating a 64 MiB payload.
    const transfer = new DataTransfer();
    transfer.items.add(new File(['{}'], 'oversized.json'));
    element.files = transfer.files;
    const file = element.files[0];
    Object.defineProperty(file, 'size', { value: 64 * 1024 * 1024 + 1 });
    let wasRead = false;
    file.text = async () => { wasRead = true; return '{}'; };
    element.dispatchEvent(new Event('change', { bubbles: true }));
    await new Promise(requestAnimationFrame);
    return wasRead;
  });
  await expect(page.getByRole('alert')).toContainText('64 MiB');
  await expect(input).toHaveValue('');
  assert.equal(read, false);
  assert.deepEqual(calls, []);

  const recording = '{"format":"osg-hid-recording"}';
  await input.setInputFiles({ name: 'recording.json', mimeType: 'application/json', buffer: Buffer.from(recording) });
  await expect(page.getByText(/Replay does not inject inputs/)).toBeVisible();
  const seek = page.getByRole('button', { name: 'Seek', exact: true });
  const time = page.getByLabel('HID replay seek time');
  await time.fill('-1');
  await expect(seek).toBeDisabled();
  await time.fill('25');
  await seek.click();
  await expect(page.getByText(/position 25 /)).toBeVisible();
  await page.getByRole('button', { name: 'Close replay' }).click();
  await expect(time).toBeHidden();
  await expect.poll(() => calls.length).toBe(4);
  assert.deepEqual(calls.map(call => call.command), [
    'controller_hid_replay_import', 'controller_hid_replay_read',
    'controller_hid_replay_read', 'controller_hid_replay_close',
  ]);
  assert.equal(calls[0].recording, recording);
  assert.equal(calls[1].elapsedUs, '0');
  assert.equal(calls[2].elapsedUs, '25');
  assert.equal(calls[2].seek, true);
  assert.ok(calls.slice(1).every(request => request.replayId === 'offline'));
});

const source = { id: 'stick', online: true, baselineReady: true };
const selection = { mode: 'hide-from-process', executable: 'C:\\Games\\Flight.exe' };
const status = {
  platform: 'windows', enabled: true, qualified: true, reason: 'Fixture',
  modes: [
    { mode: 'visible', label: 'Visible', supported: true },
    { mode: 'hide-from-process', label: 'Hide from a process', supported: true },
  ],
  intent: { mode: 'visible' }, global: { inspected: false },
  recovery: { required: true, id: 'recovery-1' },
};

test('visibility edits save only the selected source and recovery uses the displayed session', async t => {
  const { page, calls } = await devicePage(t, 'controller_visibility_', request => {
    const visibility = { ...status };
    if (request.command === 'controller_visibility_processes') {
      visibility.processes = [{ pid: 93, path: selection.executable }];
    }
    if (request.command === 'controller_visibility_save') visibility.intent = selection;
    if (request.command === 'controller_visibility_restore') visibility.recovery = { required: false };
    return { visibility };
  });
  await render(page, 'DeviceVisibility', { source });
  const save = page.getByRole('button', { name: 'Save visibility selection' });
  await page.getByLabel('Saved policy').selectOption({ label: 'Hide from a process' });
  await expect(save).toBeDisabled();
  await page.getByRole('button', { name: 'Choose a running application' }).click();
  await page.getByLabel('Running executables').selectOption({ label: selection.executable + ' (PID 93)' });
  const path = page.getByRole('textbox', { name: 'Executable path' });
  await expect(path).toHaveValue(selection.executable);
  await path.fill('  ' + selection.executable + '  ');
  await save.click();
  await expect(path).toHaveValue(selection.executable);
  await page.getByRole('button', { name: 'Inspect HidHide' }).click();
  const restore = page.getByRole('button', { name: 'Restore visibility' });
  await restore.click();
  await expect(restore).toBeDisabled();
  await expect(save).toBeEnabled();
  assert.deepEqual(calls, [
    { command: 'controller_visibility_status', sourceId: source.id },
    { command: 'controller_visibility_processes', sourceId: source.id, offset: 0 },
    { command: 'controller_visibility_save', sourceId: source.id, intent: selection },
    { command: 'controller_visibility_inspect', sourceId: source.id },
    { command: 'controller_visibility_restore', sourceId: source.id, sessionId: 'recovery-1' },
  ]);
});

test('a failed retained-job cleanup stays visible and never automatically replays', async t => {
  const job = { jobId: 'retained-job', active: true, phase: 'running', message: 'Previous session in use' };
  const { page, calls } = await devicePage(t, 'controller_visibility_', request => {
    if (request.command === 'controller_visibility_status') {
      return { visibility: { ...status, platform: 'linux', qualified: false, launch: { job } } };
    }
    return Error('Restoration reply unavailable');
  });
  await page.clock.install();
  await render(page, 'DeviceVisibility', { source });
  const stop = page.getByRole('button', { name: 'Stop retained isolated application' });
  await expect(page.getByText(/Previous session in use/)).toBeVisible();
  await expect(page.getByText('Application directory')).toHaveCount(0);
  await stop.click();
  await expect.poll(() => page.evaluate(async () => {
    // The global toast host lives outside DeviceVisibility.
    const { notifications } = await import('/src/lib/notifications.ts');
    let errors;
    const stop = notifications.subscribe(items => {
      errors = items.filter(item => item.kind === 'error').map(item => item.message);
    });
    stop();
    return errors;
  })).toEqual(['Restoration reply unavailable']);
  await expect(stop).toBeEnabled();
  await page.clock.fastForward(5000);
  assert.deepEqual(calls.slice(1), [
    { command: 'controller_visibility_restore', sourceId: source.id, jobId: job.jobId },
  ]);
});
