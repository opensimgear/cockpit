import assert from 'node:assert/strict';
import {createHash, randomUUID} from 'node:crypto';
import {until} from '../../scripts/reactive/cdp.mjs';
import {verifyMountedProfileOpen} from './mcp-mounted-profile-open.mjs';
import {verifyMountedProfileOutputs} from './mcp-mounted-profile-outputs.mjs';
import {observedButton, verifyMountedVehicleRoutes} from './mcp-mounted-profile-vehicle-routes.mjs';

export async function verifyMountedProfileSession({page, writer, reader, outsider, call, title}) {
  const tool = 'profile_editor_status';
  const readCatalogue = (await reader.listTools()).tools;
  assert.ok(readCatalogue.some(item => item.name === tool), 'MCP can observe the open Profiles editor');
  assert.ok(!readCatalogue.some(item => item.name === 'profile_editor_attach'));
  const writeCatalogue = (await writer.listTools()).tools;
  assert.ok(writeCatalogue.some(item => item.name === 'profile_editor_begin'), 'MCP can open drafts in the Profiles editor');
  assert.ok(writeCatalogue.some(item => item.name === 'profile_editor_change'), 'MCP can edit the open Profiles draft');
  assert.ok(writeCatalogue.some(item => item.name === 'profile_editor_history'));
  assert.ok(writeCatalogue.some(item => item.name === 'profile_editor_save'), 'MCP can save the open Profiles draft');
  assert.ok(!readCatalogue.some(item => item.name === 'profile_editor_change'));
  const snapshot = await call(reader, tool, {});
  assert.equal(snapshot.ok, true, JSON.stringify(snapshot));
  const metadata = snapshot.data;
  assert.equal(metadata.binding, 'visible-editor');
  assert.equal(metadata.baseRevision, null);
  assert.equal(metadata.dirty, true);
  assert.equal(metadata.draft, undefined);
  assert.equal(metadata.document, undefined);
  assert.equal(metadata.sessionId, undefined);
  const mutation = fields => ({...fields, operationId:randomUUID()});
  const attach = mutation({editorId:metadata.editorId, expectedEditorRevision:metadata.editorRevision});
  await assert.rejects(() => call(reader, 'profile_editor_attach', attach), /does not permit changes/i);
  const attached = await call(writer, 'profile_editor_attach', attach);
  assert.equal(attached.ok, true, JSON.stringify(attached));
  assert.deepEqual(await call(writer, 'profile_editor_attach', attach), attached);
  assert.equal((await call(outsider, 'profile_editor_attach', mutation(attach))).ok, false);
  const {sessionId} = attached.data;
  const read = fields => call(writer, 'profile_editor_read', {sessionId, ...fields});
  const change = (client, fields, editorRevision) => call(client, 'profile_editor_change',
    mutation({sessionId, expectedEditorRevision:editorRevision, ...fields}));
  const history = (action, editorRevision) => call(writer, 'profile_editor_history',
    mutation({sessionId, expectedEditorRevision:editorRevision, action}));
  assert.equal((await call(outsider, 'profile_editor_read', {sessionId})).ok, false);
  const original = await read({});
  assert.equal(original.ok, true, JSON.stringify(original));
  assert.equal(original.data.nextOffset, null);
  const bytes = Buffer.from(original.data.base64, 'base64');
  assert.equal(original.data.byteLength, bytes.length);
  assert.equal(original.data.draftHash, 'sha256:'+createHash('sha256').update(bytes).digest('hex'));
  const draft = JSON.parse(bytes.toString('utf8'));
  assert.equal(draft.document.name, 'Mounted fixture profile');
  assert.deepEqual(draft.assignments, []);
  await page.evaluate(`(() => {
    document.querySelector('button[aria-label="Edit profile name"]').click();
  })()`);
  await until(() => page.evaluate(`!!document.querySelector('input[aria-label="Profile name"]')`));
  await page.evaluate(`(() => {
    const input = document.querySelector('input[aria-label="Profile name"]');
    input.value = 'Updated mounted fixture';
    input.dispatchEvent(new Event('input',{bubbles:true}));
  })()`);
  assert.equal((await call(reader, tool, {})).data.busy, true);
  assert.equal((await change(writer, {edits:[{kind:'set_name',name:'Blocked by pending input'}]}, metadata.editorRevision)).ok, false);
  assert.deepEqual((await read({})).data.draftHash, original.data.draftHash);
  const pendingName = () => page.evaluate(`document.querySelector('input[aria-label="Profile name"]')?.value`);
  assert.equal(await pendingName(), 'Updated mounted fixture');
  await page.evaluate(`document.querySelector('input[aria-label="Profile name"]')
    .dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true}))`);
  await until(title, value => value === 'Updated mounted fixture');
  const edited = await read({});
  assert.equal(edited.ok, true, JSON.stringify(edited));
  assert.equal(edited.data.editorId, metadata.editorId);
  assert.ok(edited.data.editorRevision > metadata.editorRevision);
  assert.equal((await read({expectedEditorRevision:metadata.editorRevision})).ok, false);
  const edits = [{kind:'set_name',name:'Profile edited through MCP'}];
  const revision = edited.data.editorRevision;
  const savedBeforeEdits = await call(writer, 'profiles_list', {});
  await assert.rejects(() => change(reader, {edits}, revision), /does not permit changes/i);
  assert.equal((await change(outsider, {edits}, revision)).ok, false);
  assert.equal((await change(writer, {edits}, metadata.editorRevision)).ok, false);
  assert.equal((await change(writer, {edits:[{...edits[0],unexpected:true}]}, revision)).error.code, 'invalid_arguments');
  assert.equal((await history('redo', revision)).ok, false);
  const editArgs = mutation({sessionId, expectedEditorRevision:revision, edits});
  const remotelyEdited = await call(writer, 'profile_editor_change', editArgs);
  assert.equal(remotelyEdited.ok, true, JSON.stringify(remotelyEdited));
  assert.ok(remotelyEdited.data.editorRevision > revision);
  assert.deepEqual(remotelyEdited.data.effects, {saved:false, applied:false});
  assert.ok(remotelyEdited.data.diff.changes.some(item => item.path === '/document/name'));
  assert.deepEqual(await call(writer, 'profile_editor_change', editArgs), remotelyEdited);
  assert.equal(await title(), 'Profile edited through MCP');
  const undone = await history('undo', remotelyEdited.data.editorRevision);
  assert.equal(undone.ok, true, JSON.stringify(undone));
  assert.equal(undone.data.canRedo, true);
  assert.equal(await title(), 'Updated mounted fixture');
  const redone = await history('redo', undone.data.editorRevision);
  assert.equal(redone.ok, true, JSON.stringify(redone));
  assert.equal(await title(), 'Profile edited through MCP');
  await page.evaluate(`document.querySelector('section.profiles-workspace button[aria-label="Undo"]').click()`);
  await until(title, value => value === 'Updated mounted fixture');
  const beforeReplacement = await read({});
  const currentDraft = JSON.parse(Buffer.from(beforeReplacement.data.base64, 'base64').toString('utf8'));
  const replaced = await change(writer, {
    document:{...currentDraft.document,name:'Replaced mounted fixture'}, assignments:[],
  }, beforeReplacement.data.editorRevision);
  assert.equal(replaced.ok, true, JSON.stringify(replaced));
  assert.equal(await title(), 'Replaced mounted fixture');
  const same = await change(writer, {assignments:[]}, replaced.data.editorRevision);
  assert.equal(same.ok, true, JSON.stringify(same));
  assert.equal(same.data.changed, false);
  await verifyMountedProfileOutputs({page, writer, read, change, history});
  const missing = await verifyMountedVehicleRoutes({page, writer, call, sessionId, read, change, history});
  const broken = await read({});
  assert.equal(broken.ok, true, JSON.stringify(broken));
  const rejected = await call(writer, 'profile_editor_save', mutation({sessionId, editorId:metadata.editorId,
    expectedEditorRevision:broken.data.editorRevision, expectedSavedRevision:null, expectedActiveOwner:null, apply:'save-only'}));
  assert.equal(rejected.ok, false, JSON.stringify(rejected));
  assert.match(rejected.error.message, /Remove broken component before saving: Hornet button source/);
  assert.deepEqual((await read({})).data.draftHash, broken.data.draftHash);
  const assignments = process.env.OSG_MCP_TEST_PROFILE_CONTROLLER === '1'
    ? [await observedButton(reader, call, missing.resourceId)] : [];
  const repaired = await change(writer, {assignments}, broken.data.editorRevision);
  assert.equal(repaired.ok, true, JSON.stringify(repaired));
  assert.deepEqual(await call(writer, 'profiles_list', {}), savedBeforeEdits);
  const saveDraft = await read({});
  assert.equal(saveDraft.ok, true, JSON.stringify(saveDraft));
  const exactDraft = JSON.parse(Buffer.from(saveDraft.data.base64, 'base64').toString('utf8'));
  assert.deepEqual(exactDraft.assignments, assignments);
  const runtime = async () => {
    const result = await call(writer, 'profile_status', {});
    assert.equal(result.ok, true, JSON.stringify(result));
    return {owner:result.data.profileSession.owner, state:result.data.profileSession.state};
  };
  const runtimeBeforeSave = await runtime();
  const saveArgs = mutation({sessionId, editorId:metadata.editorId, expectedEditorRevision:saveDraft.data.editorRevision,
    expectedSavedRevision:null, expectedActiveOwner:runtimeBeforeSave.owner, apply:'save-only'});
  const staleSave = await call(writer, 'profile_editor_save', {...saveArgs, operationId:randomUUID(), expectedEditorRevision:saveDraft.data.editorRevision-1});
  assert.equal(staleSave.ok, false, JSON.stringify(staleSave));
  const foreignSave = await call(outsider, 'profile_editor_save', {...saveArgs, operationId:randomUUID()});
  assert.equal(foreignSave.ok, false, JSON.stringify(foreignSave));
  const savedDraft = await call(writer, 'profile_editor_save', saveArgs);
  assert.equal(savedDraft.ok, true, JSON.stringify(savedDraft));
  const storedOutputs = await call(reader, 'profile_get', { id:metadata.profileId });
  assert.equal(storedOutputs.ok, true, JSON.stringify(storedOutputs));
  assert.deepEqual(storedOutputs.data.assignments, assignments);
  const portable = await call(reader, 'profile_export', { id:metadata.profileId });
  assert.equal(portable.ok, true, JSON.stringify(portable));
  assert.deepEqual(portable.data.document, storedOutputs.data.document);
  assert.equal(portable.data.assignments, undefined);
  for (const local of [missing, ...assignments]) {
    assert.ok(!JSON.stringify(portable.data).includes(local.sourceId), 'A portable export must not include local assignments');
  }
  assert.deepEqual(storedOutputs.data.document.desktopOutputs, exactDraft.document.desktopOutputs);
  assert.deepEqual(storedOutputs.data.document.virtualOutputs, exactDraft.document.virtualOutputs);
  assert.deepEqual(storedOutputs.data.document.processingNodes, exactDraft.document.processingNodes);
  assert.deepEqual(storedOutputs.data.document.vehicleTabs, exactDraft.document.vehicleTabs);
  assert.deepEqual(storedOutputs.data.document.bindings, exactDraft.document.bindings);
  assert.deepEqual(savedDraft.data.effects, {saved:true, applied:false});
  assert.equal(savedDraft.data.saveApplication.state, 'saved');
  assert.deepEqual(await call(writer, 'profile_editor_save', saveArgs), savedDraft);
  const postSave = await call(reader, tool, {});
  assert.equal(postSave.ok, true, JSON.stringify(postSave));
  assert.equal(postSave.data.editorId, metadata.editorId);
  assert.equal(postSave.data.editorRevision, savedDraft.data.editorRevision);
  assert.equal(postSave.data.dirty, false);
  assert.ok(postSave.data.baseRevision >= 1);
  assert.equal(savedDraft.data.editorId, metadata.editorId);
  const afterSaveRead = await read({});
  assert.equal(afterSaveRead.ok, true, JSON.stringify(afterSaveRead));
  assert.deepEqual(JSON.parse(Buffer.from(afterSaveRead.data.base64, 'base64').toString('utf8')), exactDraft);
  assert.deepEqual(await runtime(), runtimeBeforeSave);
  const savedList = await call(writer, 'profiles_list', {});
  assert.equal(savedList.ok, true, JSON.stringify(savedList));
  assert.ok(savedList.data.profiles.some(row => row.name === 'Replaced mounted fixture'));
  // The following activation scenario uses no workstation-specific output slots.
  const changedAfterSave = await change(writer, {
    document:{...currentDraft.document, revision:postSave.data.baseRevision, name:'Replaced mounted fixture update'}, assignments:[],
  }, postSave.data.editorRevision);
  assert.equal(changedAfterSave.ok, true, JSON.stringify(changedAfterSave));
  const updateArgs = mutation({sessionId, editorId:metadata.editorId,
    expectedEditorRevision:changedAfterSave.data.editorRevision, expectedSavedRevision:postSave.data.baseRevision,
    expectedActiveOwner:null, apply:'replace-own-active'});
  const staleBase = await call(writer, 'profile_editor_save', {...updateArgs, operationId:randomUUID(), expectedSavedRevision:null});
  assert.equal(staleBase.ok, false, JSON.stringify(staleBase));
  assert.match(JSON.stringify(staleBase), /saved base revision/i);
  const wrongOwner = {session:randomUUID(), generation:1, profileId:metadata.profileId, profileRevision:1, gameId:null};
  const staleOwner = await call(writer, 'profile_editor_save', {...updateArgs, operationId:randomUUID(), expectedActiveOwner:wrongOwner});
  assert.equal(staleOwner.ok, false, JSON.stringify(staleOwner));
  assert.match(JSON.stringify(staleOwner), /active profile changed/i);
  const updatedSavedDraft = await call(writer, 'profile_editor_save', updateArgs);
  assert.equal(updatedSavedDraft.ok, true, JSON.stringify(updatedSavedDraft));
  assert.deepEqual(updatedSavedDraft.data.effects, {saved:true, applied:false});
  assert.equal(updatedSavedDraft.data.saveApplication.state, 'inactive');
  assert.deepEqual(await call(writer, 'profile_editor_save', updateArgs), updatedSavedDraft);
  const postUpdate = await call(reader, tool, {});
  assert.equal(postUpdate.data.editorId, metadata.editorId);
  assert.equal(postUpdate.data.editorRevision, updatedSavedDraft.data.editorRevision);
  assert.equal(postUpdate.data.dirty, false);
  assert.deepEqual(await runtime(), runtimeBeforeSave);
  const activation = await call(writer, 'profile_apply', mutation({
    id:postUpdate.data.profileId, expectedRevision:postUpdate.data.baseRevision, expectedActiveOwner:null,
  }));
  assert.equal(activation.ok, true, JSON.stringify(activation));
  const active = await runtime();
  assert.equal(active.owner.profileId, postUpdate.data.profileId);
  try {
    const changedActive = await change(writer, {edits:[{kind:'set_name',name:'Replaced mounted fixture active'}]}, postUpdate.data.editorRevision);
    assert.equal(changedActive.ok, true, JSON.stringify(changedActive));
    const appliedSave = await call(writer, 'profile_editor_save', mutation({sessionId, editorId:metadata.editorId,
      expectedEditorRevision:changedActive.data.editorRevision, expectedSavedRevision:postUpdate.data.baseRevision,
      expectedActiveOwner:active.owner, apply:'replace-own-active'}));
    assert.equal(appliedSave.ok, true, JSON.stringify(appliedSave));
    assert.deepEqual(appliedSave.data.effects, {saved:true, applied:true});
    assert.equal(appliedSave.data.saveApplication.state, 'applied');
    const replacedActive = await runtime();
    assert.equal(replacedActive.owner.profileId, active.owner.profileId);
    assert.equal(replacedActive.owner.profileRevision, appliedSave.data.baseRevision);
    assert.notEqual(replacedActive.owner.generation, active.owner.generation);
  } finally {
    const stopped = await call(writer, 'profile_stop', mutation({}));
    assert.equal(stopped.ok, true, JSON.stringify(stopped));
  }
  assert.ok((await call(writer, 'profiles_list', {})).data.profiles.some(row => row.name === 'Replaced mounted fixture active'));
  const releases = mutation({sessionId});
  assert.equal((await call(outsider, 'profile_editor_release', mutation({sessionId}))).ok, false);
  const released = await call(writer, 'profile_editor_release', releases);
  assert.equal(released.data.released, true);
  assert.deepEqual(await call(writer, 'profile_editor_release', releases), released);
  assert.equal((await read({})).ok, false);
  assert.equal(await title(), 'Replaced mounted fixture active');
  await page.evaluate(`document.querySelector('section.profiles-workspace button.header-back').click()`);
  await until(() => page.evaluate(`!!document.querySelector('section.profiles-workspace [aria-label="Saved profiles"]')`));
  assert.equal((await call(reader, tool, {})).ok, false);
  await page.evaluate(`document.querySelector('section.profiles-workspace button[aria-label="Edit Default"]').click()`);
  await until(() => page.evaluate(`!!document.querySelector('section.profiles-workspace [aria-label="Export saved profile"]')`));
  const saved = await call(reader, tool, {});
  assert.equal(saved.ok, true, JSON.stringify(saved));
  assert.equal(saved.data.dirty, false);
  assert.ok(saved.data.baseRevision >= 1);
  assert.notEqual(saved.data.editorId, metadata.editorId);
  const savedLease = await call(writer, 'profile_editor_attach', mutation({
    editorId:saved.data.editorId, expectedEditorRevision:saved.data.editorRevision,
  }));
  assert.equal(savedLease.ok, true, JSON.stringify(savedLease));
  const forbidden = await call(writer, 'profile_editor_change', mutation({
    sessionId:savedLease.data.sessionId, expectedEditorRevision:saved.data.editorRevision,
    edits:[{kind:'set_name',name:'Cannot rename Default'}],
  }));
  assert.equal(forbidden.ok, false, JSON.stringify(forbidden));
  await page.evaluate(`document.querySelector('section.profiles-workspace button.header-back').click()`);
  await until(() => page.evaluate(`!!document.querySelector('section.profiles-workspace [aria-label="Saved profiles"]')`));
  await page.evaluate(`document.querySelector('section.profiles-workspace button[aria-label="Edit Default"]').click()`);
  await until(() => page.evaluate(`!!document.querySelector('section.profiles-workspace [aria-label="Export saved profile"]')`));
  const reopened = await call(reader, tool, {});
  assert.equal(reopened.data.profileId, saved.data.profileId);
  assert.equal(reopened.data.baseRevision, saved.data.baseRevision);
  assert.notEqual(reopened.data.editorId, saved.data.editorId);
  assert.equal((await call(writer, 'profile_editor_read', {sessionId:savedLease.data.sessionId})).ok, false);
  await page.evaluate(`[...document.querySelectorAll('section.profiles-workspace .editor-save-actions button')]
    .find(button=>button.textContent.trim()==='Duplicate').click()`);
  await until(() => page.evaluate(`!!document.querySelector('input[aria-label="Profile name"]')`));
  const copy = await call(reader, tool, {});
  assert.equal(copy.ok, true, JSON.stringify(copy));
  assert.equal(copy.data.baseRevision, null);
  assert.equal(copy.data.dirty, true);
  assert.notEqual(copy.data.profileId, reopened.data.profileId);
  assert.notEqual(copy.data.editorId, reopened.data.editorId);
  await page.evaluate(`document.querySelector('input[aria-label="Profile name"]')
    .dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true}))`);
  await until(() => page.evaluate(`!document.querySelector('input[aria-label="Profile name"]')`));
  const discardTool = 'profile_editor_discard';
  assert.ok((await writer.listTools()).tools.some(item => item.name === discardTool),
    'MCP can discard the exact mounted Profiles draft');
  assert.ok(!(await reader.listTools()).tools.some(item => item.name === discardTool));
  const libraryBeforeDiscard = await call(writer, 'profiles_list', {});
  const runtimeBeforeDiscard = await runtime();
  const attachDiscard = async state => call(writer, 'profile_editor_attach', mutation({
    editorId:state.editorId, expectedEditorRevision:state.editorRevision,
  }));
  const discardArgs = (state, sessionId) => mutation({
    sessionId, expectedEditorRevision:state.editorRevision,
  });
  const decideDiscard = async (proposal, approved) => {
    assert.equal(proposal.data.state, 'awaiting-approval', JSON.stringify(proposal));
    await until(() => page.evaluate('window.__TAURI_INTERNALS__.invoke("mcp_approval_review")'),
      current => current?.proposalId === proposal.data.proposalId);
    const selector = `dialog.approval-review[open] button[value="${approved ? 'approve' : 'decline'}"]:not(:disabled)`;
    await until(() => page.evaluate(`!!document.querySelector(${JSON.stringify(selector)})`));
    assert.equal(await page.evaluate(`document.querySelector('#mcp-approval-title')?.textContent`), 'Approve discarding the profile draft?');
    await page.evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);
  };
  const discardReceipt = async args => until(() => call(writer, 'operation_status', {operationId:args.operationId}),
    current => !['awaiting-approval', 'executing'].includes(current?.data?.state));
  const dirtyState = await call(reader, tool, {});
  assert.equal(dirtyState.data.dirty, true);
  const dirtyLease = await attachDiscard(dirtyState.data);
  assert.equal(dirtyLease.ok, true, JSON.stringify(dirtyLease));
  const dirtyDiscardArgs = discardArgs(dirtyState.data, dirtyLease.data.sessionId);
  await assert.rejects(() => call(reader, discardTool, dirtyDiscardArgs), /does not permit changes/i);
  assert.equal((await call(outsider, discardTool, {...dirtyDiscardArgs, operationId:randomUUID()})).ok, false);
  assert.equal((await call(writer, discardTool, {...dirtyDiscardArgs,
    operationId:randomUUID(), expectedEditorRevision:dirtyState.data.editorRevision-1})).ok, false);
  const spoofed = await call(writer, discardTool, {...dirtyDiscardArgs, approvedDirty:true});
  assert.equal(spoofed.error.code, 'invalid_arguments', JSON.stringify(spoofed));
  const rejectedArgs = discardArgs(dirtyState.data, dirtyLease.data.sessionId);
  await decideDiscard(await call(writer, discardTool, rejectedArgs), false);
  assert.equal((await discardReceipt(rejectedArgs)).data.state, 'rejected');
  assert.equal((await call(reader, tool, {})).data.editorId, dirtyState.data.editorId);

  const staleReview = await call(writer, discardTool, dirtyDiscardArgs);
  const changedDraft = await call(writer, 'profile_editor_change', mutation({
    sessionId:dirtyLease.data.sessionId, expectedEditorRevision:dirtyState.data.editorRevision,
    edits:[{kind:'set_name',name:'Changed after discard review'}],
  }));
  assert.equal(changedDraft.ok, true, JSON.stringify(changedDraft));
  await decideDiscard(staleReview, true);
  assert.equal((await discardReceipt(dirtyDiscardArgs)).data.state, 'stale');
  assert.equal(await title(), 'Changed after discard review');

  const approvedArgs = discardArgs(changedDraft.data, dirtyLease.data.sessionId);
  await decideDiscard(await call(writer, discardTool, approvedArgs), true);
  const completedDiscard = await discardReceipt(approvedArgs);
  assert.equal(completedDiscard.data.state, 'completed', JSON.stringify(completedDiscard));
  const dirtyReceipt = completedDiscard.data.result;
  assert.equal(dirtyReceipt.data.discarded, true);
  assert.deepEqual(dirtyReceipt.data.effects, {saved:false, applied:false});
  assert.deepEqual(await call(writer, discardTool, approvedArgs), dirtyReceipt);
  assert.equal((await call(writer, 'profile_editor_read', {sessionId:dirtyLease.data.sessionId})).ok, false);
  assert.equal((await call(reader, tool, {})).ok, false);
  assert.deepEqual(await call(writer, 'profiles_list', {}), libraryBeforeDiscard);
  assert.deepEqual(await runtime(), runtimeBeforeDiscard);

  await page.evaluate(`document.querySelector('section.profiles-workspace button[aria-label="Edit Default"]').click()`);
  await until(() => page.evaluate(`!!document.querySelector('section.profiles-workspace [aria-label="Export saved profile"]')`));
  const cleanState = await call(reader, tool, {});
  assert.equal(cleanState.ok, true, JSON.stringify(cleanState));
  assert.equal(cleanState.data.dirty, false);
  const cleanLease = await attachDiscard(cleanState.data);
  assert.equal(cleanLease.ok, true, JSON.stringify(cleanLease));
  const cleanDiscardArgs = discardArgs(cleanState.data, cleanLease.data.sessionId);
  const cleanDiscard = await call(writer, discardTool, cleanDiscardArgs);
  assert.equal(cleanDiscard.ok, true, JSON.stringify(cleanDiscard));
  assert.equal(cleanDiscard.data.discarded, true);
  assert.deepEqual(cleanDiscard.data.effects, {saved:false, applied:false});
  assert.deepEqual(await call(writer, discardTool, cleanDiscardArgs), cleanDiscard);
  assert.equal(await page.evaluate('window.__TAURI_INTERNALS__.invoke("mcp_approval_review")'), null);
  assert.equal((await call(writer, 'profile_editor_read', {sessionId:cleanLease.data.sessionId})).ok, false);
  assert.equal((await call(reader, tool, {})).ok, false);
  assert.deepEqual(await call(writer, 'profiles_list', {}), libraryBeforeDiscard);
  assert.deepEqual(await runtime(), runtimeBeforeDiscard);

  await page.evaluate(`document.querySelector('section.profiles-workspace button[aria-label="Edit Default"]').click()`);
  await until(() => page.evaluate(`!!document.querySelector('section.profiles-workspace [aria-label="Export saved profile"]')`));
  await page.evaluate(`[...document.querySelectorAll('section.profiles-workspace .editor-save-actions button')]
    .find(button=>button.textContent.trim()==='Duplicate').click()`);
  await until(() => page.evaluate(`!!document.querySelector('input[aria-label="Profile name"]')`));
  await verifyMountedProfileOpen({page, writer, reader, outsider, call});
}
