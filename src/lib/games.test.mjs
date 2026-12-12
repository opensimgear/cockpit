import {discoveredGames} from './game-test-fixtures.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import {loadModules} from './test-module-loader.mjs';
const modules=await loadModules(['./games']);
modules.get('./games').updateGameCatalogue(discoveredGames);
const games=modules.get('./games');
const catalogueGames=discoveredGames;
const {gameIntegrationInstalled,gameIntegrationLabel,gameIntegrationLiveLabel,gameIntegrationNativeVerified,gameIntegrationReady,gameIntegrationVerificationLabel,gameIntegrationSetupRequest,gameIntegrationTargetError,gameIntegrationUserFolder,gameIntegrationFolderError,gameIntegrationSetupBlockedReason}=games;
const plain=value=>JSON.parse(JSON.stringify(value));
test('manual Add validates a selected game folder and builds a direct registration with an optional image',()=>{
  assert.deepEqual(plain(games.gameAddRequest(' Local game ','C:/Games/Local','bin/Game.exe',' C:/Images/cover.png ')),{command:'game_add',name:'Local game',installPath:'C:/Games/Local',executable:'C:\\Games\\Local\\bin\\Game.exe',imagePath:'C:/Images/cover.png'});
  assert.equal(games.gameAddError('Game','C:/Games/Local','Game.exe'),'');
  assert.equal(games.gameAddRequest('Game','C:/Games/Local','Game.exe').imagePath,undefined);
  for(const [name,root,executable] of [['Game','','Game.exe'],['Game','relative','Game.exe'],['','C:/Games/Local','Game.exe'],['Game','C:/Games/Local',''],['Game','C:/Games/Local','notes.txt'],['Game','C:/Games/Local','C:/Games/LocalOther/Game.exe']]){
    assert.ok(games.gameAddError(name,root,executable));assert.throws(()=>games.gameAddRequest(name,root,executable));
  }
});
const dcs=()=>({...catalogueGames[0],installed:true,integrationSetup:{state:'setup-required',message:'Choose current game-owned settings.'}});

test('native custom registry keeps selectable membership distinct from persistent IDs and survives missing executables',()=>{
 const id='custom-11111111-1111-4111-8111-111111111111',custom={id,name:'A custom game',provider:null,installed:false,launchSupported:false};
 const seen=[];const stop=games.gameCatalogue.subscribe(value=>seen.push(value.length));
 assert.equal(games.isGameId(id),true);assert.equal(games.isRegisteredGameId(id),false);assert.equal(games.isGameId('invalid/path'),false);
 games.updateGameCatalogue([...catalogueGames,custom]);assert.equal(games.getGameCatalogue().length,8);assert.equal(games.isRegisteredGameId(id),true);
 assert.equal(games.gameName(id),'A custom game');assert.equal(games.gameName('missing'),'missing');assert.equal(games.gameHasIntegration(custom),false);
 assert.equal(gameIntegrationLabel(custom),'Bindings and profile activation');
 assert.deepEqual(plain(games.gameInstallationRequest(custom,'C:\\Games\\Moved.exe')),{command:'game_save',gameId:id,executable:'C:\\Games\\Moved.exe'});
 assert.deepEqual(plain(games.gameInstallationRequest(catalogueGames[0],null)),{command:'game_save',gameId:'dcs',executable:null});
 assert.equal(games.gameMetadataError('Game','C:\\Games\\game.exe'),'');assert.equal(games.gameMetadataError('Game',''),'');assert.ok(games.gameMetadataError('',''));assert.ok(games.gameMetadataError('Game','relative.exe'));assert.ok(games.gameMetadataError('Game','C:\\game\n.exe'));
 games.updateGameCatalogue(catalogueGames);assert.equal(games.isRegisteredGameId(id),false);assert.equal(games.isGameId(id),true);assert.equal(games.gameName(id),'A custom game');assert.deepEqual(seen,[7,8,7]);stop();
});

test('game paths display Windows drive and UNC installations without changing Unix or device paths',()=>{
 for(const [input,expected] of [
  [undefined,''],[null,''],['',''],
  ['C:/Games/DCS/bin/DCS.exe',String.raw`C:\Games\DCS\bin\DCS.exe`],
  [String.raw`\\?\C:\Games\acs.exe`,String.raw`C:\Games\acs.exe`],
  [String.raw`\\?\UNC\server\Games\acs.exe`,String.raw`\\server\Games\acs.exe`],
  [String.raw`\\?\unc\server\Games\acs.exe`,String.raw`\\server\Games\acs.exe`],
  [String.raw`\\server/Games/acs.exe`,String.raw`\\server\Games\acs.exe`],
  ['/home/pilot/X-Plane/X-Plane','/home/pilot/X-Plane/X-Plane'],
  [String.raw`\\?\Volume{fixture}\game.exe`,String.raw`\\?\Volume{fixture}\game.exe`],
 ])assert.equal(games.gameDisplayPath(input),expected);
});

