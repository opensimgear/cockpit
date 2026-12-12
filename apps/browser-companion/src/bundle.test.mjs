import assert from 'node:assert/strict';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { build } from 'vite';

const configFile = fileURLToPath(new URL('../vite.config.ts', import.meta.url));
function buildBrowser(options = {}) {
  return build({
    configFile,
    configLoader: 'native',
    logLevel: 'silent',
    build: { write: false, ...options },
  });
}

test('the production browser and worker build without authoring modules', async () => {
  await buildBrowser();
});

test('the production build rejects a lazy authoring dependency reached through another module', async () => {
  const probe = {
    name: 'authoring-dependency-fixture',
    resolveId(id) {
      if (id === 'test:entry' || id === 'test:lazy') return id;
    },
    load(id) {
      if (id === 'test:entry') return "globalThis.loadEditor = () => import('test:lazy')";
      if (id === 'test:lazy') return "export { flightTemplate } from '@opensimgear/companion-designer'";
    },
  };
  await assert.rejects(
    buildBrowser({ rollupOptions: { input: 'test:entry', plugins: [probe] } }),
    /Browser companion must exclude authoring code: .*companion-designer/,
  );
});
