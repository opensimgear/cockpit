import { mount, tick, unmount } from 'svelte';
import GameProfileLaunch from '/src/lib/GameProfileLaunch.svelte';

// Each call to the public transport can be completed independently. The native
// queue normally serializes status reads, so it cannot produce a late reply.
export function showLaunch(initialGame) {
  let game = $state.raw(initialGame);
  const calls = [];
  const pending = [];
  const view = mount(GameProfileLaunch, {
    target: document.querySelector('#fixture'),
    props: {
      get game() { return game; },
      send(request) {
        const response = Promise.withResolvers();
        calls.push(request);
        pending.push(response);
        return response.promise;
      },
    },
  });
  return {
    calls,
    async replace(next) {
      game = next;
      await tick();
    },
    async answer(index, value, failure) {
      const response = pending[index];
      if (failure) response.reject(new Error(failure));
      else response.resolve(value);
      await tick();
    },
    close: () => unmount(view),
  };
}
