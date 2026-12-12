import test from 'node:test';
import assert from 'node:assert/strict';
import { approveHistoryVisit, canonicalView } from './navigation.ts';

test('legacy device sections lead to the same inventory while device detail stays separate', () => {
  for (const section of ['topology', 'gateways', 'devices']) assert.equal(canonicalView(section), 'devices');
  for (const section of ['device', 'games', 'debug', 'preferences']) assert.equal(canonicalView(section), section);
});

const profile = { view: 'profiles', profileId: 'draft' };
const settings = { view: 'games', gameId: 'dcs', settingsKey: 'visit' };

test('returning to the same editor or its linked settings does not ask to discard the draft', async () => {
  const editor = { getNavigation: () => 'draft', requestNavigation: () => assert.fail('Unexpected discard prompt') };
  assert.equal(await approveHistoryVisit('profiles', settings, profile, editor), true);
  assert.equal(await approveHistoryVisit('profiles', profile, undefined, editor), true);
});

test('a different profile or another editor’s settings can be cancelled', async () => {
  const editor = { getNavigation: () => 'draft', requestNavigation: (_, cancel) => cancel() };
  const other = { ...profile, profileId: 'saved' };
  assert.equal(await approveHistoryVisit('profiles', settings, other, editor), false);
  assert.equal(await approveHistoryVisit('profiles', other, undefined, editor), false);
  assert.equal(await approveHistoryVisit('profiles', settings, undefined, editor), false);
});

test('deferred profile decisions preserve the special settings visit and respect cancellation', async () => {
  const pending = [];
  const editor = {
    getNavigation: () => 'draft',
    requestNavigation: (leave, cancel, preferences) => pending.push({ leave, cancel, preferences }),
  };
  const toPreferences = approveHistoryVisit('profiles', { view: 'preferences' }, undefined, editor);
  assert.equal(pending[0].preferences, true);
  pending[0].leave();
  assert.equal(await toPreferences, true);
  const toDebug = approveHistoryVisit('profiles', { view: 'debug' }, undefined, editor);
  assert.equal(pending[1].preferences, false);
  pending[1].cancel();
  assert.equal(await toDebug, false);
});

test('companion history follows the editor decision while unrelated pages can leave immediately', async () => {
  const visit = editor => approveHistoryVisit('companions', profile, undefined, undefined, editor);
  assert.equal(await visit({ requestNavigation: leave => leave() }), true);
  assert.equal(await visit({ requestNavigation: (_, cancel) => cancel() }), false);
  assert.equal(await visit(undefined), true);
  assert.equal(await approveHistoryVisit('overview', profile), true);
  assert.equal(await approveHistoryVisit('profiles', settings), true);
});
