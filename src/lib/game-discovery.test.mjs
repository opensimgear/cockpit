import test from 'node:test';
import assert from 'node:assert/strict';
import {loadModules} from './test-module-loader.mjs';
const modules=await loadModules(['./games','./game-discovery']);
const {discoveryActions,discoverySelectAll,discoveryOtherInstallations,discoveryPathError,discoveryMatchOptions,discoveryImage}=modules.get('./game-discovery');
const plain=value=>JSON.parse(JSON.stringify(value));
test('discovery defaults to add and update with removal opt in, preserving explicit decisions',()=>{
 const entries=[{id:'add',action:'add'},{id:'update',action:'update'},{id:'remove',action:'remove'}];
 assert.deepEqual(plain(discoveryActions(entries,{})),[{id:'add',selected:true},{id:'update',selected:true},{id:'remove',selected:false}]);
 const drafts={add:{selected:false},update:{executable:'C:/Games/game.exe',gameId:'existing',replaceInstallationId:'old'},remove:{selected:true}};
 assert.deepEqual(plain(discoveryActions(entries,drafts)),[{id:'add',selected:false},{id:'update',selected:true,...drafts.update},{id:'remove',selected:true}]);
 assert.equal(discoveryActions([...entries,{id:'new',action:'add'}],drafts).at(-1).selected,true);
});

test('bulk selection affects only one library and preserves executable and match choices',()=>{
 const entries=[{id:'steam-add',action:'add'},{id:'steam-remove',action:'remove'},{id:'disk-add',action:'add'}];
 const library=entries.slice(0,2),drafts={'steam-add':{selected:false,executable:'C:/Game/game.exe',gameId:'matched',replaceInstallationId:'existing'},'disk-add':{selected:false}};
 const selected=discoverySelectAll(library,drafts,true);
 assert.deepEqual(plain(discoveryActions(entries,selected)).map(action=>action.selected),[true,true,false]);
 assert.deepEqual(plain(selected['steam-add']),{...drafts['steam-add'],selected:true});
 assert.deepEqual(plain(drafts),{'steam-add':{selected:false,executable:'C:/Game/game.exe',gameId:'matched',replaceInstallationId:'existing'},'disk-add':{selected:false}});
 const cleared=discoverySelectAll(library,selected,false);
 assert.deepEqual(plain(discoveryActions(entries,cleared)).map(action=>action.selected),[false,false,false]);
 assert.deepEqual(plain(discoverySelectAll([],drafts,true)),drafts);
});

test('show all exposes local detections without repeating platform-owned installations or adding actions',()=>{
 const entries=[{id:'steam-change',library:'steam',installPath:'C:/Games/Shared',name:'Shared title',action:'add',executableCandidates:['C:/Games/Shared/actual.exe'],executable:'C:/Games/Shared/actual.exe'},{id:'disk-change',library:'disk',installPath:'C:/Games/New',name:'New title',action:'add'}];
 const catalogue=[{id:'known',name:'Saved title',installations:[{installPath:'C:/Games/Known',executable:'C:/Games/Known/game.exe',executableCandidates:['C:/Games/Known/game.exe']}]}];
 const observations=[{id:'known',client:'disk',name:'Old name',installPath:String.raw`\\?\C:\Games\Known`,executableCandidates:[]},{id:'known-duplicate',client:'disk',name:'Duplicate',installPath:'c:/games/known',executableCandidates:[]},{id:'shared',client:'disk',name:'Shared',installPath:'C:/Games/Shared',executableCandidates:[]},{id:'new',client:'disk',name:'New',installPath:'C:/Games/New',executableCandidates:[]},{id:'steam',client:'steam',name:'Steam',installPath:'C:/Games/Steam',executableCandidates:[]},{id:'tool',client:'disk',kind:'tool',name:'Editor',installPath:'C:/Tools',executableCandidates:[]},{id:'other',client:'disk',name:'Other',installPath:'C:/Games/Other',executableCandidates:[]}];
 const before=plain(discoveryActions(entries,{}));
 const rows=plain(discoveryOtherInstallations(catalogue,entries,observations,'disk'));
 assert.deepEqual(rows.map(row=>[row.id,row.name,row.status]),[['known','Saved title','Up to date'],['other','Other','Detected']]);
 assert.equal(rows[0].executable,'C:/Games/Known/game.exe');
 assert.deepEqual(plain(discoveryActions(entries,{})),before);
 assert.ok(rows.every(row=>!Object.hasOwn(row,'selected')));
 assert.deepEqual(plain(discoveryOtherInstallations([],[],[],'steam')),[]);
});

