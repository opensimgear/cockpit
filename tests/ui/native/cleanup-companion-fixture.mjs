import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {randomUUID} from 'node:crypto';
import {once} from 'node:events';
import {mkdtemp} from 'node:fs/promises';
import {dirname, join} from 'node:path';
import {createInterface} from 'node:readline';
import {setTimeout as delay} from 'node:timers/promises';
import {until} from '../../../scripts/reactive/cdp.mjs';
import {verifyPublicationAccess} from './publication-access.mjs';

async function pairProbe(executable, payload, name) {
  const directory = await mkdtemp(join(dirname(process.env.OSG_DCS_BIOS_CONFIG), 'cleanup-peer-'));
  const client = spawn(executable, [directory], {
    windowsHide:true, stdio:['pipe','pipe','ignore'],
    env:{...process.env, OSG_SQLITE_DATABASE:join(directory, 'cockpit.sqlite3')},
  });
  const lines = createInterface({input:client.stdout});
  const replies = lines[Symbol.asyncIterator]();
  const exited = once(client, 'exit').catch(() => []);
  const call = async request => {
    client.stdin.write(JSON.stringify(request) + '\n');
    const reply = await replies.next();
    assert.ok(!reply.done, 'Native companion fixture closed before replying');
    const {ok,state} = JSON.parse(reply.value);
    assert.equal(ok, true, 'Native companion fixture rejected its command');
    return state;
  };
  try {
    await call({type:'pair-start',payload,name});
    await until(() => call({type:'status'}), status => status.phase === 'paired' && !status.busy);
  } finally {
    client.stdin.end();
    if (await Promise.race([exited, delay(2_000, false, {ref:false})]) === false) {
      client.kill();
      await exited;
    }
    lines.close();
  }
}

export async function verifySameHostCleanup({invoke, call, freePort, executable}) {
  const host = async (command, companion = {}) => {
    const response = await invoke('gateway_request', {
      request:{command,companion,clientId:'trusted-same-host-cleanup-fixture'},
    });
    assert.equal(response.ok, true, response.error);
    return response.state.companions;
  };
  const inventory = () => host('companion_inventory');
  const initial = await inventory();
  assert.equal(initial.listener.configuredEnabled, false);
  await host('companion_enable', {
    address:'127.0.0.1', advertisedHost:'127.0.0.1', port:await freePort(), discovery:false,
    expectedSettingsRevision:initial.listener.settingsRevision,
  });
  try {
    const targets = [];
    for (const suffix of ['first', 'second']) {
      const name = `Cleanup fixture ${suffix} ${randomUUID().slice(0,8)}`;
      const offer = await host('companion_pair_offer');
      await pairProbe(executable, JSON.parse(offer.pairing.manualPayload), name);
      const paired = await until(async () => (await inventory()).host.clients.find(row => row.name === name),
        row => row?.connected === false);
      targets.push({kind:'companion',companionId:paired.companionId});
    }
    await verifyPublicationAccess({invoke,call,inventory,companionId:targets[0].companionId});
    const preview = await call('devices_cleanup_preview', {targets});
    assert.equal(preview.ok, true, JSON.stringify(preview.error));
    assert.deepEqual(preview.data.targets.map(item => item.eligible), [true,true]);
    const operationId = randomUUID();
    const selectedIds = preview.data.targets.map(item => item.id);
    const pending = await call('devices_cleanup_apply', {
      previewId:preview.data.previewId, previewHash:preview.data.previewHash,
      selectedIds,expectedActiveOwner:null,operationId,
    });
    assert.equal(pending.data?.state, 'awaiting-approval', JSON.stringify(pending));
    const review = await until(() => invoke('mcp_approval_review'),
      current => current?.proposalId === pending.data.proposalId);
    await invoke('mcp_approval_respond', {proposalId:review.proposalId,approved:true,password:null});
    const completed = await until(() => call('operation_status', {operationId}),
      current => !['awaiting-approval','executing'].includes(current?.data?.state));
    assert.equal(completed.data?.state, 'completed', JSON.stringify(completed));
    assert.deepEqual(completed.data.result.data.receipts, selectedIds.map(id => ({id,state:'removed'})));
    const current = (await inventory()).host.clients;
    for (const target of targets) assert.ok(!current.some(row => row.companionId === target.companionId));
  } finally {
    await host('companion_disable', {expectedSettingsRevision:(await inventory()).listener.settingsRevision});
  }
}
