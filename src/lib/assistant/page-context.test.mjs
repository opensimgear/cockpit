import assert from 'node:assert/strict';
import test from 'node:test';
import { loadModules } from '../test-module-loader.mjs';

const { assistantPageContext } = (await loadModules(['./assistant/page-context'])).get('./assistant/page-context');
const plain = value => JSON.parse(JSON.stringify(value));

test('page context follows current route identities and settings section', () => {
  for (const [route, options, expected] of [
    [{ view: 'overview' }, {}, { view: 'overview', label: 'Overview' }],
    [{ view: 'profiles', profileId: 'profile-id' }, { entityName: 'Flight controls' },
      { view: 'profiles', label: 'Profiles · Flight controls', entityKind: 'profile', entityId: 'profile-id' }],
    [{ view: 'games', gameId: 'dcs', settingsKey: 'private-return-key' }, { entityName: 'DCS World' },
      { view: 'games', label: 'Games · DCS World', entityKind: 'game', entityId: 'dcs' }],
    [{ view: 'devices', componentId: 'controller:wheel' }, { entityName: 'Wheel' },
      { view: 'devices', label: 'Devices · Wheel', entityKind: 'component', entityId: 'controller:wheel' }],
    [{ view: 'device', deviceId: 'gateway/module' }, {},
      { view: 'device', label: 'Device', entityKind: 'device', entityId: 'gateway/module' }],
    [{ view: 'companions', companion: { kind: 'panel', id: 'panel-id' } }, {},
      { view: 'companions', label: 'Companions · Panel', entityKind: 'panel', entityId: 'panel-id' }],
    [{ view: 'preferences' }, { settingsSection: 'ai' }, { view: 'preferences', label: 'Settings · AI integration' }],
  ]) assert.deepEqual(plain(assistantPageContext(route, options)), expected);
});

test('page context selects only navigation fields and preserves exact bounded identities', () => {
  const context = assistantPageContext({ view: 'profiles', profileId: 'profile-id', draft: 'private draft', settingsKey: 'private key' }, {
    entityName: '\n' + 'é'.repeat(200), credentials: 'private token',
  });
  assert.equal(new TextEncoder().encode(context.label).length <= 256, true);
  assert.equal(/[\u0000-\u001f]/.test(context.label), false);
  assert.equal(JSON.stringify(context).includes('private'), false);
  for (const invalid of ['x'.repeat(513), 'profile\nother']) {
    const result = assistantPageContext({ view: 'profiles', profileId: invalid });
    assert.equal(result.entityId, undefined);
    assert.equal(result.entityKind, undefined);
  }
});
