<script lang="ts">
  import { showDialog } from './dialog';
  import Button from './Button.svelte';
  import {gameImage,gameImageSource,resolveGameImage} from './game-read-models/image';
  import Icon from './Icon.svelte';
  import GameArtworkPicker from './GameArtworkPicker.svelte';
  import {pickGameImage} from './gateway';
  import {resolveGameArtwork} from './game-artwork';
  import {cropImageStyle} from './game-background-crop';
  import GameBackgroundCropDialog from './GameBackgroundCropDialog.svelte';
  import type {Game,GameCrop,GameRequest,GamesState} from './games';
  let {game,busy=false,request}:{game:Game;busy?:boolean;request:(value:GameRequest)=>Promise<GamesState|false>}=$props();
  let formOpen=$state(false),libraryPending=$state(false);
  let path=$state(''),url=$state(''),source=$state<'library'|'disk'|'url'>('library'),pending=$state(false),error=$state(''),editor=$state<{image:string;crop?:GameCrop;positionX?:number;positionY?:number}|null>(null);
  const art=$derived(resolveGameArtwork(game));
  let previewController=new AbortController();
  $effect(()=>{game.id;return()=>previewController.abort();});
  function beginPreview(){previewController.abort();previewController=new AbortController();return previewController.signal;}
  async function save(value:GameRequest){
    if(pending||busy||libraryPending)return;pending=true;error='';
    try{const result=await request(value);if(!result||result.error)throw new Error(result&&result.error||'The tile background was not saved.');path='';url='';editor=null;formOpen=false;}
    catch(cause){error=cause instanceof Error?cause.message:String(cause);}finally{pending=false;}
  }
  async function load(){
    if(pending||busy)return;pending=true;error='';const signal=beginPreview();
    try{const result=await request({command:'game_background_preview',...(source==='disk'?{path:path.trim()}:{url:url.trim()})});if(!result||result.error||!result.backgroundPreview?.image)throw new Error(result&&result.error||'The image could not be loaded.');const image=await resolveGameImage(result.backgroundPreview.image,signal);if(!signal.aborted)editor={image};}
    catch(cause){if(!signal.aborted)error=cause instanceof Error?cause.message:String(cause);}finally{if(!signal.aborted)pending=false;}
  }
  async function browse(){
    if(pending||busy)return;pending=true;error='';
    try{const chosen=await pickGameImage(path);if(chosen)path=chosen;}
    catch(cause){error=cause instanceof Error?cause.message:String(cause);}finally{pending=false;}
  }
  async function selectArtwork(sourceImage:string,crop?:GameCrop){
    if(pending||busy||!sourceImage)return;error='';
    const positionX=sourceImage===art.image?art.positionX:50,positionY=sourceImage===art.image?art.positionY:50;
    pending=true;const signal=beginPreview();
    try{
      sourceImage=await resolveGameImage(sourceImage,signal);if(signal.aborted)return;
      if(sourceImage.startsWith('data:image/jpeg;base64,')){editor={image:sourceImage,crop,positionX,positionY};return;}
      const image=new Image();image.src=sourceImage;await image.decode();if(signal.aborted)return;let size=640,data='';
      do{const ratio=Math.min(1,size/Math.max(image.naturalWidth,image.naturalHeight)),canvas=document.createElement('canvas');canvas.width=Math.max(1,Math.round(image.naturalWidth*ratio));canvas.height=Math.max(1,Math.round(image.naturalHeight*ratio));const context=canvas.getContext('2d');if(!context)throw new Error('Image previews are unavailable.');context.drawImage(image,0,0,canvas.width,canvas.height);data=canvas.toDataURL('image/jpeg',.68);size=Math.floor(size*.75);}while(data.length>16407&&size>=48);
      if(data.length>16407)throw new Error('This image cannot fit its preview budget.');editor={image:data,crop,positionX,positionY};
    }catch(cause){if(!signal.aborted)error=cause instanceof Error?cause.message:String(cause);}finally{if(!signal.aborted)pending=false;}
  }
  function position(){return selectArtwork(art.image,art.crop);}
