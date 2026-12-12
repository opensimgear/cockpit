import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { flightTemplate, publishDocument } from '@opensimgear/companion-designer';
import { cacheKey, createPublicationCache, isCompiled, verifyPublishedPayload } from './companion-cache.ts';
import { createFeedbackView } from './feedback-state.ts';
import { panelFeedbackEvents } from '@opensimgear/widget-runtime/panel';

const transfer = JSON.parse(await readFile(new URL('../../../../scripts/fixtures/compiled-flight-publication.json', import.meta.url), 'utf8'));
const previous = JSON.parse(await readFile(new URL('../../../../crates/companion-service/tests/fixtures/c1-flight-publication.json', import.meta.url), 'utf8'));
const delivery = () => ({ ...structuredClone(transfer), document: JSON.parse(transfer.canonicalDocument) });
const owner = { hostId: 'host-a', instanceId: 'panel-a', name: 'Aircraft' };
const key = cacheKey(owner);
const memory = (value = null) => ({
  value, async read() { return this.value; }, async write(next) { this.value = next; },
});

test('native v4 delivery validates canonical bytes, both identities and every asset before display', async () => {
  const publication = await verifyPublishedPayload(delivery());
  assert.ok(isCompiled(publication));
  assert.equal(publication.publicationHash, transfer.publicationHash);
  assert.deepEqual(publication.assets, transfer.assets);
  for (const change of [
    input => { input.document.ui.title = 'Different title'; },
    input => { input.canonicalDocument += ' '; },
    input => { input.publicationHash = 'sha256:' + '0'.repeat(64); },
    input => { delete input.capabilityFingerprint; },
    input => { input.capabilityFingerprint = 'sha256:' + '0'.repeat(64); },
    input => { input.assets[0].base64 = 'AAAA'; },
    input => { input.assets.length = 0; },
    input => { input.assets[0].token = 'private'; },
  ]) {
    const input = delivery();
    change(input);
    await assert.rejects(verifyPublishedPayload(input));
  }
});

test('legacy native transfers may omit the fingerprint, yet a conflicting digest is rejected', async () => {
  const native = { ...previous, document: JSON.parse(previous.canonicalDocument) };
  assert.equal(isCompiled(await verifyPublishedPayload(native)), false);
  const omitted = await verifyPublishedPayload({ ...native, capabilityFingerprint: null });
  assert.equal(omitted.capabilityFingerprint, previous.capabilityFingerprint);
  await assert.rejects(verifyPublishedPayload({ ...native, capabilityFingerprint: 'bad' }), /fingerprint/);
});

test('compiled and legacy panels coexist offline, revalidate on cold open and never retain authority', async () => {
  const store = memory(), cache = createPublicationCache(store);
  const legacy = await publishDocument(flightTemplate, []);
  await cache.save({ ...owner, instanceId: 'legacy' }, legacy);
  const publication = await verifyPublishedPayload({ ...delivery(), session: 'secret', feedbackRevision: 7 });
  const saved = await cache.save(owner, publication);
  assert.equal(saved.title, publication.document.ui.title);
  assert.doesNotMatch(store.value, /secret|feedbackRevision|canonicalDocument/);
  const reopened = createPublicationCache(store);
  assert.equal(await reopened.selected(), key);
  assert.equal((await reopened.list()).length, 2);
  assert.deepEqual((await reopened.open(key)).publication, publication);
  const valid = store.value;
  for (const change of [
    p => { p.document.ui.title = 'tampered'; },
    p => { p.assets[0].base64 = 'AAAA'; },
    p => { p.capabilityFingerprint = legacy.capabilityFingerprint; },
    p => { p.token = 'secret'; },
  ]) {
    const library = JSON.parse(valid);
    const corrupt = library.entries[0].publication;
    change(corrupt);
    await assert.rejects(createPublicationCache(memory(JSON.stringify(library))).open(key));
    await assert.rejects(cache.save(owner, corrupt));
    assert.equal(store.value, valid);
  }
  await cache.save(owner, legacy);
  assert.equal(isCompiled((await createPublicationCache(store).open(key)).publication), false);
});

test('compiled feedback uses v4 channel bindings and remains independently revision fenced', async () => {
  const panel = await verifyPublishedPayload(delivery());
  const identity = { epoch: 5, sessionId: 'sid', generation: '7', instanceId: 'panel-a', publicationHash: panel.publicationHash };
  const sample = {
    channelId: 'flight-channel-0', outputId: 'flight-output-0', status: 'fresh',
    value: true, sourceKind: 'simulator', sourceAgeMs: 30, provenance: 'game-confirmed', unit: 'state',
  };
  const view = createFeedbackView();
  const accept = (revision, value) => view.accept(identity, identity, revision, [value], panel.document.ui, 100);
  assert.equal(accept(1, sample).accepted, true);
  const events = panelFeedbackEvents(panel, 'probe', view.snapshot());
  const signals = events.flatMap(event => Object.values(event.feedback));
  assert.ok(signals.some(signal => signal.value === true && signal.provenance === 'game-confirmed'));
  assert.equal(accept(2, { ...sample, outputId: 'flight-output-1' }).accepted, false);
  assert.equal(accept(2, { ...sample, value: 'yes' }).accepted, false);
  view.reset();
  assert.equal(accept(1, sample).accepted, false);
  assert.deepEqual(view.snapshot(), {});
});
