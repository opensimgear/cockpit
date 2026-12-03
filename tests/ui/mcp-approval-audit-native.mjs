import assert from 'node:assert/strict';
import {until} from '../../scripts/reactive/cdp.mjs';

export async function verifyApprovalAudit({invoke,operationId,proposalId,target,stages,excluded}) {
  const eventTypes = stages.map(stage=>`mcp_approval_${stage}`);
  const events = await until(async()=>{
    const reply = await invoke('gateway_request',{request:{command:'activity_query',
      clientId:'native-approval-audit-fixture',activityFilter:{eventTypes,entityId:target},
    }});
    assert.equal(reply.ok,true,reply.error);
    return reply.state.activity.events.filter(event=>event.detail.includes(`Operation ID ${operationId}`));
  },entries=>entries.length>=stages.length);
  assert.deepEqual(events.map(event=>event.eventType),eventTypes);
  assert.ok(events.every(event=>event.entityId===target && event.source==='mcp' &&
    event.detail.includes(`Proposal ID ${proposalId}`)),'Audit must identify the exact target and proposal.');
  const text = JSON.stringify(events);
  assert.ok(excluded.every(value=>typeof value==='string' && value.length>0));
  assert.ok(excluded.every(value=>!text.includes(value)),'Approval audit exposed fixture prompt or credential material.');
}