</script>
<section class="background-settings" aria-label="Tile background">
  <div class="background-preview" aria-label="Game tile preview">{#if art.image}{#key art.image}<img src={gameImageSource(art.image)} use:gameImage={art.image} alt="" style={cropImageStyle(art.crop)} style:object-position={`${art.positionX}% ${art.positionY}%`}/>{/key}{/if}</div>
  <Button icon="image" disabled={busy||pending||libraryPending} onclick={()=>{formOpen=true;source='library';error='';void position();}}>Update image</Button>
</section>
{#if formOpen}
  <dialog class="image-form" aria-labelledby="update-background-title" oncancel={event=>{event.preventDefault();if(!pending&&!libraryPending){formOpen=false;editor=null;error='';}}} {@attach showDialog}>
    <h2 id="update-background-title">Update tile background</h2><p>Choose artwork from your library, disk or a URL, then align the tile frame.</p>
    <div class="background-fields">
      <div class="source-options" aria-label="Background image source">
        <Button icon="image" aria-pressed={source==='library'} disabled={pending||busy||libraryPending} onclick={()=>source='library'}>From library</Button>
        <Button icon="folder" aria-pressed={source==='disk'} disabled={pending||busy||libraryPending} onclick={()=>source='disk'}>From disk</Button>
        <Button icon="link" aria-pressed={source==='url'} disabled={pending||busy||libraryPending} onclick={()=>source='url'}>From URL</Button>
        <Button icon="refresh" disabled={busy||pending||libraryPending||!game.background} onclick={()=>save({command:'game_background_save',gameId:game.id,path:null})}>Reset to default</Button>
      </div>
      {#if source==='library'}<GameArtworkPicker {game} current={art.image} currentCrop={art.crop} selected={editor?.image} disabled={pending||busy} selecting={value=>libraryPending=value} choose={selectArtwork}/>{:else if source==='disk'}<label>Image path<div class="path-row"><input class="text-input" aria-label="Tile background image path" bind:value={path} disabled={busy||pending||libraryPending} placeholder="Choose a PNG, JPEG or WebP image"/><Button icon="folder" disabled={busy||pending||libraryPending} onclick={browse}>Browse</Button></div></label>{:else}<label>Image URL<input class="text-input" aria-label="Tile background image URL" type="url" bind:value={url} disabled={busy||pending||libraryPending} placeholder="https://example.com/background.jpg"/></label>{/if}
      <p>Images are copied into Cockpit when you save. Moving the file or changes to the URL will not affect the saved background.</p>
      {#if error&&!editor}<p class="background-error" role="alert">{error}</p>{/if}
      <div class="dialog-actions">{#if !editor}<Button icon="close" disabled={pending||libraryPending} onclick={()=>{formOpen=false;error='';}}>Cancel</Button>{/if}{#if source!=='library'}<Button icon="image" variant="primary" disabled={busy||pending||!(source==='disk'?path.trim():url.trim())} onclick={load}>{pending?'Loading…':'Use image'}</Button>{/if}</div>
    </div>
    {#if editor}{#key editor}<GameBackgroundCropDialog image={editor.image} initialCrop={editor.crop} positionX={editor.positionX??art.positionX} positionY={editor.positionY??art.positionY} pending={pending||libraryPending} {error} close={()=>{editor=null;formOpen=false;error='';}} save={crop=>void save({command:'game_background_save',gameId:game.id,imageData:editor!.image,crop})}/>{/key}{/if}
  </dialog>
{/if}


<style>
  .background-settings{min-width:0;display:grid;gap:12px;align-self:start}.background-preview{position:relative;aspect-ratio:16/9;overflow:hidden;border-radius:8px;background:linear-gradient(135deg,var(--accent-bg),var(--surface-raised));border:1px solid var(--line)}.background-preview img{width:100%;height:100%;object-fit:cover}.image-form{--dialog-width:1000px}.background-fields{display:grid;gap:18px;min-width:0}label{display:grid;gap:7px;color:var(--soft)}.path-row{display:flex;gap:8px;min-width:0}.path-row input{flex:1}.path-row :global(button){flex-shrink:0}.source-options{display:flex;gap:10px;flex-wrap:wrap}.dialog-actions{margin-top:8px}.background-fields p{color:var(--muted)}.background-fields .background-error{color:var(--danger)}
</style>
