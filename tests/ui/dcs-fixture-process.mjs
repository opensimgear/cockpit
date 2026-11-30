import assert from 'node:assert/strict';
import {copyFile, mkdir} from 'node:fs/promises';
import {basename, dirname, resolve, sep} from 'node:path';
import {execFile, spawn} from 'node:child_process';
import {promisify} from 'node:util';

export function powershell(script, env = {}) {
  return promisify(execFile)('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script],
    {windowsHide: true, timeout: 10000, env: {...process.env, ...env}});
}

export async function dcsFixtureProcess(directory, heldExit) {
  const executable = resolve(directory, 'installation/bin/DCS.exe');
  await mkdir(dirname(executable), {recursive: true});
  if (heldExit) {
    const database = process.env.OSG_SQLITE_DATABASE;
    assert.ok(database && resolve(database).startsWith(resolve('.research') + sep),
      'Desktop process-exit verification needs an isolated Cockpit database');
    const receiver = resolve(process.env.OSG_DESKTOP_RECEIVER ??
      'crates/desktop-output/target/debug/examples/native_receiver.exe');
    assert.equal(basename(receiver).toLowerCase(), 'native_receiver.exe');
    await copyFile(receiver, executable);
  } else {
    await powershell("$ErrorActionPreference='Stop'; Add-Type -TypeDefinition 'public static class DcsPhysicsFixture { public static void Main() { System.Threading.Thread.Sleep(System.Threading.Timeout.Infinite); } }' -OutputAssembly $env:OSG_DCS_PHYSICS_FIXTURE -OutputType WindowsApplication",
      {OSG_DCS_PHYSICS_FIXTURE: executable});
  }
  return {executable, start(label) {
    const report = resolve(directory, `receiver-${label}.json`);
    const args = heldExit ? ['--keyboard-receiver-only', report] : [];
    return spawn(executable, args, {cwd: dirname(executable), windowsHide: true, stdio: 'ignore'});
  }};
}
