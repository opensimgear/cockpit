import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { until } from '../../scripts/reactive/cdp.mjs';
import { loadModules } from '../../src/lib/test-module-loader.mjs';

const decode = read => JSON.parse(Buffer.from(read.data.base64, 'base64').toString('utf8')).document;
const binding = (id, from, out, to, input) => ({
  id, from: {nodeId:from, portId:out}, to: {nodeId:to, portId:input},
});

export async function verifyMountedVehicleRoutes({page, writer, call, sessionId, read, change, history}) {
  const modules = await loadModules(['./profile-processing']);
  const { processingTemplate } = modules.get('./profile-processing');
  const tap = processingTemplate('tap', 'mounted-tap');
  tap.operation.rule.edge = 'release';
  const repeat = processingTemplate('repeat', 'mounted-repeat');
  repeat.operation.rule.frequencyHz = 7.5;
  const hornet = {
    id:'mounted-hornet', name:'Hornet button source', kind:'device', required:false,
    ports:[{id:'button', name:'Button', direction:'output', contract:tap.inputs[0].contract}],
  };
  const viper = {...hornet, id:'mounted-viper', name:'Viper button source'};
  const tabs = [
    {id:'vehicle-1', gameId:'dcs', vehicleId:'FA-18C_hornet', vehicleName:'F/A-18C', nodeIds:[hornet.id,tap.id]},
    {id:'vehicle-2', gameId:'dcs', vehicleId:'F-16C_50', vehicleName:'F-16C', nodeIds:[viper.id,repeat.id]},
  ];
  const routes = [
    binding('tap-source', hornet.id, 'button', tap.id, 'in'),
    binding('tap-destination', tap.id, 'out', 'mounted-keyboard', 'key-4'),
    binding('repeat-source', viper.id, 'button', repeat.id, 'in'),
    binding('repeat-destination', repeat.id, 'out', 'mounted-keyboard', 'key-4'),
  ];
  const before = await read({});
  const authored = await change(writer, {edits:[
    {kind:'set_eligibility', eligibility:{gameIds:['dcs']}},
    {kind:'upsert_resource', resource:hornet},
    {kind:'upsert_resource', resource:viper},
    {kind:'upsert_processing_node', node:tap},
    {kind:'upsert_processing_node', node:repeat},
    ...routes.map(route => ({kind:'upsert_binding', binding:route})),
    {kind:'replace_vehicle_tabs', tabs},
  ]}, before.data.editorRevision);
  assert.equal(authored.ok, true, JSON.stringify(authored));
  assert.deepEqual(authored.data.effects, {saved:false, applied:false});
  const valid = await read({});
  assert.deepEqual(decode(valid).eligibility.gameIds, ['dcs']);
  assert.deepEqual(decode(valid).vehicleTabs, tabs);
  assert.deepEqual(decode(valid).bindings, routes);

  await until(() => page.evaluate(`(() => {
    const edge = document.querySelector('.signal-edge-hit');
    if (!edge) return false;
    edge.dispatchEvent(new KeyboardEvent('keydown', {key:'Enter', bubbles:true}));
    return true;
  })()`));
  const inspectTransform = async (id, field) => {
    await until(() => page.evaluate(`(() => {
      const chip = document.querySelector('[data-transform-id="${id}"]');
      if (!chip) return false;
      chip.click();
      return true;
    })()`));
    return until(() => page.evaluate(`document.querySelector('[aria-label="${field}"]')?.value`));
  };
  assert.equal(await inspectTransform(tap.id, 'Trigger'), 'release');
  assert.equal(await inspectTransform(repeat.id, 'Frequency (Hz)'), '7.5');

  // Invalid routes can stay in a draft for diagnosis. Native Save must refuse them.
  const crossed = await change(writer, {edits:[{kind:'upsert_binding', binding:
    binding('repeat-source', tap.id, 'out', repeat.id, 'in'),
  }]}, valid.data.editorRevision);
  assert.equal(crossed.ok, true, JSON.stringify(crossed));
  const rejected = await call(writer, 'profile_editor_save', {
    operationId:randomUUID(), sessionId, editorId:valid.data.editorId,
    expectedEditorRevision:crossed.data.editorRevision, expectedSavedRevision:null,
    expectedActiveOwner:null, apply:'save-only',
  });
  assert.equal(rejected.ok, false, JSON.stringify(rejected));
  assert.match(JSON.stringify(rejected), /cannot connect different vehicle tabs/i);
  const uncrossed = await history('undo', crossed.data.editorRevision);
  assert.equal(uncrossed.ok, true, JSON.stringify(uncrossed));
  assert.equal((await read({})).data.draftHash, valid.data.draftHash);

  const bypassed = await change(writer, {edits:[
    {kind:'remove_binding', id:'tap-source'},
    {kind:'upsert_binding', binding:binding('tap-destination', hornet.id, 'button', 'mounted-keyboard', 'key-4')},
    {kind:'remove_processing_node', id:tap.id},
    {kind:'replace_vehicle_tabs', tabs:[{...tabs[0],nodeIds:[hornet.id]},tabs[1]]},
  ]}, uncrossed.data.editorRevision);
  assert.equal(bypassed.ok, true, JSON.stringify(bypassed));
  const withoutTap = decode(await read({}));
  assert.deepEqual(withoutTap.processingNodes.map(node => node.id), [repeat.id]);
  assert.deepEqual(withoutTap.bindings, [
    binding('tap-destination', hornet.id, 'button', 'mounted-keyboard', 'key-4'), ...routes.slice(2),
  ]);
  const restored = await history('undo', bypassed.data.editorRevision);
  assert.equal(restored.ok, true, JSON.stringify(restored));
  assert.equal((await read({})).data.draftHash, valid.data.draftHash);
}
