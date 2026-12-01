import test from 'node:test';
import assert from 'node:assert/strict';
import { runDesignerCompilerWorker, runDesignerTryWorker } from './worker.ts';
import { compileWidget } from '../../../packages/widget-compiler/src/compiler.ts';
import { createToggleSource } from '../../../packages/widget-compiler/src/seeds.ts';
import { canonicalWidget } from '../../../packages/widget-runtime/src/artifact.ts';
import { compilePanelDraft, newCompiledDraft } from '../compiled-companion-library.ts';

test('worker exits when started outside a native WebView', async () => {
  await assert.doesNotReject(runDesignerCompilerWorker());
  await assert.doesNotReject(runDesignerTryWorker());
});

test('Try worker returns native-owned snapshots and reports an invalid step', async () => {
  const artifact = await compileWidget(createToggleSource(),{width:24,height:24});
  const requests = [{taskId:'begin',kind:'begin',artifact}];
  const replies = [];
  await runDesignerTryWorker(async (name,args) => {
    if (name === 'designer_try_take') return requests.shift() ?? null;
    replies.push({name,args});
    if (args.id === 'begin') {
      requests.push({taskId:'step',kind:'step',artifact,snapshot:args.snapshot,
        events:[{kind:'input',event:'invalid'}],advanceMs:0});
    }
    return true;
  });
  assert.equal(replies[0].name,'designer_try_finish');
  assert.equal(replies[0].args.snapshot.nowMs,0);
  assert.equal(replies[1].name,'designer_try_fail');
  assert.match(replies[1].args.message,/unknown|invalid/i);
});

test('invalid compiler task reports a bounded failure before polling shutdown', async () => {
  const calls = [];
  let task = { compileId: 'compile-1', input: {}, target: { kind: 'browser', motion: false, audio: false } };
  const invoke = async (command, args) => {
    calls.push({ command, args });
    if (command === 'designer_compiler_take') { const next = task; task = null; return next; }
    if (command === 'designer_compiler_fail') return true;
    assert.fail(`unexpected command ${command}`);
  };

  await runDesignerCompilerWorker(invoke, async () => () => {});

  assert.deepEqual(calls.map(call => call.command), [
    'designer_compiler_take', 'designer_compiler_fail', 'designer_compiler_take',
  ]);
  assert.equal(calls[1].args.id, 'compile-1');
  assert.match(calls[1].args.message, /unsupported|invalid/i);
});

test('widget compilation streams the shared compiler bundle in bounded ordered chunks', async () => {
  const source = createToggleSource();
  const task = { compileId: 'compile-2', input: { kind: 'widget', source, width: 48, height: 32 }, target: { kind: 'browser', motion: false, audio: false } };
  const calls = [];
  let pending = task;
  const invoke = async (command, args) => {
    calls.push({ command, args });
    if (command === 'designer_compiler_take') { const next = pending; pending = null; return next; }
    return true;
  };

  await runDesignerCompilerWorker(invoke, async () => () => {});

  const chunks = calls.filter(call => call.command === 'designer_compiler_append');
  assert(chunks.length > 0);
  assert.deepEqual(chunks.map(chunk => chunk.args.offset), chunks.map((_, index) => chunks.slice(0, index).reduce((sum, item) => sum + Buffer.from(item.args.base64, 'base64').length, 0)));
  assert(chunks.every(chunk => Buffer.from(chunk.args.base64, 'base64').length <= 48 * 1024));
  assert.equal(calls.at(-2).command, 'designer_compiler_finish');
  const expected = await compileWidget(source, { width: 48, height: 32, motion: false, audio: false });
  const received = Buffer.concat(chunks.map(chunk => Buffer.from(chunk.args.base64, 'base64'))).toString('utf8');
  assert.equal(received, canonicalWidget(expected));
});

test('panel worker emits the same publication and resource summary as designer Compile', async () => {
  const source = createToggleSource(), draft = newCompiledDraft('Fixture', 320, 320);
  draft.widgets.push({ id:'fixture', pageId:draft.pages[0].id, sourceId:source.id, label:'Fixture',
    parameters:{}, bounds:{x:.1,y:.1,width:.125,height:.125} });
  let task = { compileId:'panel', input:{kind:'panel',draft,sources:[source]},
    target:{kind:'browser',motion:false,audio:false} };
  const calls = [];
  await runDesignerCompilerWorker(async (name,args) => {
    calls.push({name,args});
    if (name === 'designer_compiler_take') { const current = task; task = null; return current; }
    return true;
  }, async () => () => {});
  const fromChunks = Buffer.concat(calls.filter(call => call.name === 'designer_compiler_append')
    .map(call => Buffer.from(call.args.base64,'base64'))).toString('utf8');
  assert.equal(fromChunks, canonicalWidget(await compilePanelDraft(draft,[source],{motion:false,audio:false})));
  assert.ok(calls.find(call => call.name === 'designer_compiler_finish').args.summary.resources.assetBytes > 0);
});

test('a cancel event for the active job prevents its artifact from being delivered', async () => {
  let task = { compileId:'cancel-me', input:{kind:'widget',source:createToggleSource(),width:32,height:32},
    target:{kind:'browser',motion:false,audio:false} };
  const calls = [];
  let cancelled, unsubscribed = false;
  await runDesignerCompilerWorker(async (name,args) => {
    calls.push({name,args});
    if (name === 'designer_compiler_take') { const current = task; task = null; return current; }
    if (name === 'designer_compiler_progress') cancelled({payload:'cancel-me'});
    return true;
  }, async (_name, listener) => { cancelled = listener; return () => { unsubscribed = true; }; });
  assert.ok(unsubscribed);
  assert.equal(calls.find(call => call.name === 'designer_compiler_fail').args.id,'cancel-me');
  assert.ok(!calls.some(call => call.name === 'designer_compiler_append' || call.name === 'designer_compiler_finish'));
});
