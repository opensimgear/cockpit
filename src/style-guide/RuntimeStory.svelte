<script lang="ts">
  import { onMount } from 'svelte';
  import GameProcessMonitor from '../lib/GameProcessMonitor.svelte';
  import ProfileRuntimeControls from '../lib/ProfileRuntimeControls.svelte';
  import { updateGameCatalogue, type Game } from '../lib/games';
  import { ProfileRuntimeController } from '../lib/profile-runtime-controller';
  import type { NativeProfileStatus } from '../lib/profile-runtime';

  let { preview }: { preview: boolean } = $props();

  const game: Game = { id: 'x-plane', provider: 'x-plane', name: 'X-Plane', installed: true, launchSupported: true };
  const editor = { id: '11111111-1111-4111-8111-111111111111', revision: 1, baseRevision: 1, dirty: false, readOnly: false };
  const profile = { id: editor.id, revision: 1, name: 'Flight deck', isDefault: false, semanticHash: 'sha256:' + 'a'.repeat(64) };
  const stopped: NativeProfileStatus = { state: 'stopped', owner: null, appliedSnapshot: null, degradation: [], fault: null };
  const controller = new ProfileRuntimeController({
    status: async () => stopped,
    apply: async (profileId, revision, gameId) => ({
      ...stopped, state: 'running',
      owner: { session: crypto.randomUUID(), generation: 1, profileId, profileRevision: revision, gameId: gameId ?? null },
      appliedSnapshot: { profileId, revision, semanticHash: profile.semanticHash },
    }),
    stop: async () => stopped,
    recover: async () => stopped,
  });

  // This Vite entry has its own in-memory catalogue and no application observers.
  onMount(() => {
    updateGameCatalogue([game]);
    void controller.refresh();
    return () => {
      controller.dispose();
      updateGameCatalogue([]);
    };
  });
</script>

<div class="examples">
  <ProfileRuntimeControls {controller} active={false} {editor} profiles={[profile]} />
  {#if !preview}
    <div class="example">
      <h2>{game.name}</h2>
      <GameProcessMonitor gameId={game.id} send={async ({ command }) => {
        const enabled = command === 'game_process_monitor_enable';
        updateGameCatalogue([{ ...game, processMonitor: enabled
          ? { state: 'ready', message: 'Demo monitoring enabled.' }
          : { state: 'disabled', message: 'Demo monitoring stopped.' } }]);
      }} />
    </div>
  {/if}
</div>
