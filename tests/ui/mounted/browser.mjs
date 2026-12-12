import assert from 'node:assert/strict';
import { mkdir, mkdtemp, rm } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { after, before } from 'node:test';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { createServer } from 'vite';

const require = createRequire(import.meta.url);
const playwright = process.env.OSG_PLAYWRIGHT_MODULE || 'playwright';
const { chromium } = require(playwright);
export const { expect } = require(playwright + '/test');
let server, browser, cacheDir;

before(async () => {
  await mkdir('.research', { recursive: true });
  cacheDir = await mkdtemp('.research/mounted-');
  server = await createServer({
    configFile: false,
    cacheDir,
    plugins: [svelte()],
    server: { host: '127.0.0.1', port: 0, watch: null, hmr: false },
    logLevel: 'error',
  });
  await server.listen();
  browser = await chromium.launch({
    channel: process.env.OSG_BROWSER_CHANNEL || 'chrome',
    headless: true,
  });
});

after(async () => {
  await browser?.close();
  await server?.close();
  if (cacheDir) await rm(cacheDir, { recursive: true, force: true });
});

export async function componentPage(t) {
  const page = await browser.newPage({ viewport: { width: 1440, height: 1000 } });
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  page.setDefaultTimeout(5000);
  t.after(async () => {
    await page.close();
    assert.deepEqual(errors, [], 'Unexpected exceptions from mounted component');
  });
  await page.goto(new URL('/tests/ui/mounted/fixture.html', server.resolvedUrls.local[0]).href);
  return page;
}

export async function render(page, component, props, callbacks = []) {
  await page.evaluate(async options => {
    const { render } = await import('/tests/ui/mounted/fixture.js');
    await render(options);
  }, { component, props, callbacks });
}

export function emitted(page) {
  return page.evaluate(async () => (await import('/tests/ui/mounted/fixture.js')).events);
}
