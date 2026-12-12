import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {until} from '../../scripts/reactive/cdp.mjs';
import {verifyMountedActiveSave} from './mcp-mounted-active-save.mjs';

async function closeNew(page) {
  await page.evaluate(`document.querySelector('section.profiles-workspace .editor-save-actions .destructive-button').click()`);
  await until(() => page.evaluate(`!!document.querySelector('section.profiles-workspace [aria-label="Saved profiles"]')`));
}

export async function verifyFirstProfileOpen({page, writer, call}) {
  await until(() => page.evaluate(`!!document.querySelector('nav[aria-label="Main navigation"] button[title="Profiles"]')`));
  assert.equal(await page.evaluate(`!!document.querySelector('section.profiles-workspace')`), false);
  const opened = await call(writer, 'profile_editor_begin', {
    operationId:randomUUID(), binding:'visible-editor', source:{kind:'blank',name:'First mounted draft'}, expectedEditor:null,
  });
  assert.equal(opened.ok, true, JSON.stringify(opened));
  assert.equal(opened.data.baseRevision, null);
  assert.equal(await page.evaluate(`document.querySelector('section.profiles-workspace button[aria-label="Edit profile name"] span')?.textContent`), 'First mounted draft');
  await closeNew(page);
}

export async function verifyMountedProfileOpen({page, writer, reader, outsider, call}) {
  const tool = 'profile_editor_begin';
  const args = (source, expectedEditor = null) => ({
    operationId:randomUUID(), binding:'visible-editor', source, expectedEditor,
  });
  const seen = state => ({editorId:state.editorId, editorRevision:state.editorRevision});
  const status = () => call(reader, 'profile_editor_status', {});
  const begin = (client, fields) => call(client, tool, fields);
  const before = await call(writer, 'profiles_list', {});
  const saved = before.data.profiles.find(row => row.isDefault || row.name === 'Default');
  assert.ok(saved);
  const defaultSource = (kind = 'saved', expectedRevision = saved.revision) =>
    ({kind, profileId:saved.id, expectedRevision});
  const blank = {kind:'blank', name:'Draft opened over MCP'};
  const localDraft = await status();
  assert.equal(localDraft.data.dirty, true);
  const blocked = await begin(writer, args(blank, seen(localDraft.data)));
  assert.equal(blocked.ok, false, JSON.stringify(blocked));
  assert.match(JSON.stringify(blocked), /unsaved|busy/i);
  assert.equal((await status()).data.editorId, localDraft.data.editorId);
  await closeNew(page);
  await page.evaluate(`document.querySelector('nav[aria-label="Main navigation"] button[title="Overview"]').click()`);
  const blankArgs = args(blank);
  await assert.rejects(() => begin(reader, blankArgs), /does not permit changes/i);
  const opened = await begin(writer, blankArgs);
  assert.equal(opened.ok, true, JSON.stringify(opened));
  assert.equal(opened.data.baseRevision, null);
  assert.equal(opened.data.dirty, true);
  assert.deepEqual(opened.data.effects, {saved:false, applied:false});
  assert.deepEqual(await begin(writer, blankArgs), opened);
  const openedDraft = await call(writer, 'profile_editor_read', {sessionId:opened.data.sessionId});
  assert.equal(openedDraft.ok, true, JSON.stringify(openedDraft));
  const decoded = row => JSON.parse(Buffer.from(row.data.base64, 'base64').toString('utf8'));
  assert.equal(decoded(openedDraft).document.name, blank.name);
  assert.deepEqual(decoded(openedDraft).assignments, []);
  const edited = await call(writer, 'profile_editor_change', {
    operationId:randomUUID(), sessionId:opened.data.sessionId, expectedEditorRevision:openedDraft.data.editorRevision,
    edits:[{kind:'set_name',name:'Draft edited immediately after opening'}],
  });
  assert.equal(edited.ok, true, JSON.stringify(edited));
  await closeNew(page);
  assert.equal((await begin(writer, args(defaultSource('saved', saved.revision+1)))).ok, false);
  assert.equal((await status()).ok, false);
  const openedSaved = await begin(writer, args(defaultSource()));
  assert.equal(openedSaved.ok, true, JSON.stringify(openedSaved));
  assert.equal(openedSaved.data.baseRevision, saved.revision);
  assert.equal(openedSaved.data.dirty, false);
  assert.equal(openedSaved.data.profileId, saved.id);
  const staleEditor = {...seen(openedSaved.data), editorRevision:openedSaved.data.editorRevision+1};
  assert.equal((await begin(writer, args(defaultSource('copy'), staleEditor))).ok, false);
  assert.equal((await begin(outsider, args(defaultSource('copy'), seen(openedSaved.data)))).ok, false);
  await page.evaluate(`[...document.querySelectorAll('button.sidebar-link')].find(button=>button.textContent.trim()==='Settings').click()`);
  await until(() => page.evaluate(`!!document.querySelector('button.sidebar-link.current')`));
  assert.equal((await status()).ok, false);
  const hidden = await begin(outsider, args(blank));
  assert.equal(hidden.ok, false, JSON.stringify(hidden));
  assert.match(JSON.stringify(hidden), /different MCP client/i);
  await page.evaluate(`document.querySelector('nav[aria-label="Main navigation"] button[title="Profiles"]').click()`);
  await until(status, row => row.ok && row.data.editorId === openedSaved.data.editorId);
  const copied = await begin(writer, args(defaultSource('copy'), seen(openedSaved.data)));
  assert.equal(copied.ok, true, JSON.stringify(copied));
  assert.equal(copied.data.baseRevision, null);
  assert.notEqual(copied.data.profileId, saved.id);
  assert.notEqual(copied.data.editorId, openedSaved.data.editorId);
  const copyDraft = await call(writer, 'profile_editor_read', {sessionId:copied.data.sessionId});
  assert.equal(copyDraft.ok, true, JSON.stringify(copyDraft));
  assert.match(decoded(copyDraft).document.name, /Default.*copy/i);
  assert.deepEqual(decoded(copyDraft).assignments, []);
  assert.equal(copyDraft.data.busy, false);
  assert.equal((await call(writer, 'profile_editor_read', {sessionId:openedSaved.data.sessionId})).ok, false);
  assert.deepEqual(await call(writer, 'profiles_list', {}), before);
  const sourceBefore = await call(reader, 'profile_get', {id:saved.id});
  assert.equal(sourceBefore.ok, true, JSON.stringify(sourceBefore));
  const profileStatus = await call(reader, 'profile_status', {});
  assert.equal(profileStatus.ok, true, JSON.stringify(profileStatus));
  const savedCopy = await call(writer, 'profile_editor_save', {
    operationId:randomUUID(), sessionId:copied.data.sessionId, editorId:copied.data.editorId,
    expectedEditorRevision:copyDraft.data.editorRevision, expectedSavedRevision:null,
    expectedActiveOwner:profileStatus.data.profileSession.owner, apply:'save-only',
  });
  assert.equal(savedCopy.ok, true, JSON.stringify(savedCopy));
  assert.deepEqual(savedCopy.data.effects, {saved:true, applied:false});
  const copy = await call(reader, 'profile_get', {id:copied.data.profileId});
  assert.equal(copy.ok, true, JSON.stringify(copy));
  assert.deepEqual(copy.data.document, {...decoded(copyDraft).document, revision:savedCopy.data.baseRevision});
  assert.deepEqual(await call(reader, 'profile_get', {id:saved.id}), sourceBefore);
  const closedCopy = await call(writer, 'profile_editor_discard', {
    operationId:randomUUID(), sessionId:copied.data.sessionId, expectedEditorRevision:savedCopy.data.editorRevision,
  });
  assert.equal(closedCopy.ok, true, JSON.stringify(closedCopy));
  assert.equal(closedCopy.data.discarded, true);
  await verifyMountedActiveSave({writer, reader, call, id:copy.data.document.id, revision:copy.data.document.revision});
  const workspace = await call(writer, 'designer_workspace_read', {});
  const panel = await call(writer, 'designer_editor_open', {
    operationId:randomUUID(), kind:'panel', source:{kind:'blank'},
    expectedWorkspaceRevision:workspace.data.revision, expectedLibraryRevision:workspace.data.libraryRevision,
  });
  assert.equal(panel.ok, true, JSON.stringify(panel));
  assert.equal(panel.data.dirty, true);
  const guarded = await begin(writer, args(blank));
  assert.equal(guarded.ok, false, JSON.stringify(guarded));
  assert.match(JSON.stringify(guarded), /companion.*(unsaved|busy)|unsaved.*companion/i);
  const retained = await call(writer, 'designer_editor_status', {});
  assert.equal(retained.data.editorId, panel.data.editorId);
}
