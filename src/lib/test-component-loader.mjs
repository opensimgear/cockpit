import { readFile } from 'node:fs/promises';
import vm from 'node:vm';
import ts from 'typescript';
import { compile } from 'svelte/compiler';
import * as server from 'svelte/internal/server';
import * as svelte from 'svelte';
import { libModuleName } from './test-module-loader.mjs';

/** Render UI primitives with their real children and no application services. */
export async function loadComponent(name, modules = new Map(), parent = import.meta.url) {
  const file = new URL(name, parent);
  const { js } = compile(await readFile(file, 'utf8'), { filename: file.pathname, generate: 'server' });
  const dependencies = new Map([['svelte/internal/server', server], ['svelte', svelte]]);
  for (const [, child] of js.code.matchAll(/from\s+['"]([^'"]+\.svelte)['"]/g)) {
    dependencies.set(child, { default: await loadComponent(child, modules, file) });
  }
  const exports = {};
  const code = ts.transpileModule(js.code, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  vm.runInNewContext(code, { exports, TextEncoder, require(specifier) {
    if (dependencies.has(specifier)) return dependencies.get(specifier);
    const key = libModuleName(specifier, file);
    if (!modules.has(key)) throw Error(`Unexpected component import: ${specifier}`);
    return modules.get(key);
  } }, { filename: file.pathname });
  return exports.default;
}

/** Compare rendered markup without coupling tests to Svelte's SSR boundaries. */
export function withoutHydrationMarkers(html) {
  return html.replace(/<!--[\s\S]*?-->/g, '');
}
