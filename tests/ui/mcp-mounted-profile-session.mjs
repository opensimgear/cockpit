import assert from 'node:assert/strict';
import {createHash, randomUUID} from 'node:crypto';
import {until} from '../../scripts/reactive/cdp.mjs';

export async function verifyMountedProfileSession({page, writer, reader, outsider, call, title}) {
  const tool = 'profile_editor_status';
  const readCatalogue = (await reader.listTools()).tools;
  assert.ok(readCatalogue.some(item => item.name === tool), 'MCP can observe the open Profiles editor');
  assert.ok(!readCatalogue.some(item => item.name === 'profile_editor_attach'));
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
  const releases = mutation({sessionId});
  assert.equal((await call(outsider, 'profile_editor_release', mutation({sessionId}))).ok, false);
  const released = await call(writer, 'profile_editor_release', releases);
  assert.equal(released.data.released, true);
  assert.deepEqual(await call(writer, 'profile_editor_release', releases), released);
  assert.equal((await read({})).ok, false);
  assert.equal(await title(), 'Updated mounted fixture');
  await page.evaluate(`document.querySelector('section.profiles-workspace .editor-save-actions .destructive-button').click()`);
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
}
