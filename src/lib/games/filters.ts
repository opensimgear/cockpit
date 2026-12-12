import { gameHasIntegration, type Game, type GameTags } from './model.ts';

export const UNTAGGED_TAG_FILTER = '@untagged';
export function tagError(tags: GameTags): string {
  const names = Object.values(tags).map(name => name.trim().toLowerCase());
  return names.length > 128 || new Set(names).size !== names.length || Object.values(tags).some(name => !name.trim() || [...name.trim()].length > 48 || /[\u0000-\u001f\u007f-\u009f]/.test(name))
    ? 'Use up to 128 tags with distinct names between 1 and 48 characters.' : '';
}
export function filterGamesByTag(games: readonly Game[], tag: string): Game[] {
  return games.filter(game => !tag || (tag === UNTAGGED_TAG_FILTER ? !game.tagIds?.length : game.tagIds?.includes(tag)));
}

export type GameListFilterState = {
  name: string;
  tags: string[];
  libraries: string[];
  integrations: ('available' | 'unavailable')[];
  profiles: ('yes' | 'no')[];
};

export function emptyGameListFilters(): GameListFilterState {
  return { name: '', tags: [], libraries: [], integrations: [], profiles: [] };
}

function gameLibraries(game: Game): string[] {
  const installations = game.installations?.length
    ? game.installations
    : [{ source: game.source, sources: [] }];

  const libraries = new Set<string>();
  for (const installation of installations) {
    // Disk observations supplement an identified client. Only an installation
    // without a client contributes to the Local filter.
    const sources = [installation.source, ...(installation.sources ?? []).map(source => source.client)];
    const clients = sources.filter((source): source is string =>
      !!source && !['disk', 'local', 'manual', 'standalone'].includes(source)
    );
    for (const client of clients.length ? clients : ['disk']) libraries.add(client);
  }
  return [...libraries];
}

export function gameListLibraries(games: readonly Game[]): { value: string; label: string }[] {
  return [...new Set(games.flatMap(gameLibraries))]
    .map(value => ({ value, label: value === 'disk' ? 'Local' : gameLibraryClientName(value) }))
    .sort((left, right) => left.label.localeCompare(right.label));
}

export function filterGameList(
  games: readonly Game[],
  filters: GameListFilterState,
  profiles: readonly { isDefault: boolean; gameIds?: readonly string[] }[] = [],
): Game[] {
  const name = filters.name.trim().toLowerCase();
  const profiledGames = new Set(profiles.filter(profile => !profile.isDefault).flatMap(profile => profile.gameIds ?? []));
  return games.filter(game =>
    (!name || game.name.toLowerCase().includes(name))
    && (!filters.tags.length || filters.tags.some(tag =>
      tag === UNTAGGED_TAG_FILTER ? !game.tagIds?.length : game.tagIds?.includes(tag)))
    && (!filters.libraries.length || gameLibraries(game).some(library => filters.libraries.includes(library)))
    && (!filters.integrations.length || filters.integrations.includes(gameHasIntegration(game) ? 'available' : 'unavailable'))
    && (!filters.profiles.length || filters.profiles.includes(profiledGames.has(game.id) ? 'yes' : 'no'))
  );
}

export function gameLibraryClientName(client: string): string {
  return ({steam: 'Steam', epic: 'Epic Games', battlenet: 'Battle.net', ea: 'EA app', ubisoft: 'Ubisoft Connect', gog: 'GOG', xbox: 'Xbox'} as Record<string, string>)[client] ?? client;
}
