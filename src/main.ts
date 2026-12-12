import { mount } from 'svelte';
import App from './App.svelte';
import ProfileActivationWindow from './lib/ProfileActivationWindow.svelte';
import './app.css';
import { installNumericInputWheel } from './lib/numeric-input-wheel';
import { uiPreference } from './lib/persistence/ui-preferences';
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
  // Set the root before mounting either window so the first frame uses the saved size.
  uiPreference('text-size').subscribe(({ value }) => {
    document.documentElement.style.fontSize = value + '%';
  });
  installNumericInputWheel(target);
  mount(query.has('profile-activation-window') ? ProfileActivationWindow : App, { target });
}
void start();
