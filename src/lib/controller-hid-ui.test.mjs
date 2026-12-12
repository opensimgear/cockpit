import test from 'node:test';
import { readFile } from 'node:fs/promises';
import { compile } from 'svelte/compiler';

// Interaction tests run against these unmodified components in tests/ui/mounted/devices.mjs.
for (const name of [
  'ProfileDebugView',
  'DebugHidInspector',
  'hid-inspector/HidContract',
  'hid-inspector/HidMonitor',
  'hid-inspector/HidOperations',
]) {
  test(name + ' compiles for the client', async () => {
    const file = new URL('./' + name + '.svelte', import.meta.url);
    compile(await readFile(file, 'utf8'), { filename: file.pathname, generate: 'client' });
  });
}
