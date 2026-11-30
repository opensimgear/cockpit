import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {readFile, writeFile} from 'node:fs/promises';
import {resolve} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {powershell} from './dcs-fixture-process.mjs';

const debugNode = 'desktop-exit-input', button = 'button-1';
const keyA = {kind: 'key', key: 4};
async function keyState() {
  const {stdout} = await powershell(`$ErrorActionPreference='Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class GameExitKey {
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
  [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int key);
}
'@
$window=[GameExitKey]::GetForegroundWindow(); [uint32]$owner=0
$null=[GameExitKey]::GetWindowThreadProcessId($window,[ref]$owner)
$down=[GameExitKey]::GetAsyncKeyState(0x41) -lt 0
@{foreground=$window.ToInt64().ToString();pid=$owner;down=$down}|ConvertTo-Json -Compress`);
  return JSON.parse(stdout);
}

export function dcsDesktopWakes(request, until, scopeKind, receiverDirectory) {
  const status = async () => (await request({command: 'profile_desktop_status'})).desktop;
  const streamId = randomUUID();
  let sequence = 0;
  const debug = async owner => (await request({command: 'profile_debug_controller_status', owner, nodeId: debugNode}))
    .debugController.values.find(port => port.portId === button).value;
  const setButton = async (owner, value) => {
    const sent = String(++sequence);
    const {debugController} = await request({command: 'profile_debug_controller_input', owner,
      nodeId: debugNode, streamId, sequence: sent, changes: [{portId: button, value}]});
    assert.equal(debugController.sequence, sent);
  };
  const report = async (label, pid) => {
    const value = JSON.parse(await readFile(resolve(receiverDirectory, `receiver-${label}.json`), 'utf8'));
    assert.equal(value.identity.pid, pid);
    return value;
  };
  const edges = value => value.observations.filter(event => event.injectedMarker && event.scanCode === 0x1e
    && [256, 257].includes(event.message)).map(event => event.message);
  const focus = async (label, pid) => {
    const baseline = await until(() => report(label, pid), 'Missing exact receive-only fixture report');
    await writeFile(resolve(receiverDirectory, `receiver-${label}.focus`), 'focus', {flag: 'wx'});
    const observed = await until(async () => {
      const current = await report(label, pid);
      return current.focusRequests === baseline.focusRequests + 1 && current.focusAfter !== '0'
        && current.foregroundWindow === current.focusAfter && current;
    }, 'Exact DCS receive-only window did not take foreground');
    const state = await keyState();
    assert.equal(state.pid, pid);
    assert.equal(state.foreground, observed.foregroundWindow);
    assert.equal(state.down, false, 'The test key must be neutral before dispatch');
    return state;
  };
  let preferences, started = false;
  return {
    async prepare(document) {
      preferences = await status();
      await request({command: 'profile_desktop_configure', enabled: true, scope: preferences.scope});
      const contract = {delivery: 'state', schema: {type: 'boolean'}, freshnessMs: 1000, fallback: false};
      const port = (id, direction) => ({id, name: id, direction, contract});
      if (receiverDirectory) document.resources.push({
        id: debugNode, name: 'Desktop exit control', kind: 'debug-controller', required: false,
        ports: [port(button, 'output')],
      });
      else document.processingNodes.push({
        id: 'desktop-neutral', name: 'Neutral', operation: {kind: 'constant', value: false},
        inputs: [], outputs: [port('out', 'output')],
      });
      (document.desktopOutputs ??= []).push({
        id: 'keyboard', name: 'Keyboard', required: true, scope: {kind: scopeKind},
        ports: [port('hold', 'input')], actions: [{portId: 'hold', action: {kind: 'key-hold', key: 4}}],
      });
      document.bindings.push({
        id: 'desktop-hold', from: receiverDirectory ? {nodeId: debugNode, portId: button}
          : {nodeId: 'desktop-neutral', portId: 'out'},
        to: {nodeId: 'keyboard', portId: 'hold'},
      });
    },
    async holdForExit(pid, owner) {
      const foreground = await focus('initial', pid);
      await until(async () => {
        const {runtime} = await status();
        return runtime?.helperScope?.live && runtime.helperScope.eligible && runtime.scope.identity.pid === pid;
      }, 'Exact selected-game scope did not admit its receiver');
      assert.equal(await debug(owner), false);
      if ((await status()).runtime.waitingNeutral.length) {
        // Debug inputs publish changes. Exercise the pre-neutral press fence
        // before offering the fresh falling edge that arms the receiver.
        await setButton(owner, true);
        await until(async () => await debug(owner), 'The debug source did not retain its pre-neutral press');
        await setButton(owner, false);
      }
      await until(async () => !(await status()).runtime.waitingNeutral.length, 'Fresh neutral did not arm the initial receiver');
      assert.deepEqual(edges(await report('initial', pid)), []);
      assert.deepEqual(await keyState(), foreground);
      await setButton(owner, true);
      const observed = await until(async () => {
        const value = await report('initial', pid);
        const {runtime} = await status();
        return value.foregroundWindow === foreground.foreground && edges(value).length === 1
          && runtime.backend.held.length === 1 && {identity: value.identity, edges: edges(value), held: runtime.backend.held};
      }, 'The exact DCS receiver did not receive the held key');
      assert.deepEqual(observed.edges, [256]);
      assert.deepEqual(observed.held, [keyA]);
      const state = await keyState();
      assert.deepEqual(state, {...foreground, down: true});
      return {observed, state};
    },
    async verify(pid) {
      const initial = await until(async () => {
        const {runtime} = await status();
        return runtime?.scopeNotifications?.nativeHealthy && runtime.helperScope?.live && runtime;
      }, 'DCS profile did not establish the native desktop scope');
      started = true;
      assert.equal(initial.serviceIntervalMs, null);
      assert.deepEqual(initial.backend.held, []);
      if (scopeKind === 'selected-game') {
        assert.equal(initial.scope.kind, 'application');
        assert.equal(initial.scope.identity.pid, pid);
        assert.match(initial.scope.identity.executable, /DCS\.exe$/i);
      }
      await delay(1100);
      const quiet = (await status()).runtime;
      assert.equal(quiet.serviceIntervalMs, null);
      assert.equal(quiet.helperScope.live, true);
      assert.deepEqual(quiet.helperScope.admission, initial.helperScope.admission);
      assert.deepEqual(quiet.scope, initial.scope);
      assert.equal(quiet.backend.uncertain, false);
      assert.deepEqual(quiet.backend.held, []);
      return {initial, quiet, noGatewayReadsMs: 1100, authoredNonNeutralDesktopInput: false};
    },
    async verifyExit() {
      if (scopeKind !== 'selected-game') return;
      const runtime = await until(async () => {
        const {runtime} = await status();
        return runtime?.state === 'waiting' && runtime.helperScope === null
          && runtime.backend.cleanupComplete && runtime;
      }, 'Exited process kept its selected-game desktop scope');
      if (!receiverDirectory) return runtime;
      assert.equal(runtime.backend.uncertain, false);
      assert.deepEqual(runtime.backend.held, []);
      assert.deepEqual(runtime.backend.possibleHeld, []);
      const released = await until(async () => {
        const state = await keyState();
        return state.pid !== 0 && !state.down && state;
      }, 'The operating system still reports the fixture key down');
      return {runtime, released};
    },
    async verifyRestart(pid, owner) {
      const foreground = await focus('replacement', pid);
      assert.equal(await debug(owner), true, 'Keep the original source held during replacement');
      const waiting = await until(async () => {
        const {runtime} = await status();
        return runtime?.helperScope?.live && runtime.scope.identity.pid === pid && runtime.waitingNeutral.length && runtime;
      }, 'Replacement did not wait for a fresh neutral input');
      await delay(350);
      assert.deepEqual(edges(await report('replacement', pid)), []);
      assert.deepEqual(await keyState(), foreground);
      assert.deepEqual(waiting.backend.held, []);
      await setButton(owner, false);
      await until(async () => !(await status()).runtime.waitingNeutral.length, 'Fresh neutral did not rearm desktop output');
      await setButton(owner, true);
      await until(async () => edges(await report('replacement', pid)).length === 1, 'Fresh press did not reach replacement');
      await setButton(owner, false);
      const received = await until(async () => {
        const value = await report('replacement', pid);
        return edges(value).length === 2 && value;
      }, 'Fresh release did not reach replacement');
      assert.deepEqual(edges(received), [256, 257]);
      assert.deepEqual(await keyState(), foreground);
      return {identity: received.identity, waitingNeutral: waiting.waitingNeutral, edges: edges(received)};
    },
    async close() {
      if (!preferences) return;
      const {runtime} = await status();
      await request({command: 'profile_desktop_configure', enabled: preferences.enabled, scope: preferences.scope});
      if (!started && !runtime) return;
      assert.ok(runtime, 'Desktop cleanup evidence must remain inspectable');
      assert.equal(runtime.helperScope, null);
      assert.equal(runtime.backend.cleanupComplete, true);
      assert.deepEqual(runtime.backend.held, []);
    },
  };
}