test('executable labels omit only a matching installation directory',()=>{
 for(const [path,root,expected] of [
  ['C:/Games/DCS/bin/DCS.exe',String.raw`\\?\c:\games\dcs`,String.raw`bin\DCS.exe`],
  [String.raw`\\?\UNC\server\Games\DCS\bin\DCS.exe`,'\\\\SERVER\\Games\\DCS\\',String.raw`bin\DCS.exe`],
  ['C:/Games/DCS.exe','C:/','Games\\DCS.exe'],
  ['C:/Games/DCS/bin/DCS.exe','C:/Games/DC','C:\\Games\\DCS\\bin\\DCS.exe'],
  ['D:/Other/DCS.exe','C:/Games/DCS','D:\\Other\\DCS.exe'],
  ['C:/Games/DCS.exe',undefined,'C:\\Games\\DCS.exe'],
  ['/games/Sim/bin/game','/games/Sim/','bin/game'],
  ['/games/Sim/bin/game','/Games/Sim','/games/Sim/bin/game'],
  ['/games/Simulator/game','/games/Sim','/games/Simulator/game'],
  ['/bin/game','/','bin/game'],
  ['/games/Sim','/games/Sim','/games/Sim'],
  [null,'C:/Games',''],
 ])assert.equal(games.gameExecutableDisplayPath(path,root),expected);
});

test('relative executable edits resolve to the selected installation while absolute paths stay intact',()=>{
 for(const [path,root,expected] of [
  ['bin/game.exe','C:/Games/Sim/','C:\\Games\\Sim\\bin\\game.exe'],
  [String.raw`bin\game.exe`,String.raw`\\?\C:\Games\Sim`,String.raw`C:\Games\Sim\bin\game.exe`],
  ['game.exe',String.raw`\\?\UNC\server\Games\Sim`,String.raw`\\server\Games\Sim\game.exe`],
  ['bin/game','/games/Sim/','/games/Sim/bin/game'],
  ['bin/game','/','/bin/game'],
  ['D:/Other/game.exe','C:/Games/Sim','D:/Other/game.exe'],
  [String.raw`\\server\Games\game.exe`,'C:/Games/Sim',String.raw`\\server\Games\game.exe`],
  ['/other/game','/games/Sim','/other/game'],
  ['game.exe',undefined,'game.exe'],
  ['','C:/Games/Sim',''],
 ])assert.equal(games.resolveGameExecutablePath(path,root),expected);
});

test('provider setup, native verification and telemetry freshness remain separate facts',()=>{
 const game=dcs();delete game.integrationSetup;assert.equal(gameIntegrationLabel(game),'Integration not checked');assert.equal(gameIntegrationReady(game),false);
 for(const state of ['checking','unavailable','not-installed','setup-required','setting-up','ready','needs-attention','unsupported-platform'])assert.ok(gameIntegrationLabel({...game,integrationSetup:{state}}).length>5);
 game.integrationSetup={state:'ready',live:'waiting'};assert.equal(gameIntegrationReady(game),true);assert.equal(gameIntegrationLabel(game),'Integration ready');assert.equal(gameIntegrationNativeVerified(game),false);
 for(const [live,label]of [['waiting',''],['receiving','Receiving game data'],['stale','Game data is stale']]){game.integrationSetup.live=live;assert.equal(gameIntegrationLiveLabel(game),label);assert.equal(gameIntegrationReady(game),true);}
 game.installed=false;assert.equal(gameIntegrationLabel(game),'Game not installed');assert.equal(gameIntegrationReady(game),false);assert.equal(gameIntegrationLiveLabel({}),'');
 for(const id of ['x-plane-11','x-plane-12'])assert.equal(gameIntegrationReady({...catalogueGames.find(game=>game.id===id),installed:true,integrationSetup:{state:'ready',verified:false}}),true);
 assert.equal(gameIntegrationInstalled({...dcs(),integrationSetup:{state:'ready',installed:false}}),false);
 assert.equal(gameIntegrationInstalled({...dcs(),integrationSetup:{state:'needs-attention',installed:true}}),true);
 assert.equal(gameIntegrationReady({...dcs(),integrationSetup:{state:'needs-attention',installed:true}}),false);
});

