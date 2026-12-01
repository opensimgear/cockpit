import { compileWidget } from '../../../packages/widget-compiler/src/compiler.ts';
import type { WidgetSource } from '../../../packages/widget-compiler/src/types.ts';
import { encodeWidgetBase64, canonicalWidget } from '../../../packages/widget-runtime/src/artifact.ts';
import { compiledPanelResources } from '../../../packages/widget-runtime/src/panel.ts';
import { compilePanelDraft, type CompiledDraft } from '../compiled-companion-library.ts';

type Invoke = (command: string, args?: Record<string, unknown>) => Promise<any>;
type Listen = (event: string, handler: (event: { payload: unknown }) => void) => Promise<() => void>;
type CompileTask = {
  compileId: string;
  input: Record<string, any>;
  target: { kind: 'browser'; motion: boolean; audio: boolean };
};
type CompileSummary = { resources: Record<string, number>; fallbacks: unknown[]; fallbacksTruncated: boolean };

const CHUNK_BYTES = 48 * 1024;

async function tauriInvoke(command: string, args?: Record<string, unknown>): Promise<any> {
  const { invoke, isTauri } = await import('@tauri-apps/api/core');
  if (!isTauri()) throw new Error('Native compiler bridge is unavailable.');
  return invoke(command, args);
}

async function tauriListen(event: string, handler: (event: { payload: unknown }) => void): Promise<() => void> {
  const { listen } = await import('@tauri-apps/api/event');
  return listen(event, handler);
}

function ensure(condition: unknown, message: string): asserts condition {
  if (!condition) throw new Error(message);
}

function validTask(value: unknown): CompileTask {
  ensure(value && typeof value === 'object' && !Array.isArray(value), 'Invalid compiler task.');
  const task = value as Record<string, any>;
  ensure(typeof task.compileId === 'string' && /^[A-Za-z0-9-]{1,64}$/.test(task.compileId), 'Invalid compiler task ID.');
  ensure(task.input && typeof task.input === 'object' && !Array.isArray(task.input), 'Invalid compiler input.');
  ensure(task.target?.kind === 'browser' && typeof task.target.motion === 'boolean' && typeof task.target.audio === 'boolean', 'Unsupported compiler target.');
  if (task.input.kind === 'widget') {
    ensure(task.input.source && typeof task.input.source === 'object' && !Array.isArray(task.input.source), 'Invalid widget source.');
    ensure(task.input.parameters === undefined || (task.input.parameters && typeof task.input.parameters === 'object' && !Array.isArray(task.input.parameters)), 'Invalid widget parameters.');
    for (const key of ['width', 'height']) ensure(task.input[key] === undefined || Number.isSafeInteger(task.input[key]) && task.input[key] >= 1 && task.input[key] <= 8192, `Invalid widget ${key}.`);
  } else if (task.input.kind === 'panel') {
    ensure(task.input.draft && typeof task.input.draft === 'object' && Array.isArray(task.input.sources), 'Invalid panel input.');
    ensure(task.input.sources.length <= 256, 'Panel source library exceeds its limit.');
  } else throw new Error('Invalid compiler input kind.');
  return task as CompileTask;
}

function abortError(): DOMException { return new DOMException('Compiler task cancelled or lost its native owner.', 'AbortError'); }

function summarize(resources: Record<string, number>, fallbacks: unknown[]): CompileSummary {
  return { resources, fallbacks: fallbacks.slice(0, 64), fallbacksTruncated: fallbacks.length > 64 };
}

async function compile(task: CompileTask, signal: AbortSignal, progress: (completed: number, total: number) => void): Promise<{ bytes: Uint8Array; summary: CompileSummary }> {
  const options = { motion: task.target.motion, audio: task.target.audio, signal };
  if (task.input.kind === 'widget') {
    const result = await compileWidget(task.input.source as WidgetSource, {
      ...options,
      parameters: task.input.parameters,
      width: task.input.width,
      height: task.input.height,
      onProgress: update => progress(update.completed, update.total),
    });
    return {
      bytes: new TextEncoder().encode(canonicalWidget(result)),
      summary: summarize({ ...result.artifact.resources }, result.artifact.fallbacks),
    };
  }
  const result = await compilePanelDraft(task.input.draft as CompiledDraft, task.input.sources as WidgetSource[], {
    ...options,
    onProgress: progress,
  });
  const artifacts = result.document.presentation.artifacts.map(item => item.artifact);
  return {
    bytes: new TextEncoder().encode(canonicalWidget(result)),
    summary: summarize({ ...compiledPanelResources(result.document) }, artifacts.flatMap(artifact => artifact.fallbacks)),
  };
}

