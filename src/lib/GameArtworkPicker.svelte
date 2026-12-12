<script lang="ts">
  import Button from './Button.svelte';
  import {gameImage,gameImageSource,resolveGameImage} from './game-read-models/image';
  import Icon from './Icon.svelte';
  import {gatewayRequest} from './gateway';
  import type {Game, GameCrop, GameArtworkOption} from './games';
  let {game,current,currentCrop,selected='',disabled=false,selecting,choose}:{game:Game;current:string;currentCrop?:GameCrop;selected?:string;disabled?:boolean;selecting:(value:boolean)=>void;choose:(image:string,crop?:GameCrop)=>void}=$props();
  let items=$state<GameArtworkOption[]>([]),loading=$state(true),pending=$state(false),error=$state(''),selectedId=$state('');
  const gameId=$derived(game.id);
  let disposed=false;
  let generation=0;
  let imageController=new AbortController();
  async function load(id:string){
    const requestGeneration=++generation;
    loading=true;error='';
    try{
      const result=await gatewayRequest({command:'game_artwork_list',gameId:id,limit:64});
      if(!result.gameArtwork?.items)throw new Error('Library images could not be loaded.');
      if(!disposed&&requestGeneration===generation)items=result.gameArtwork.items;
    }catch(cause){if(!disposed&&requestGeneration===generation)error=cause instanceof Error?cause.message:String(cause);}
    finally{if(!disposed&&requestGeneration===generation)loading=false;}
  }
  $effect(()=>{disposed=false;void load(gameId);return()=>{disposed=true;generation++;imageController.abort();selecting(false);pending=false;};});
  async function selectCurrent(image:string,crop?:GameCrop){
    if(pending||disabled)return;pending=true;selecting(true);error='';imageController.abort();imageController=new AbortController();const signal=imageController.signal;
    try{const source=await resolveGameImage(image,signal);if(!disposed&&!signal.aborted){selectedId='';choose(source,crop);}}
    catch(cause){if(!disposed&&!signal.aborted)error=cause instanceof Error?cause.message:String(cause);}
    finally{if(!disposed&&!signal.aborted){pending=false;selecting(false);}}
  }
  async function select(item:GameArtworkOption){
    if(pending||disabled)return;pending=true;selecting(true);error='';const requestGeneration=generation;imageController.abort();imageController=new AbortController();const signal=imageController.signal;
    try{
      const result=await gatewayRequest({command:'game_artwork_preview',gameId:game.id,artworkId:item.id});
      if(!result.gameArtwork?.image)throw new Error('This library image could not be loaded.');
      const image=await resolveGameImage(result.gameArtwork.image,signal);
      if(!disposed&&!signal.aborted&&generation===requestGeneration){selectedId=item.id;choose(image);}
    }catch(cause){if(!disposed&&!signal.aborted&&generation===requestGeneration)error=cause instanceof Error?cause.message:String(cause);}
    finally{if(!disposed&&!signal.aborted&&generation===requestGeneration){pending=false;selecting(false);}}
  }
</script>

<section class="artwork-picker" aria-label="Library artwork" aria-busy={loading||pending}>
  <p>Choose artwork, then move and scale the tile frame below.</p>
  <div class="artwork-grid">
    {#if current}<button class="artwork-option" class:selected={selected===current} aria-pressed={selected===current} disabled={disabled||pending} onclick={()=>selectCurrent(current,currentCrop)}><img src={gameImageSource(current)} use:gameImage={current} alt=""/><span><Icon name="image" size={14}/>Current image</span></button>{/if}
    {#if game.background&&game.defaultBackground?.image&&game.defaultBackground.image!==current}<button class="artwork-option" class:selected={selected===game.defaultBackground.image} aria-pressed={selected===game.defaultBackground.image} disabled={disabled||pending} onclick={()=>selectCurrent(game.defaultBackground!.image,game.defaultBackground!.crop)}><img src={gameImageSource(game.defaultBackground.image)} use:gameImage={game.defaultBackground.image} alt=""/><span><Icon name="image" size={14}/>Default image</span></button>{/if}
    {#each items as item (item.id)}<button data-artwork-id={item.id} class="artwork-option" class:selected={selectedId===item.id} aria-pressed={selectedId===item.id} disabled={disabled||pending} onclick={()=>select(item)}><img src={gameImageSource(item.image)} use:gameImage={item.image} alt="" loading="lazy"/><span><Icon name="image" size={14}/>{item.label}</span></button>{/each}
  </div>
  {#if loading}<p role="status">Loading library images…</p>{:else if !items.length&&!error}<p>No additional artwork is available in this library cache. You can also choose an image from disk or a URL.</p>{/if}
  {#if pending}<p role="status">Loading selected image…</p>{/if}
  {#if error}<div class="artwork-error" role="alert">{error}<Button icon="refresh" disabled={loading||pending||disabled} onclick={()=>load(gameId)}>Retry</Button></div>{/if}
</section>

<style>
  .artwork-picker{min-width:0}.artwork-picker p{font-size:var(--ui-text-size);color:var(--muted);line-height:var(--ui-line-height);margin:0 0 12px}.artwork-grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(140px,1fr));gap:10px;max-height:260px;overflow:auto;padding:2px}.artwork-option{display:flex;flex-direction:column;gap:8px;min-width:0;text-align:left;padding:7px;background:var(--surface-raised);color:var(--text);border:1px solid var(--line);border-radius:6px}.artwork-option:hover,.artwork-option:focus-visible,.artwork-option.selected{border-color:var(--accent);outline-color:var(--accent)}.artwork-option img{width:100%;height:88px;object-fit:contain;background:var(--bg);border-radius:3px}.artwork-option span{display:flex;align-items:center;gap:6px;font-size:var(--ui-text-size);line-height:1.4;overflow-wrap:anywhere}.artwork-option span :global(svg){flex-shrink:0}.artwork-error{display:flex;align-items:center;gap:12px;color:var(--danger);font-size:var(--ui-text-size);margin-top:12px}
</style>
