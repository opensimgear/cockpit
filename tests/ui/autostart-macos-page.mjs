import {getName} from '@tauri-apps/api/app';
import {invoke} from '@tauri-apps/api/core';

const route = new URL(import.meta.url).searchParams.get('receipt');
const toggle = '[aria-label="Start Cockpit when I sign in"]';
async function step(action, data = {}) {
  const response = await fetch(route, {method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify({action,...data})});
  if (!response.ok) throw Error(await response.text());
}
async function waitFor(read, label) {
  const end = performance.now() + 30000;
  while (performance.now() < end) {
    const value = read();
    if (value) return value;
    await new Promise(resolve => setTimeout(resolve, 25));
  }
  throw Error('Timed out waiting for ' + label);
}
const expect = enabled => waitFor(() => document.querySelector(toggle + ':not(:disabled)')?.getAttribute('aria-checked') === String(enabled), 'UI state ' + enabled);

async function qualify() {
  let credential, settings;
  const status = () => invoke('mcp_settings_get');
  const reads = () => window.__autostartReads ?? 0;
  try {
    (await waitFor(() => [...document.querySelectorAll('.sidebar-bottom button')].find(b => b.textContent.trim() === 'Settings'), 'Settings')).click();
    await expect(false);
    if (reads() !== 1) throw Error('Expected one initial preferences read, got ' + reads());
    settings = await status();
    if (settings.enabled) throw Error('Expected disposable MCP configuration');
    credential = await invoke('mcp_credential_create', {name:'LaunchAgent acceptance',scope:'read',expectedSettingsRevision:settings.settingsRevision});
    const listener = await invoke('mcp_settings_update', {settings:{enabled:true,port:settings.port,expectedSettingsRevision:credential.status.settingsRevision}});
    await step('open', {endpoint:listener.endpoint,token:credential.token,name:await getName()});
    await step('create');
    await expect(true);
    await step('replace');
    await step('remove');
    await expect(false);
    document.querySelector('#settings-tab-styling').click();
    await waitFor(() => !document.querySelector(toggle)?.getClientRects().length, 'hidden General settings');
    await step('create');
    if (reads() !== 1) throw Error('Preferences read during visible updates or while hidden');
    document.querySelector('#settings-tab-general').click();
    await expect(true);
    await step('remove');
    await expect(false);
    await new Promise(resolve => setTimeout(resolve, 1500));
    if (reads() !== 2) throw Error('Expected two baseline reads, got ' + reads());
  } finally {
    if (credential) await invoke('mcp_credential_revoke',{id:credential.credential.id,expectedSettingsRevision:(await status()).settingsRevision});
    if (settings) await invoke('mcp_settings_update',{settings:{enabled:settings.enabled,port:settings.port,expectedSettingsRevision:(await status()).settingsRevision}});
  }
  await step('done', {reads:reads()});
}
if (window.__TAURI_INTERNALS__?.metadata.currentWindow.label === 'main') {
  qualify().catch(error => step('failed',{error:String(error)}));
}
