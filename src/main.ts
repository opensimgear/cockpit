import { mount } from 'svelte';
import App from './App.svelte';
import ProfileActivationWindow from './lib/ProfileActivationWindow.svelte';
import './app.css';
import { installNumericInputWheel } from './lib/numeric-input-wheel';
import { bootstrapUiPreferences } from './lib/persistence/native-ui-preferences';

const target = document.getElementById('app')!;
async function start() {
  const query = new URLSearchParams(window.location.search);
  if (query.has('designer-compiler-worker')) {
    const { runDesignerCompilerWorker, runDesignerTryWorker } = await import('./lib/designer-compiler/worker');
    await Promise.all([runDesignerCompilerWorker(), runDesignerTryWorker()]);
    return;
  }
  await bootstrapUiPreferences();
  installNumericInputWheel(target);
  mount(query.has('profile-activation-window') ? ProfileActivationWindow : App, { target });
}
void start();
