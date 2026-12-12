import { defineConfig, normalizePath, type Plugin } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { fileURLToPath } from 'node:url';

// Inspect the modules contributing to each output chunk, including lazy chunks.
// A re-export or indirect import must not pull the editor into the player.
function publishedPanelsOnly(): Plugin {
  const authoring = /\/(?:packages|@opensimgear)\/(?:widget-compiler\/|companion-designer\/|companion-ui\/src\/(?:widget-presentation\.ts|WidgetView\.svelte|PanelCanvas\.svelte)(?:\?|$))/;
  return {
    name: 'browser-companion-published-panels-only',
    apply: 'build',
    generateBundle(_, bundle) {
      for (const chunk of Object.values(bundle)) {
        if (chunk.type !== 'chunk') continue;
        for (const [id, module] of Object.entries(chunk.modules)) {
          if (module.renderedLength > 0 && authoring.test(normalizePath(id))) {
            this.error(`Browser companion must exclude authoring code: ${id} in ${chunk.fileName}`);
          }
        }
      }
    },
  };
}

export default defineConfig({
  root: fileURLToPath(new URL('.', import.meta.url)),
  plugins: [svelte(), publishedPanelsOnly()],
  worker: { plugins: () => [publishedPanelsOnly()] },
  build: { outDir: 'dist', emptyOutDir: true },
});