test('standalone copies remain local while the identical platform path appears only in its library',()=>{
 const observations=[{id:'steam',client:'steam',gameId:'same-game',name:'Same game',installPath:'C:/Steam/Game',executableCandidates:[]},{id:'duplicate',client:'disk',gameId:'same-game',name:'Same game',installPath:String.raw`\\?\c:\steam\game`,executableCandidates:[]},{id:'standalone',client:'disk',gameId:'same-game',name:'Same game',installPath:'D:/Standalone/Game',executableCandidates:[]}];
 assert.deepEqual(plain(discoveryOtherInstallations([],[],observations,'disk')).map(row=>row.id),['standalone']);
 assert.deepEqual(plain(discoveryOtherInstallations([],[],observations,'steam')).map(row=>row.id),['steam']);
});

const image='data:image/jpeg;base64,/9j/AA==';
test('discovery artwork accepts native raster previews and saved native backgrounds only',()=>{
 assert.equal(discoveryImage({image}),image);
 assert.equal(discoveryImage({image:null},{background:{image}}),image);
 assert.equal(discoveryImage({}, {defaultBackground:{image}}),image);
 for(const image of ['https://example.com/image.jpg','file:///C:/image.png','data:image/svg+xml;base64,PHN2Zz4=','data:image/jpeg;base64,','data:image/png;base64,AA==\n',undefined])assert.equal(discoveryImage({image}),'');
 assert.equal(discoveryImage({image:'https://example.com/image.jpg'},{defaultBackground:{image}}),image);
});

test('added discovery containers require absolute folder paths and reject unsafe paths',()=>{
 for(const path of ['C:/Games','/home/pilot/games',String.raw`\\server\games`])assert.equal(discoveryPathError(path),'');
 for(const path of ['', '  ', 'relative/game.exe','C:/Games\nBad'])assert.ok(discoveryPathError(path));
});
test('new catalogue starts empty and arbitrary discovery ids validate independently of membership',()=>{
 const games=modules.get('./games');assert.equal(games.getGameCatalogue().length,0);
 for(const id of ['steam-123','local-flight-sim','dcs','a'.repeat(96)])assert.equal(games.isGameId(id),true);
 for(const id of ['Bad','bad/id','a'.repeat(97),'',null])assert.equal(games.isGameId(id),false);
});

test('first scan can explicitly merge two pending unknown titles before either is saved',()=>{
 const entries=[{id:'steam',gameId:'steam-flight',name:'Flight Simulator',action:'add'},{id:'disk',gameId:'disk-flight',name:'FlightSim',action:'add'},{id:'duplicate',gameId:'steam-flight',name:'Duplicate source',action:'update'},{id:'removed',gameId:'removed-flight',name:'Removed',action:'remove'}];
 assert.deepEqual(plain(discoveryMatchOptions([],entries,entries[1])),[{id:'steam-flight',name:'Flight Simulator'}]);
 assert.deepEqual(plain(discoveryMatchOptions([{id:'saved-flight',name:'Saved title'},{id:'steam-flight',name:'Saved name'}],entries,entries[1])),[{id:'saved-flight',name:'Saved title'},{id:'steam-flight',name:'Saved name'}]);
 const actions=discoveryActions(entries,{disk:{gameId:'steam-flight'}});
 assert.equal(actions.find(action=>action.id==='disk').gameId,'steam-flight');
 assert.equal(actions.find(action=>action.id==='disk').selected,true);
 assert.equal(actions.find(action=>action.id==='steam').selected,true);
});