test('ACR verification requires its actual native provider and survives a closed game without inventing fresh data',()=>{
 const game={...catalogueGames[1],installed:true,integrationSetup:{state:'needs-attention',connection:{source:'shared-memory'},verified:false,live:'waiting'}};
 assert.equal(gameIntegrationReady(game),false);assert.equal(gameIntegrationLabel(game),'Telemetry configured · verification needed');assert.equal(gameIntegrationVerificationLabel(game),'Native telemetry not verified');
 game.integrationSetup.verified=true;game.integrationSetup.state='ready';assert.equal(gameIntegrationReady(game),true);assert.equal(gameIntegrationNativeVerified(game),true);assert.equal(gameIntegrationVerificationLabel(game),'Native telemetry verified');assert.equal(gameIntegrationLiveLabel(game),'');
 game.integrationSetup.live='stale';assert.equal(gameIntegrationReady(game),true);assert.equal(gameIntegrationLiveLabel(game),'Game data is stale');
 for(const live of ['waiting','receiving','stale']){game.integrationSetup.connection.source='synthetic';game.integrationSetup.live=live;assert.equal(gameIntegrationReady(game),false);assert.equal(gameIntegrationNativeVerified(game),false);assert.ok(!gameIntegrationLiveLabel(game).includes('Receiving game data'));}
 delete game.integrationSetup.connection;assert.equal(gameIntegrationNativeVerified(game),false);assert.equal(gameIntegrationLabel(game),'Native telemetry not verified');
});

test('game-owned setup targets use only explicit bounded installation metadata',()=>{
 const first=String.raw`C:\Users\Pilot\Saved Games\DCS`,second=String.raw`D:\Profiles\DCS.openbeta`;
 for(const setup of [undefined,{candidates:[]},{candidates:[first,second]}])assert.equal(gameIntegrationUserFolder({integrationSetup:setup}),'');
 assert.equal(gameIntegrationUserFolder({integrationSetup:{candidates:[first]}}),first);assert.equal(gameIntegrationUserFolder({integrationSetup:{candidates:[first,second],userFolder:second}}),second);
 for(const path of ['',' ','DCS','..\\DCS','C:DCS',String.raw`\Saved Games\DCS`])assert.ok(gameIntegrationFolderError(path));
 for(const path of [first,'D:/Profiles/DCS',String.raw`\\server\Profiles\DCS`,'/home/pilot/Saved Games/DCS',' /home/pilot/DCS '])assert.equal(gameIntegrationFolderError(path),'');
 for(const path of ['C:/Users/pilot/\nDCS','C:/Users/pilot/\u0000DCS'])assert.match(gameIntegrationFolderError(path),/control/);
 for(const game of catalogueGames){assert.equal(gameIntegrationTargetError(game,''),game.id==='dcs'?'Choose the DCS Saved Games folder.':'');for(const command of ['game_integration_check','game_integration_setup','game_integration_recover'])assert.deepEqual(plain(gameIntegrationSetupRequest(game,command,'  C:/Pilot/DCS  ')),{command,gameId:game.id,...(game.id==='dcs'?{userFolder:'C:/Pilot/DCS'}:{})});}
 assert.deepEqual(plain(gameIntegrationSetupRequest(dcs(),'game_integration_check','')),{command:'game_integration_check',gameId:'dcs'});
});

test('current provider setup and native profile ownership guard integration without legacy cleanup state',()=>{
 const game=dcs();assert.equal(gameIntegrationSetupBlockedReason(game,''),'');
 assert.equal(gameIntegrationSetupBlockedReason(game,'Exact native profile recovery is pending.'),'Exact native profile recovery is pending.');
 assert.match(gameIntegrationSetupBlockedReason({...game,installed:false},''),/Install/);
 assert.equal(gameIntegrationSetupBlockedReason({...game,integrationSetup:{state:'unsupported-platform',message:'Native setup requires Windows.'}},''),'Native setup requires Windows.');
 assert.match(gameIntegrationSetupBlockedReason({...game,integrationSetup:{state:'setting-up'}},''),/in progress/);
 assert.match(gameIntegrationSetupBlockedReason({...game,integrationSetup:{recoveryNeeded:true}},''),/Recover/);
 assert.equal(gameIntegrationSetupBlockedReason({...game,integrationSetup:{repairable:false,message:'Unrecognized DCS module.'}},''),'Unrecognized DCS module.');
});



