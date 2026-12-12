import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { parse } from 'yaml';

const workflow = (name) => readFileSync(new URL(`../../.github/workflows/${name}`, import.meta.url), 'utf8');
const workflowData = (name) => parse(workflow(name));

test('changed workflow files parse as YAML', () => {
  for (const name of ['ci.yml', 'ci-native.yml', 'daily.yml', 'companion-mobile.yml', 'companion-esp32.yml', 'cockpit-windows-release.yml', 'component-release.yml']) {
    assert.ok(workflowData(name), `${name} did not parse`);
  }
});

// Check executable steps in the intended job. Job labels, YAML comments and
// the order of targets in a set do not determine what CI runs.
function frontendSteps() {
  const { permissions, jobs: { frontend } } = workflowData('ci.yml');
  assert.equal((frontend.permissions ?? permissions).actions, 'read');
  return frontend.steps.map(step => ({
    ...step,
    commands: (step.run ?? '').split('\n').map(line => line.trim())
      .filter(line => line && !line.startsWith('#')).map(line => line.split(/\s+/)),
  }));
}

test('frontend CI sends the selected revisions and all three targets to Nx', () => {
  const steps = frontendSteps();
  const baseline = steps.find(step => step.id === 'baseline');
  assert.ok(baseline.commands.some(args => args.includes('tools/ci/baseline.mjs')));
  for (const mode of ['affected', 'run-many']) {
    const matches = steps.flatMap(step => step.commands
      .filter(args => args.includes('nx') && args[args.indexOf('nx') + 1] === mode)
      .map(args => ({ args, condition: step.if })));
    assert.equal(matches.length, 1, mode);
    const [{ args, condition }] = matches;
    const target = args.find(arg => arg.startsWith('--target=') || arg.startsWith('--targets='));
    const targets = target?.split('=')[1] ?? args[args.indexOf('-t') + 1];
    assert.deepEqual(targets.split(',').sort(), ['build', 'check', 'test']);
    assert.match(condition, /steps\.baseline\.outputs\.has_changes\s*==\s*'true'/);
    if (mode === 'affected') {
      assert.match(condition, /steps\.baseline\.outputs\.full\s*!=\s*'true'/);
      assert.ok(args.includes('--base="$NX_BASE"') && args.includes('--head="$NX_HEAD"'));
    } else {
      assert.match(condition, /steps\.baseline\.outputs\.full\s*==\s*'true'/);
      assert.ok(args.includes('--all'));
    }
  }
});

test('frontend checks timer ownership after installing dependencies and before selecting affected tasks', () => {
  const steps = frontendSteps();
  const position = (...required) => steps.findIndex(step =>
    step.commands.some(args => required.every(arg => args.includes(arg))));
  const install = position('pnpm', 'install', '--frozen-lockfile');
  const baseline = steps.findIndex(step => step.id === 'baseline');
  assert.ok(install >= 0 && baseline > install);
  for (const index of [
    position('node', '--test', 'scripts/reactive/ui-timers.test.mjs'),
    position('node', 'scripts/reactive/audit.mjs', '--committed', '--check-ui-timers'),
  ]) {
    assert.ok(install < index && index < baseline);
    assert.equal(steps[index].if, undefined);
    assert.notEqual(steps[index]['continue-on-error'], true);
  }
});

test('native workflows run the complete desktop suite containing the acquisition guards', () => {
  const native = workflowData('ci-native.yml').jobs;
  const windows = workflowData('cockpit-windows-release.yml').jobs.windows;
  for (const [name, job] of [['native', native.native], ['controllers', native.controllers], ['windows', windows]]) {
    assert.ok(job.steps.some(({ run }) =>
      run?.split('\n').some(line => line.trim() === 'cargo test --locked --manifest-path src-tauri/Cargo.toml')),
    `${name} must run the full native desktop suite`);
  }
});

