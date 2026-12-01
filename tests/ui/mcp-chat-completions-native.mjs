import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { once } from 'node:events';
import { createServer } from 'node:http';
import test from 'node:test';
import { nativePage, until } from '../../scripts/reactive/cdp.mjs';

const tool = 'cockpit_connection_check';
const panel = '.api-connection';
const model = 'fixture-chat-model';

test('running Cockpit tests an API connection using a transient key and a fragmented tool call', {
  skip: process.env.OSG_MCP_CHAT_COMPLETIONS !== '1', timeout: 60000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE, 'Use an isolated native database.');
  const fixtureKey = `loopback-fixture-${randomUUID()}`;
  let page, received, fixtureError, attempts = 0;
  const fixture = createServer(async (request, response) => {
    try {
      assert.equal(request.method, 'POST');
      assert.equal(request.url, '/v1/chat/completions');
      assert.equal(request.headers.authorization, `Bearer ${fixtureKey}`);
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      const modelInput = Buffer.concat(chunks).toString();
      assert.ok(!modelInput.includes(fixtureKey));
      const body = JSON.parse(modelInput);
      assert.equal(body.model, model);
      assert.equal(body.stream, true);
      assert.equal(body.tools[0].function.name, tool);
      assert.equal(body.tool_choice.function.name, tool);
      if (++attempts === 1) {
        received = response;
      } else {
        response.writeHead(401, { 'Content-Type': 'application/json' });
        response.end(JSON.stringify({ error: `sensitive fixture error ${fixtureKey}` }));
      }
    } catch (error) {
      fixtureError = error;
      response.destroy();
    }
  });
  fixture.listen(0, '127.0.0.1');
  try {
    await once(fixture, 'listening');
    page = await nativePage();
    await until(() => page.evaluate(`(() => {
      const settings = [...document.querySelectorAll('.sidebar-bottom button')]
        .find(button => (button.title || button.textContent.trim()) === 'Settings');
      if (!settings) return false;
      settings.click();
      return true;
    })()`));
    await until(() => page.evaluate("document.querySelector('#settings-tab-ai')?.click(); Boolean(document.querySelector('#api-connection-key'))"));
    const fill = (selector, value) => page.evaluate(`(() => {
      const input = document.querySelector(${JSON.stringify(selector)});
      input.value = ${JSON.stringify(value)};
      input.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    const endpoint = `http://127.0.0.1:${fixture.address().port}/v1`;
    const submit = async () => {
      await fill('#api-connection-key', fixtureKey);
      await until(() => page.evaluate(`(() => {
        const button = document.querySelector('${panel} button[type=submit]');
        if (button.disabled) return false;
        button.click();
        return true;
      })()`));
    };
    await fill('#api-connection-endpoint', endpoint);
    await fill('#api-connection-model', model);
    await submit();
    await until(() => {
      if (fixtureError) throw fixtureError;
      return Boolean(received);
    });
    assert.equal(await page.evaluate("document.querySelector('#api-connection-key').value"), '');
    const send = (delta, finish_reason = null) => received.write(`data: ${JSON.stringify({ choices: [{ index: 0, delta, finish_reason }] })}\r\n\r\n`);
    received.writeHead(200, { 'Content-Type': 'text/event-stream; charset=utf-8' });
    send({ role: 'assistant', tool_calls: [{ index: 0, id: 'call_probe', type: 'function', function: { name: tool, arguments: '{' } }] });
    send({ tool_calls: [{ index: 0, function: { arguments: '}' } }] });
    send({}, 'tool_calls');
    received.end('data: [DONE]\r\n\r\n');
    await until(() => page.evaluate(`document.querySelector('${panel} [role=status]')?.textContent.includes('supports streaming')`));
    await submit();
    const alert = await until(() => page.evaluate(`document.querySelector('${panel} [role=alert]')?.textContent`));
    assert.match(alert, /API key|connection/i);
    assert.ok(!alert.includes(fixtureKey));
    assert.equal(await page.evaluate("document.querySelector('#api-connection-key').value"), '');
    assert.equal(attempts, 2);
    assert.ifError(fixtureError);
  } finally {
    received?.end();
    fixture.closeAllConnections();
    await new Promise(resolve => fixture.close(resolve));
    page?.close();
  }
});