test('tag filtering includes built-in and custom games and distinguishes untagged',()=>{
  const id='custom-11111111-1111-4111-8111-111111111111',catalogue=[{id,name:'Custom',tagIds:['racing','simulation']},discoveredGames[0],{...discoveredGames[1],tagIds:['racing','simulation']}];
  assert.deepEqual(plain(games.filterGamesByTag(catalogue,'')).map(game=>game.id),catalogue.map(game=>game.id));
  assert.deepEqual(plain(games.filterGamesByTag(catalogue,'racing')).map(game=>game.id),[id,'assetto-corsa-rally']);
  assert.deepEqual(plain(games.filterGamesByTag(catalogue,games.UNTAGGED_TAG_FILTER)).map(game=>game.id),['dcs']);
  assert.equal(games.filterGamesByTag(catalogue,'deleted').length,0);
  for(const tags of [{},{a:'Racing',b:'Flight simulation'}])assert.equal(games.tagError(tags),'');
  for(const tags of [{a:''},{a:'Racing',b:' racing '},{a:'x'.repeat(49)},{a:'Bad\nname'},Object.fromEntries(Array.from({length:129},(_,i)=>[i,`Tag ${i}`]))])assert.ok(games.tagError(tags));
});


test('a real untagged tag ID remains separate from the empty-tag filter',()=>{
  const catalogue=[{id:'tagged',tagIds:['untagged']},{id:'empty',tagIds:[]},{id:'missing'}];
  assert.deepEqual(plain(games.filterGamesByTag(catalogue,'untagged')).map(game=>game.id),['tagged']);
  assert.deepEqual(plain(games.filterGamesByTag(catalogue,games.UNTAGGED_TAG_FILTER)).map(game=>game.id),['empty','missing']);
});


test('uncaptured or unavailable setup metadata does not imply native readiness or enable setup',()=>{
 const checking={...dcs(),integrationSetup:{state:'checking',message:'Preparing this installation.'}};
 assert.equal(gameIntegrationReady(checking),false);
 assert.equal(gameIntegrationInstalled(checking),false);
 assert.equal(gameIntegrationLabel(checking),'Checking integration setup');
 assert.match(gameIntegrationSetupBlockedReason(checking,''),/Checking saved integration setup/);
 const unavailable={...checking,integrationSetup:{state:'unavailable',message:'Cannot display this setup snapshot.'}};
 assert.equal(gameIntegrationReady(unavailable),false);
 assert.equal(gameIntegrationLabel(unavailable),'Integration status unavailable');
 assert.equal(gameIntegrationSetupBlockedReason(unavailable,''),'Cannot display this setup snapshot.');
});

test('the last catalogue owner releases command updates without stale receipts overriding observations', async () => {
  const catalogue = (await loadModules(['./games'])).get('./games');
  const seen = [];
  const stop = catalogue.gameCatalogue.subscribe(items => seen.push(items.map(item => item.name).join(',')));
  const releaseA = catalogue.claimObservedGameCatalogue();
  const releaseB = catalogue.claimObservedGameCatalogue();
  const native = [{ id: 'sim', name: 'Simulator' }];
  const receipt = [{ id: 'local', name: 'Local' }];
  try {
    catalogue.updateGameCatalogue(native);
    native.push({ id: 'other', name: 'Later edit' });
    releaseA();
    releaseA();
    catalogue.updateCommandGameCatalogue(receipt);
    assert.deepEqual(seen, ['', 'Simulator']);
    assert.equal(catalogue.isRegisteredGameId('sim'), true);
    assert.equal(catalogue.isRegisteredGameId('other'), false);

    releaseB();
    catalogue.updateCommandGameCatalogue(receipt);
    assert.deepEqual(seen, ['', 'Simulator', 'Local']);
    assert.equal(catalogue.isRegisteredGameId('sim'), false);
    assert.equal(catalogue.gameName('sim'), 'Simulator', 'A removed title still labels old records');
    stop();
    catalogue.updateGameCatalogue([]);
    assert.deepEqual(seen, ['', 'Simulator', 'Local']);
  } finally {
    releaseA();
    releaseB();
    stop();
  }
});

test('manual installation changes keep the selected installation identity and unrelated data out of the request', () => {
  const game = Object.freeze({ id: 'custom-game', selectedInstallationId: 'drive-b', name: 'Desktop game' });
  assert.deepEqual(plain(games.gameInstallationRequest(game, null)), {
    command: 'game_save', gameId: 'custom-game', installationId: 'drive-b', executable: null,
  });
  assert.equal(games.gameMetadataError('🏎'.repeat(80), '/Applications/Simulator'), '');
  assert.ok(games.gameMetadataError('🏎'.repeat(81), '/Applications/Simulator'));
  assert.ok(games.gameMetadataError('Game', '/tmp/invalid\nname'));
});

test('game IDs can reach the length limit and must remain plain route segments', async () => {
  const { isGameId } = await import('./games/model.ts');
  assert.equal(isGameId('x' + '-'.repeat(95)), true);
  for (const value of ['x'.repeat(97), '-first', 'A', 'path/part', '', null, 2]) {
    assert.equal(isGameId(value), false);
  }
});