test('native reusable workflow retains every previous native CI job', () => {
  const native = workflowData('ci-native.yml');
  assert.deepEqual(Object.keys(native.jobs), [
    'persistence-contracts', 'profiles-contracts', 'native', 'mapping-prototypes', 'controllers', 'mapping',
  ]);
  for (const [job, input] of [
    ['persistence-contracts', 'run_persistence'],
    ['profiles-contracts', 'run_profiles'],
    ['native', 'run_host'],
    ['mapping-prototypes', 'run_logic'],
    ['controllers', 'run_controllers'],
    ['mapping', 'run_mapping'],
  ]) assert.equal(native.jobs[job].if, `\${{ inputs.${input} }}`);
});

test('daily workflow selects changed native projects and gates every selected workflow', () => {
  const daily = workflow('daily.yml');
  const parsed = workflowData('daily.yml');
  for (const marker of ['native-host', 'native-controllers', 'native-profiles', 'native-persistence', 'native-mapping', 'native-logic', 'native-mobile', 'native-esp32', 'native-windows-package']) {
    assert.ok(daily.includes(marker) || daily.includes(`native_${marker.replace('native-', '').replaceAll('-', '_')}`), `missing daily selector for ${marker}`);
  }
  assert.match(daily, /daily-gate\.mjs/);
  assert.deepEqual(parsed.jobs['daily-gate'].needs, ['baseline', 'select-native', 'native-tests', 'mobile', 'esp32', 'windows-package']);
  assert.equal(parsed.jobs['daily-gate'].if, 'always()');
});

test('expensive package workflows do not trigger directly on every push', () => {
  for (const name of ['companion-mobile.yml', 'companion-esp32.yml', 'cockpit-windows-release.yml']) {
    assert.equal(Object.hasOwn(workflowData(name).on, 'push'), false, `${name} still has a push trigger`);
  }
});

test('ESP32 qualification remains intentionally deferred', () => {
  const esp = workflow('companion-esp32.yml');
  const parsed = workflowData('companion-esp32.yml');
  assert.equal((esp.match(/if: \$\{\{ false \}\}/g) ?? []).length, 5);
  assert.match(esp, /workflow_call/);
  assert.equal(Object.values(parsed.jobs).filter((job) => job.if === '${{ false }}').length, 5);
  assert.equal(workflowData('daily.yml').jobs.esp32.if, '${{ false }}');
});

test('only active components have tag triggers while ESP32 is deferred', () => {
  const release = workflow('component-release.yml');
  const parsed = workflowData('component-release.yml');
  assert.deepEqual(parsed.on.push.tags, ['cockpit-v*', 'mobile-companion-v*']);
  assert.match(release, /Publish complete component release/);
  assert.match(release, /Announce published component release/);
});

test('manual Cockpit verification builds all desktop platforms and publication requires a tag push', () => {
  const { on, jobs } = workflowData('component-release.yml');
  assert.equal(on.workflow_dispatch.inputs.cockpit_version.required, true);
  assert.match(jobs.validate.if, /github.ref == 'refs\/heads\/main'/);
  assert.match(jobs.publish.if, /needs.desktop.result == 'success'/);
  assert.match(jobs.publish.if, /github.event_name == 'push'/);
  assert.deepEqual(jobs.desktop.strategy.matrix.include.map(job => job.platform),
    ['windows-x64', 'linux-x64', 'macos-arm64', 'macos-x64']);
});

test('desktop package builds pass Cargo --locked through Tauri without pnpm consuming the separator', () => {
  for (const [name, expectedBuilds] of [
    ['cockpit-windows-release.yml', 1], ['component-release.yml', 2], ['macos-hid.yml', 1],
  ]) {
    const builds = Object.values(workflowData(name).jobs)
      .flatMap(({ steps = [] }) => steps.flatMap(({ run = '' }) => run.split('\n')))
      .map(line => line.trim())
      .filter(line => /\btauri(?:\.js)? build\b/.test(line));
    assert.equal(builds.length, expectedBuilds, name);
    for (const command of builds) {
      assert.match(command, /^node \.\/node_modules\/@tauri-apps\/cli\/tauri\.js build\b.* -- --locked$/, name);
    }
  }
});
