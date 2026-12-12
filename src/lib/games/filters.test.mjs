import assert from 'node:assert/strict';
import test from 'node:test';
import { emptyGameListFilters, filterGameList, filterGamesByTag, tagError, gameListLibraries, UNTAGGED_TAG_FILTER } from './filters.ts';

const librarySource=client=>({client,appId:client==='steam'?'123':'fixture',installPath:'C:/Games/Fixture'});
const games=[
  {id:'sim',name:'Integrated simulator',tagIds:['simulation','flight'],provider:'dcs-bios',source:'steam',installations:[{source:'steam',sources:[librarySource('steam'),librarySource('disk')]},{source:'disk'}]},
  {id:'racer',name:'Racing game',tagIds:['racing'],source:'epic'},
  {id:'local',name:'Local game',source:'local'},
  {id:'other',name:'Other integrated game',provider:'x-plane',source:'steam'},
];
const ids=filters=>filterGameList(games,{...emptyGameListFilters(),...filters}).map(game=>game.id).join(',');

test('empty game filters include all games and selections combine within and across groups',()=>{
  assert.equal(ids({}),'sim,racer,local,other');
  assert.equal(ids({tags:['simulation','racing']}),'sim,racer');
  assert.equal(ids({tags:['flight']}),'sim');
  assert.equal(ids({tags:['flight',UNTAGGED_TAG_FILTER]}),'sim,local,other');
  assert.equal(ids({tags:[UNTAGGED_TAG_FILTER]}),'local,other');
  assert.equal(ids({libraries:['epic','disk']}),'sim,racer,local');
  assert.equal(ids({integrations:['available']}),'sim,other');
  assert.equal(ids({integrations:['unavailable']}),'racer,local');
  assert.equal(ids({integrations:['available','unavailable']}),'sim,racer,local,other');
  assert.equal(ids({tags:['simulation','racing'],libraries:['steam'],integrations:['available']}),'sim');
  assert.equal(ids({libraries:['epic'],integrations:['available']}),'');
  assert.equal(filterGameList([{id:'empty',name:'Empty tags',tagIds:[]}],{...emptyGameListFilters(),tags:[UNTAGGED_TAG_FILTER]}).length,1);
  const first=emptyGameListFilters(),second=emptyGameListFilters();first.tags.push('simulation');assert.equal(second.tags.length,0);
});

test('name search ignores case and surrounding whitespace and combines with other filters',()=>{
  assert.equal(ids({name:'  INTEGRATED  '}),'sim,other');
  assert.equal(ids({name:'game'}),'racer,local,other');
  assert.equal(ids({name:'integrated',tags:['flight'],libraries:['steam'],integrations:['available']}),'sim');
  assert.equal(ids({name:'integrated',tags:['racing']}),'');
  assert.equal(ids({name:'not installed here'}),'');
  assert.equal(ids({name:'   '}),'sim,racer,local,other');
  assert.equal(emptyGameListFilters().name,'');
});

test('library options cover every installation without treating a supplemental disk observation as a local copy',()=>{
  const list=[...games,{id:'missing',name:'No source'},{id:'shared',name:'Shared path',installations:[{source:'steam',sources:[librarySource('steam'),librarySource('epic'),librarySource('disk')]}]},{id:'manual',name:'Manual',source:'manual'},{id:'standalone',name:'Standalone',source:'standalone'}];
  assert.equal(gameListLibraries(list).map(option=>option.label).join(','),'Epic Games,Local,Steam');
  const shared=list.slice(5,6);assert.equal(filterGameList(shared,{...emptyGameListFilters(),libraries:['disk']}).length,0);
  assert.equal(filterGameList(shared,{...emptyGameListFilters(),libraries:['epic']}).length,1);
  assert.equal(filterGameList(list.slice(4,5),{...emptyGameListFilters(),libraries:['disk']}).length,1);
  assert.equal(gameListLibraries([]).length,0);
});

test('tag facets distinguish the real untagged ID from the virtual no-tags choice',()=>{
  const catalogue=[{id:'tagged',tagIds:['untagged']},{id:'empty',tagIds:[]}];
  assert.equal(filterGameList(catalogue,{...emptyGameListFilters(),tags:['untagged']}).map(game=>game.id).join(','),'tagged');
  assert.equal(filterGameList(catalogue,{...emptyGameListFilters(),tags:[UNTAGGED_TAG_FILTER]}).map(game=>game.id).join(','),'empty');
});

test('tag limits count Unicode characters and reject names that collide after normalization', () => {
  const fullName = '🌕'.repeat(48);
  const tags = Object.fromEntries(Array.from({ length: 127 }, (_, i) => [i, 'Library ' + i]));
  assert.equal(tagError({ ...tags, moon: fullName }), '');
  assert.match(tagError({ moon: fullName + 's' }), /48/);
  assert.match(tagError({ ...tags, duplicate: '  LIBRARY 63 ' }), /distinct/);
  assert.match(tagError({ ...tags, first: 'Extra', second: 'Overflow' }), /128/);
});

test('filtering by one tag preserves game order and distinguishes the virtual untagged choice', () => {
  const rows = [...games, { id: 'plain', name: 'No tags', tagIds: [] }];
  assert.deepEqual(filterGamesByTag(rows, '').map(game => game.id), ['sim', 'racer', 'local', 'other', 'plain']);
  assert.deepEqual(filterGamesByTag(rows, 'flight').map(game => game.id), ['sim']);
  assert.deepEqual(filterGamesByTag(rows, UNTAGGED_TAG_FILTER).map(game => game.id), ['local', 'other', 'plain']);
  assert.deepEqual(filterGamesByTag(rows, 'removed'), []);
});

test('unknown libraries keep their original names while duplicate installation sources collapse', () => {
  const row = { id: 'flight', name: 'Flight', installations: [
    { source: 'Example', sources: [librarySource('Example'), librarySource('disk')] },
    { source: 'Example' },
  ] };
  assert.deepEqual(gameListLibraries([row]), [{ value: 'Example', label: 'Example' }]);
});
