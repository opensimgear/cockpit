import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { until } from '../../scripts/reactive/cdp.mjs';

const probeDraft = (client, args) => client.callTool({
  name: 'assistant_api_connection_probe_draft',
  arguments: args,
});

export async function verifyApiDraftProbe({
  writer,
  reader,
  page,
  endpoint,
  model,
  fixtureKey,
  settings,
  click,
  fill,
  attempts: countAttempts,
  operationState,
}) {
  const saved = await settings();
  const baselineAttempts = countAttempts();
  const operationId = randomUUID();
  const args = { expectedRevision: saved.revision, endpoint, model, operationId };

  await assert.rejects(() => probeDraft(reader, args), /does not permit changes/i);
  assert.equal(countAttempts(), baselineAttempts);

  const invalid = await probeDraft(writer, { ...args, apiKey: fixtureKey });
  assert.equal(invalid.structuredContent.ok, false, 'The MCP schema must reject API keys.');
  assert.match(invalid.structuredContent.error.message, /additional|unknown|apiKey/i);
  assert.ok(!JSON.stringify(invalid).includes(fixtureKey));

  const stale = await probeDraft(writer, { ...args, operationId: randomUUID(), expectedRevision: saved.revision + 1 });
  assert.equal(stale.structuredContent.ok, false);
  assert.match(stale.structuredContent.error.message, /revision|changed/i);
  assert.equal(await page.evaluate("Boolean(document.querySelector('dialog.approval-review[open]'))"), false);
  assert.equal(countAttempts(), baselineAttempts);
  assert.deepEqual(await settings(), saved);

  const declinedId = randomUUID();
  const declined = await probeDraft(writer, { ...args, operationId: declinedId });
  assert.equal(declined.structuredContent.data.state, 'awaiting-approval');
  const summary = await until(() => page.evaluate(
    "document.querySelector('dialog.approval-review[open]')?.textContent",
  ));
  assert.ok(summary.includes(endpoint));
  assert.ok(summary.includes(model));
  assert.match(summary, /Test connection/);
  assert.ok(!summary.includes(fixtureKey));
  await click('dialog.approval-review button[value="decline"]');
  const declinedStatus = await until(() => operationState(declinedId),
    result => result.structuredContent.data.state === 'rejected');
  assert.ok(!JSON.stringify(declinedStatus).includes(fixtureKey));
  assert.equal(countAttempts(), baselineAttempts);
  assert.deepEqual(await settings(), saved);

  const approvedId = randomUUID();
  const approvedArgs = { ...args, operationId: approvedId };
  const proposal = await probeDraft(writer, approvedArgs);
  assert.equal(proposal.structuredContent.data.state, 'awaiting-approval');
  const replay = await probeDraft(writer, approvedArgs);
  assert.deepEqual(replay.structuredContent, proposal.structuredContent);
  assert.equal(countAttempts(), baselineAttempts);

  await until(() => page.evaluate(
    "Boolean(document.querySelector('dialog.approval-review[open] input[type=password]'))",
  ));
  assert.equal(await page.evaluate(
    "document.querySelector('dialog.approval-review button[value=approve]').disabled",
  ), true);
  await fill('dialog.approval-review input[aria-label="API key"]', fixtureKey);
  await click('dialog.approval-review button[value="approve"]');
  const receipt = await until(() => operationState(approvedId),
    result => result.structuredContent.data.state === 'completed');
  assert.equal(countAttempts(), baselineAttempts + 1, 'Approval must perform one synthetic provider test.');
  const probeResult = receipt.structuredContent.data.result.data;
  assert.deepEqual(probeResult, { model, streaming: true, tools: true });
  assert.ok(!JSON.stringify(receipt).includes(fixtureKey));
  assert.equal(await page.evaluate(
    "document.querySelector('dialog.approval-review input[type=password]')?.value ?? ''",
  ), '');
  assert.deepEqual(await settings(), saved, 'Testing a draft must leave the saved provider intact.');

  const completedReplay = await probeDraft(writer, approvedArgs);
  assert.equal(completedReplay.structuredContent.ok, true);
  assert.equal(countAttempts(), baselineAttempts + 1, 'Replaying a completed probe must not incur another request.');
  assert.ok(!JSON.stringify(completedReplay).includes(fixtureKey));
  assert.deepEqual(await settings(), saved);
}
