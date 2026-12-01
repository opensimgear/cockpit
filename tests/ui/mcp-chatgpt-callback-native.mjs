import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import test from 'node:test';
import { nativePage, until } from '../../scripts/reactive/cdp.mjs';

const code = 'cockpit-synthetic-authorization-code';

test('dev Cockpit accepts only the matching ChatGPT loopback attempt', {
  skip: process.env.OSG_DEV_CHATGPT_AUTH_FIXTURE !== '1', timeout: 30000,
}, async () => {
  const page = await nativePage();
  const stop = requestId => page.evaluate(`window.__TAURI_INTERNALS__.invoke(
    'mcp_chatgpt_callback_fixture_stop', {requestId:${JSON.stringify(requestId)}})`);
  const start = async () => {
    const requestId = randomUUID();
    await page.evaluate(`(async () => {
      const {Channel} = await import('/node_modules/@tauri-apps/api/core.js');
      window.__chatgptFixtureReady = null;
      window.__chatgptFixtureOutcome = null;
      const onReady = new Channel(value => { window.__chatgptFixtureReady = value; });
      window.__chatgptFixtureResult = window.__TAURI_INTERNALS__.invoke(
        'mcp_chatgpt_callback_fixture', {requestId:${JSON.stringify(requestId)}, onReady})
        .then(value => window.__chatgptFixtureOutcome = value,
          error => window.__chatgptFixtureOutcome = {error:String(error)});
    })()`);
    const ready = await until(() => page.evaluate('window.__chatgptFixtureReady ?? window.__chatgptFixtureOutcome'));
    assert.ok(ready.callbackUri, JSON.stringify(ready));
    const authorization = new URL(ready.authorizationUri);
    const callback = new URL(ready.callbackUri);
    const state = authorization.searchParams.get('state');
    assert.equal(authorization.origin, 'https://auth.openai.com');
    assert.equal(authorization.pathname, '/api/accounts/authorize');
    assert.equal(authorization.searchParams.get('redirect_uri'), callback.href);
    assert.equal(callback.hostname, '127.0.0.1');
    assert.equal(callback.pathname, '/auth/callback');
    assert.equal(authorization.searchParams.get('code_challenge_method'), 'S256');
    assert.match(authorization.searchParams.get('code_challenge'), /^[A-Za-z0-9_-]{43}$/);
    const host = authorization.searchParams.get('ext_agent_host_id');
    assert.match(host, /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
    if (process.env.OSG_DEV_CHATGPT_EXPECT_HOST_ID) {
      assert.equal(host, process.env.OSG_DEV_CHATGPT_EXPECT_HOST_ID);
    }
    assert.match(state, /^[A-Za-z0-9_-]{43}$/);
    assert.notEqual(state, authorization.searchParams.get('nonce'));
    assert.equal(authorization.searchParams.has('code_verifier'), false);
    const reply = (fields = {code}, expectedState = state) => {
      const url = new URL(callback);
      url.search = new URLSearchParams({state:expectedState, ...fields});
      return fetch(url);
    };
    const result = () => page.evaluate('window.__chatgptFixtureResult');
    assert.equal(typeof ready.storedSession, 'boolean');
    assert.equal(typeof ready.storedAccount, 'boolean');
    assert.equal(typeof ready.revocationUnconfirmed, 'boolean');
    return {requestId, callback, state, host, storedSession:ready.storedSession,
      storedAccount:ready.storedAccount, revocationUnconfirmed:ready.revocationUnconfirmed, reply, result};
  };
  try {
    await until(() => page.evaluate("!!document.querySelector('.cockpit') && typeof window.__TAURI_INTERNALS__?.invoke === 'function'"));
    const active = await start();
    if (process.env.OSG_DEV_CHATGPT_EXPECT_HOST_ID) assert.equal(active.storedSession, true);
    assert.equal((await active.reply({code}, 'wrong-state')).status, 400);
    assert.equal((await active.reply({code, client_id:'oaiapp_other'})).status, 400);
    assert.equal(await stop(randomUUID()), false);
    const successful = await active.reply();
    assert.equal(successful.status, 200);
    assert.equal(successful.headers.get('cache-control'), 'no-store');
    assert.doesNotMatch(await successful.text(), /cockpit-synthetic-authorization-code/);
    assert.deepEqual(await active.result(), {state:'session-refreshed'});
    await assert.rejects(() => fetch(active.callback));

    const wrongIdentity = await start();
    assert.equal(wrongIdentity.storedSession, true);
    assert.equal((await wrongIdentity.reply({code:'cockpit-synthetic-wrong-nonce'})).status, 200);
    assert.deepEqual(await wrongIdentity.result(), {error:'ChatGPT returned an invalid sign-in identity.'});

    const missingConsent = await start();
    assert.equal((await missingConsent.reply({
      code:'cockpit-synthetic-missing-plan-scope', scope:'resource.invoke chatgpt.tokens.use.direct',
    })).status, 200);
    assert.deepEqual(await missingConsent.result(), {error:'ChatGPT did not grant plan access. Reconnect and approve plan access.'});

    const cancelled = await start();
    assert.notEqual(cancelled.state, active.state);
    assert.equal(cancelled.host, active.host);
    assert.equal(await stop(cancelled.requestId), true);
    assert.deepEqual(await cancelled.result(), {state:'cancelled'});
    await assert.rejects(() => cancelled.reply());

    const denied = await start();
    assert.equal(denied.host, active.host);
    assert.equal((await denied.reply({error:'access_denied'})).status, 200);
    assert.deepEqual(await denied.result(), {state:'denied'});

    for (const [scenario, state, unconfirmed] of [
      ['cockpit-synthetic-confirmed-sign-out', 'signed-out', false],
      ['cockpit-synthetic-unconfirmed-sign-out', 'signed-out-unconfirmed', true],
    ]) {
      const ending = await start();
      assert.equal((await ending.reply({code:scenario})).status, 200);
      assert.deepEqual(await ending.result(), {state});

      const reconnect = await start();
      assert.equal(reconnect.host, active.host);
      assert.equal(reconnect.storedAccount, true);
      assert.equal(reconnect.storedSession, false);
      assert.equal(reconnect.revocationUnconfirmed, unconfirmed);
      assert.equal((await reconnect.reply()).status, 200);
      assert.deepEqual(await reconnect.result(), {state:'session-refreshed'});
    }
  } finally {
    page.close();
  }
});
