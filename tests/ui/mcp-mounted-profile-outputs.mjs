import assert from 'node:assert/strict';
import { until } from '../../scripts/reactive/cdp.mjs';
import { loadModules } from '../../src/lib/test-module-loader.mjs';

const decode = read => JSON.parse(Buffer.from(read.data.base64, 'base64').toString('utf8')).document;

export async function verifyMountedProfileOutputs({page, writer, read, change, history}) {
  const modules = await loadModules(['./profile-desktop-blocks', './profile-graph']);
  const { desktopBlock, desktopConfigureInput } = modules.get('./profile-desktop-blocks');
  const { graphVirtualPorts } = modules.get('./profile-graph');
  const keyboard = desktopConfigureInput(desktopBlock('keyboard', 'mounted-keyboard'), {
    portId: 'key-79', action: { kind: 'repeat', key: 79, delayMs: 325, intervalMs: 67 },
  });
  const layout = {
    buttons: ['fire', 'confirm'], axes: [{ portId: 'throttle', range: 'unipolar', fallback: 1234 }], hats: ['view'],
  };
  const controller = {
    id: 'mounted-controller', name: 'Mounted authoring controller', required: true,
    layout, ports: graphVirtualPorts(layout),
  };
  const before = await read({});
  const edit = outputs => ({
    edits: [{ kind: 'replace_desktop_outputs', outputs },
      { kind: 'replace_virtual_outputs', outputs: [controller] }],
  });
  const invalid = structuredClone(keyboard);
  invalid.actions.find(item => item.portId === 'key-79').action.intervalMs = 7;
  const denied = await change(writer, edit([invalid]), before.data.editorRevision);
  assert.equal(denied.ok, false, JSON.stringify(denied));
  assert.equal((await read({})).data.draftHash, before.data.draftHash, 'A rejected timing edit leaves both outputs unchanged.');

  const changed = await change(writer, edit([keyboard]), before.data.editorRevision);
  assert.equal(changed.ok, true, JSON.stringify(changed));
  assert.deepEqual(changed.data.effects, {saved:false, applied:false});
  const edited = await read({});
  const document = decode(edited);
  const repeat = document.desktopOutputs[0].actions.find(item => item.portId === 'key-79');
  assert.deepEqual(repeat.action, { kind:'repeat', key:79, delayMs:325, intervalMs:67 });
  assert.deepEqual(document.virtualOutputs[0], JSON.parse(JSON.stringify(controller)));

  const click = selector => until(() => page.evaluate(`(() => {
    const target = document.querySelector(${JSON.stringify(selector)});
    if (!target || target.disabled) return false;
    target.click();
    return true;
  })()`));
  await click('[data-node-id="mounted-keyboard"] .block-heading');
  await click('[aria-label="Keyboard editor"] button[aria-label="Configure Right arrow"]');
  assert.deepEqual(await page.evaluate(`[...document.querySelectorAll('[aria-label="Right arrow settings"] input')]
    .map(field => field.valueAsNumber)`), [325, 67]);
  await click('[data-node-id="mounted-controller"] .block-heading');
  await until(() => page.evaluate("!!document.querySelector('.virtual-editor')"));
  const virtualSettings = await page.evaluate(`(() => {
    const editor = document.querySelector('.virtual-editor');
    const value = label => editor.querySelector('[aria-label="' + label + '"]').value;
    return [editor.querySelector('input[maxlength="80"]').value, editor.querySelector('input[type="checkbox"]').checked,
      ...['Buttons', 'Axes', 'Hats', 'Axis 1 range', 'Axis 1 neutral'].map(value)];
  })()`);
  assert.deepEqual(virtualSettings, [controller.name, true, '2', '1', '1', 'unipolar', '1234']);

  const undone = await history('undo', edited.data.editorRevision);
  assert.equal(undone.ok, true, JSON.stringify(undone));
  assert.equal((await read({})).data.draftHash, before.data.draftHash);
  const redone = await history('redo', undone.data.editorRevision);
  assert.equal(redone.ok, true, JSON.stringify(redone));
  assert.equal((await read({})).data.draftHash, edited.data.draftHash);
  await until(() => page.evaluate("!!document.querySelector('[data-node-id=mounted-controller]')"));
}
