import { readFile } from 'node:fs/promises';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';
import {relative} from 'node:path';
import ts from 'typescript';
import {webcrypto} from 'node:crypto';

export function libModuleName(specifier, parent) {
  if (!specifier.startsWith('.')) return specifier;
  const root = fileURLToPath(new URL('.', import.meta.url));
  return './' + relative(root,fileURLToPath(new URL(specifier, parent))).replaceAll('\\', '/');
}

/** Load pure TS helpers with their real dependencies and source filenames so
 * Node's built-in coverage reports include the exercised production code. */
export async function loadModules(names, provided = new Map()) {
  const exportsByName = new Map(provided);
  async function load(name) {
    name=name.replace(/\.ts$/,'');
    if(exportsByName.has(name))return;
    if(name.endsWith('.json')){exportsByName.set(name,{default:JSON.parse(await readFile(new URL(name,import.meta.url),'utf8'))});return;}
    const url = new URL(`${name}.ts`, import.meta.url), filename = fileURLToPath(url);
    const exports = {};
    const code = ts.transpileModule(await readFile(filename, 'utf8'), { fileName: filename, compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, inlineSourceMap: true, inlineSources: true } }).outputText;
    // New pure helpers may add dependencies without every consumer fixture
    // needing to repeat their transitive import order.
    for(const match of code.matchAll(/require\(["'](\.{1,2}\/[^"']+)["']\)/g))await load(libModuleName(match[1],url));
    vm.runInNewContext(code, { exports, TextEncoder, TextDecoder, AbortController, structuredClone, crypto:webcrypto, require(name) {
      const key=libModuleName(name,url).replace(/\.ts$/,'');
      if (!exportsByName.has(key)) throw new Error(`Load dependency ${name} before its consumer.`);
      return exportsByName.get(key);
    } }, { filename });
    exportsByName.set(name, exports);
  }
  for (const name of names) await load(name);
  return exportsByName;
}
