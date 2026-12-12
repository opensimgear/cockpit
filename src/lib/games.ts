import { gameHasIntegration, type Game, type GameIntegrationSetup, type GameRequest } from './games/model.ts';

export * from './games/model.ts';
export * from './games/filters.ts';
export * from './games/catalogue.ts';

export function gameMetadataError(name: string, executable: string): string {
  const title = name.trim();
  if (!title || [...title].length > 80 || /[\u0000-\u001f\u007f-\u009f]/.test(title)) return 'Enter a game name between 1 and 80 characters.';
  if (executable.trim() && !/^(?:[a-zA-Z]:[\\/]|\\\\[^\\/]+[\\/][^\\/]+|\/)/.test(executable.trim())) return 'Enter an absolute executable path.';
  if (/[\u0000-\u001f\u007f-\u009f]/.test(executable)) return 'The executable path must not contain control characters.';
  return '';
}
export function gameInstallationRequest(game: Game, executable: string | null): GameRequest {
  return { command: 'game_save', gameId: game.id, ...(game.selectedInstallationId ? { installationId: game.selectedInstallationId } : {}), executable };
}

function sharedMemoryGame(game: Game): boolean { return !!game.provider?.startsWith('assetto-corsa'); }

export function gameDisplayPath(path?: string | null): string {
  path = path ?? '';
  if (path.startsWith('\\\\?\\')) {
    if (path.slice(4, 8).toUpperCase() === 'UNC\\') path = '\\\\' + path.slice(8);
    else if (/^[a-z]:[\\/]/i.test(path.slice(4))) path = path.slice(4);
    else return path;
  }
  return /^[a-z]:[\\/]/i.test(path) || path.startsWith('\\\\') ? path.replaceAll('/', '\\') : path;
}

export function gameExecutableDisplayPath(path?: string | null, installationPath?: string | null): string {
  const executable = gameDisplayPath(path), installation = gameDisplayPath(installationPath);
  if (!installation) return executable;
  const windows = /^[a-z]:[\\/]/i.test(installation) || installation.startsWith('\\\\');
  const root = installation.replace(windows ? /[\\/]+$/ : /\/+$/, '');
  const prefix = root + (windows ? '\\' : '/');
  const matches = windows ? executable.toLowerCase().startsWith(prefix.toLowerCase()) : executable.startsWith(prefix);
  return matches ? executable.slice(prefix.length) : executable;
}

export function gameAddError(name:string,root:string,executable:string):string {
  if (!root.trim() || gameMetadataError('Game',root.trim())) return 'Choose an absolute game folder.';
  const path=resolveGameExecutablePath(executable.trim(),root.trim());
  const invalid=gameMetadataError(name,path);if(invalid)return invalid;
  if (!executable.trim() || !/\.exe$/i.test(path)) return 'Choose a game executable (.exe).';
  return gameExecutableDisplayPath(path,root.trim())===gameDisplayPath(path)?'Choose an executable inside the selected game folder.':'';
}

export function gameAddRequest(name:string,root:string,executable:string,imagePath=''):GameRequest {
  const invalid=gameAddError(name,root,executable);if(invalid)throw new Error(invalid);
  return {command:'game_add',name:name.trim(),installPath:root.trim(),executable:resolveGameExecutablePath(executable.trim(),root.trim()),...(imagePath.trim()?{imagePath:imagePath.trim()}:{})};
}

export function resolveGameExecutablePath(path: string, installationPath?: string | null): string {
  if (!path || !installationPath || /^(?:[a-z]:[\\/]|[\\/])/i.test(path)) return path;
  const installation = gameDisplayPath(installationPath);
  const windows = /^[a-z]:[\\/]/i.test(installation) || installation.startsWith('\\\\');
  const root = installation.replace(windows ? /[\\/]+$/ : /\/+$/, '');
  return root + (windows ? '\\' : '/') + (windows ? path.replaceAll('/', '\\') : path);
}

