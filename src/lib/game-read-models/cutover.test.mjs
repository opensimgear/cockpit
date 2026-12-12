import test from 'node:test';
import assert from 'node:assert/strict';
import {load} from './test-fixture.mjs';

test('observed catalogue ownership blocks command receipts while direct updates remain available',async()=>{
  const games=await load('../games');
  const catalogue=id=>[{id,name:id,installed:true,launchSupported:true}];
  games.updateGameCatalogue(catalogue('baseline'));
  assert.equal(games.getGameCatalogue()[0].id,'baseline');
  const release=games.claimObservedGameCatalogue();
  try{
    games.updateCommandGameCatalogue(catalogue('stale-command'));
    assert.equal(games.getGameCatalogue()[0].id,'baseline');
    games.updateGameCatalogue(catalogue('manual'));
    assert.equal(games.getGameCatalogue()[0].id,'manual');
  }finally{release();}
  games.updateCommandGameCatalogue(catalogue('command-after-release'));
  assert.equal(games.getGameCatalogue()[0].id,'command-after-release');
});
