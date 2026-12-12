import { isGameId, type Game, type GameId } from './model.ts';

let registeredGames: readonly Game[] = [];
let observedCatalogueOwners = 0;

/** Receipts seed legacy callers only while no observation owns the view. */
export function claimObservedGameCatalogue(): () => void {
  observedCatalogueOwners++;
  let active = true;
  return () => {
    if (!active) return;
    active = false;
    observedCatalogueOwners--;
  };
}

export function updateCommandGameCatalogue(games: readonly Game[]): void {
  if (!observedCatalogueOwners) updateGameCatalogue(games);
}

const catalogueListeners = new Set<(games: readonly Game[]) => void>();
const knownNames = new Map<string, string>();
/** All selectors consume one native catalogue; pure helpers do not depend on Svelte. */
export const gameCatalogue = {
  subscribe(listener: (games: readonly Game[]) => void): () => void {
    catalogueListeners.add(listener); listener(registeredGames);
    return () => { catalogueListeners.delete(listener); };
  },
};
export function updateGameCatalogue(games: readonly Game[]): void {
  registeredGames = [...games];
  for (const game of registeredGames) knownNames.set(game.id, game.name);
  for (const listener of catalogueListeners) listener(registeredGames);
}
export function getGameCatalogue(): readonly Game[] { return registeredGames; }
export function isRegisteredGameId(value: unknown): value is GameId { return isGameId(value) && registeredGames.some(game => game.id === value); }
export function gameName(id: string): string { return knownNames.get(id as GameId) ?? id; }
export function isSharedMemoryGame(gameId: unknown): boolean {
  const game = registeredGames.find(game => game.id === gameId);
  return !!game?.provider?.startsWith('assetto-corsa');
}