export function gameIntegrationLabel(game: Game): string {
  if (!gameHasIntegration(game)) return 'Bindings and profile activation';
  if (!game.installed) return 'Game not installed';
  if (!game.integrationSetup) return 'Integration not checked';
  if (game.provider === 'assetto-corsa-rally' && game.integrationSetup.state === 'ready' && game.integrationSetup.connection?.source === 'synthetic') return 'Synthetic test telemetry configured';
  if (sharedMemoryGame(game) && ['ready', 'needs-attention'].includes(game.integrationSetup.state) && game.integrationSetup.connection?.source === 'shared-memory' && !gameIntegrationNativeVerified(game)) return 'Telemetry configured · verification needed';
  if (sharedMemoryGame(game) && game.integrationSetup.state === 'ready' && !gameIntegrationNativeVerified(game)) return 'Native telemetry not verified';
  const labels: Record<GameIntegrationSetup['state'], string> = {
    checking: 'Checking integration setup', unavailable: 'Integration status unavailable',
    'not-installed': 'Game not installed', 'setup-required': 'Integration setup required',
    'setting-up': 'Setting up integration', ready: 'Integration ready',
    'needs-attention': 'Integration needs attention', 'unsupported-platform': 'Setup unavailable on this platform',
  };
  return labels[game.integrationSetup.state];
}

export function gameIntegrationNativeVerified(game: Game): boolean {
  return sharedMemoryGame(game) && game.integrationSetup?.verified === true && game.integrationSetup.connection?.source === 'shared-memory';
}

export function gameIntegrationReady(game: Game): boolean {
  return game.installed && game.integrationSetup?.state === 'ready' && (game.provider === 'dcs-bios' || game.provider === 'x-plane' || gameIntegrationNativeVerified(game));
}

export function gameIntegrationInstalled(game: Game): boolean {
  return game.integrationSetup?.installed ?? ['ready','needs-attention'].includes(game.integrationSetup?.state??'');
}

export function gameIntegrationVerificationLabel(game: Game): string {
  return gameIntegrationNativeVerified(game) ? 'Native telemetry verified' : 'Native telemetry not verified';
}

export function gameIntegrationLiveLabel(game: Game): string {
  if (game.provider === 'assetto-corsa-rally' && game.integrationSetup?.connection?.source === 'synthetic') return game.integrationSetup.live === 'receiving' ? 'Receiving synthetic test data' : game.integrationSetup.live === 'stale' ? 'Synthetic test data is stale' : 'Waiting for synthetic test data';
  return game.integrationSetup?.live === 'receiving' ? 'Receiving game data'
    : game.integrationSetup?.live === 'stale' ? 'Game data is stale' : '';
}

export function gameIntegrationUserFolder(game: Game): string {
  const setup = game.integrationSetup;
  return setup?.userFolder ?? (setup?.candidates?.length === 1 ? setup.candidates[0] : '');
}

export function gameIntegrationFolderError(folder: string): string {
  const path = folder.trim();
  if (!path) return 'Choose the DCS Saved Games folder.';
  if (/[\u0000-\u001f\u007f]/.test(path)) return 'The folder path must not contain control characters.';
  if (!/^(?:[a-zA-Z]:[\\/]|\\\\[^\\/]+[\\/][^\\/]+|\/)/.test(path)) return 'Enter an absolute folder path.';
  return '';
}

export function gameIntegrationTargetError(game: Game, folder: string): string {
  return game.provider === 'dcs-bios' ? gameIntegrationFolderError(folder) : '';
}

export function gameIntegrationSetupRequest(game: Game, command: 'game_integration_check' | 'game_integration_setup' | 'game_integration_recover' | 'game_integration_remove', folder: string): GameRequest {
  return { command, gameId: game.id, ...(game.provider === 'dcs-bios' && folder.trim() ? { userFolder: folder.trim() } : {}) };
}

export function gameIntegrationSetupBlockedReason(game: Game, profileBlockedReason: string): string {
  if (!game.installed) return 'Install the game or select its executable first.';
  if (game.integrationSetup?.state === 'unsupported-platform') return game.integrationSetup.message;
  if (game.integrationSetup?.state === 'checking') return 'Checking saved integration setup for this installation.';
  if (game.integrationSetup?.state === 'unavailable') return game.integrationSetup.message;
  if (game.integrationSetup?.state === 'setting-up') return 'Integration setup is in progress.';
  if (game.integrationSetup?.recoveryNeeded) return 'Recover the interrupted setup before trying again.';
  if (game.provider === 'dcs-bios' && game.integrationSetup?.repairable === false) return game.integrationSetup.message;
  if (profileBlockedReason) return profileBlockedReason;
  return '';
}