async function runTask(taskValue: unknown, invoke: Invoke, listen?: Listen): Promise<void> {
  let task: CompileTask;
  try { task = validTask(taskValue); }
  catch (error) {
    const compileId = taskValue && typeof taskValue === 'object' ? (taskValue as Record<string, unknown>).compileId : undefined;
    if (typeof compileId === 'string' && /^[A-Za-z0-9-]{1,64}$/.test(compileId)) {
      await invoke('designer_compiler_fail', { id: compileId, message: (error instanceof Error ? error.message : String(error)).slice(0, 500) }).catch(() => false);
    }
    return;
  }
  const controller = new AbortController();
  let latestProgress: { completed: number; total: number } | undefined, progressFlight: Promise<void> | undefined, listenerStop: (() => void) | undefined;
  const flushProgress = (): void => {
    if (!latestProgress || progressFlight || controller.signal.aborted) return;
    const current = latestProgress;
    latestProgress = undefined;
    progressFlight = invoke('designer_compiler_progress', { id: task.compileId, ...current })
      .then(accepted => { if (!accepted) controller.abort(); })
      .catch(() => controller.abort())
      .finally(() => {
        progressFlight = undefined;
        flushProgress();
      });
  };
  const drainProgress = async (): Promise<void> => {
    while (progressFlight || latestProgress) {
      if (controller.signal.aborted) throw abortError();
      if (!progressFlight) flushProgress();
      if (progressFlight) await progressFlight;
    }
  };
  try {
    if (listen) listenerStop = await listen('designer-compiler-cancel', event => {
      if (event.payload === task.compileId) controller.abort();
    });
    const compiled = await compile(task, controller.signal, (completed, total) => {
      if (Number.isSafeInteger(completed) && Number.isSafeInteger(total) && completed >= 0 && total >= completed) {
        latestProgress = { completed, total };
        flushProgress();
      }
    });
    if (controller.signal.aborted) throw abortError();
    await drainProgress();
    if (controller.signal.aborted) throw abortError();
    for (let offset = 0; offset < compiled.bytes.length; offset += CHUNK_BYTES) {
      if (controller.signal.aborted) throw abortError();
      const base64 = encodeWidgetBase64(compiled.bytes.subarray(offset, Math.min(offset + CHUNK_BYTES, compiled.bytes.length)));
      const accepted = await invoke('designer_compiler_append', { id: task.compileId, offset, base64 });
      if (!accepted) throw abortError();
    }
    if (controller.signal.aborted) throw abortError();
    const accepted = await invoke('designer_compiler_finish', { id: task.compileId, summary: compiled.summary });
    if (!accepted) throw abortError();
  } catch (error) {
    const message = (error instanceof Error ? error.message : String(error)).slice(0, 500);
    await invoke('designer_compiler_fail', { id: task.compileId, message }).catch(() => false);
  } finally {
    listenerStop?.();
  }
}

/** Polls native-owned jobs while the desktop WebView is alive. */
export async function runDesignerCompilerWorker(invoke: Invoke = tauriInvoke, listen: Listen = tauriListen): Promise<void> {
  for (;;) {
    let task: unknown;
    try { task = await invoke('designer_compiler_take'); }
    catch { return; }
    if (task === null) return;
    await runTask(task, invoke, listen);
  }
}

export async function runDesignerTryWorker(invoke: Invoke = tauriInvoke): Promise<void> {
  for (;;) {
    let task: unknown;
    try { task = await invoke('designer_try_take'); }
    catch { return; }
    if (!task || typeof task !== 'object' || !('taskId' in task) || typeof task.taskId !== 'string') return;
    const { taskId: id, ...payload } = task;
    try {
      const { executeTryTask } = await import('./try-runtime.ts');
      const { snapshot, result } = await executeTryTask(payload);
      await invoke('designer_try_finish', { id, snapshot, result });
    } catch (error) {
      const message = (error instanceof Error ? error.message : String(error)).slice(0, 500);
      await invoke('designer_try_fail', { id, message }).catch(() => false);
    }
  }
}
