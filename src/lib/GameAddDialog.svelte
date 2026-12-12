<script lang="ts">
  import { showDialog } from './dialog';
  import Icon from './Icon.svelte';
  import Button from './Button.svelte';
  import {pickGameExecutable,pickGameImage,pickGameIntegrationFolder} from './gateway';
  import {gameAddError,gameAddRequest,gameDisplayPath,gameExecutableDisplayPath,type GameRequest,type GamesState} from './games';
  let {busy=false,request,close,added}:{busy?:boolean;request:(value:GameRequest)=>Promise<GamesState|false>;close:()=>void;added:(value:GamesState)=>void}=$props();
  let root=$state(''),executable=$state(''),name=$state(''),imagePath=$state(''),image=$state(''),pending=$state(false),error=$state('');
  const invalid=$derived(gameAddError(name,root,executable));
  const folderName=(value:string)=>value.replace(/[\\/]+$/,'').split(/[\\/]/).pop()??'';
  function setRoot(value:string){if(root===value)return;if(!name||name===folderName(root))name=folderName(value);root=value;executable='';error='';}
  async function browse(kind:'root'|'executable'|'image'){
    if(busy||pending)return;pending=true;error='';
    try{
      if(kind==='root'){const value=await pickGameIntegrationFolder('game',root);if(value)setRoot(value);}
      else if(kind==='executable'){const value=await pickGameExecutable('',executable||root);if(value)executable=value;}
      else{const value=await pickGameImage(imagePath);if(value){const result=await request({command:'game_background_preview',path:value});if(!result||result.error||!result.backgroundPreview?.image)throw new Error(result&&result.error||'The image could not be loaded.');imagePath=value;image=result.backgroundPreview.image;}}
    }catch(cause){error=cause instanceof Error?cause.message:String(cause);}finally{pending=false;}
  }
  async function add(){
    if(busy||pending)return;const validation=gameAddError(name,root,executable);if(validation){error=validation;return;}pending=true;error='';
    try{const result=await request(gameAddRequest(name,root,executable,imagePath));if(!result||result.error||!result.addedGameId)throw new Error(result&&result.error||'The game was not added. Try again.');added(result);}
    catch(cause){error=cause instanceof Error?cause.message:String(cause);}finally{pending=false;}
  }
</script>

<dialog class="add-dialog" aria-labelledby="add-game-title" oncancel={event=>{event.preventDefault();if(!pending&&!busy)close();}} {@attach showDialog}>
  <h2 id="add-game-title">Add game</h2><p>Choose a game folder and its executable, then give it a name and image.</p>
  <form onsubmit={event=>{event.preventDefault();void add();}}>
    <label>Root folder<div class="path-row"><input class="text-input" aria-label="Game root folder" value={gameDisplayPath(root)} oninput={event=>setRoot(event.currentTarget.value)} disabled={busy||pending} placeholder="Choose the game folder" required/><Button icon="folder" aria-label="Choose game folder" disabled={busy||pending} onclick={()=>browse('root')}>Browse</Button></div></label>
    <label>Executable<div class="path-row"><input class="text-input" aria-label="New game executable" value={gameExecutableDisplayPath(executable,root)} oninput={event=>executable=event.currentTarget.value} disabled={busy||pending||!root} placeholder="Choose its executable" required/><Button icon="folder" aria-label="Choose new game executable" disabled={busy||pending||!root} onclick={()=>browse('executable')}>Browse</Button></div></label>
    <label>Name<input class="text-input" aria-label="New game name" bind:value={name} maxlength="80" disabled={busy||pending} required/></label>
    <div class="image-row"><div class="image-preview" aria-label="New game image preview">{#if image}<img src={image} alt="Selected game background"/>{:else}<Icon name="gamepad" size={32}/>{/if}</div><div><Button icon="image" disabled={busy||pending} onclick={()=>browse('image')}>Upload image</Button><p>Optional. You can adjust it after adding the game.</p>{#if imagePath}<Button variant="text" icon="trash" disabled={busy||pending} onclick={()=>{imagePath='';image='';}}>Remove image</Button>{/if}</div></div>
    {#if error||executable&&invalid}<p class="error" role="alert">{error||invalid}</p>{/if}
    <div class="dialog-actions"><Button icon="close" disabled={busy||pending} onclick={close}>Cancel</Button><Button variant="primary" type="submit" icon="plus" disabled={busy||pending||!!invalid}>{pending?'Adding…':'Add'}</Button></div>
  </form>
</dialog>

<style>
  .add-dialog{--dialog-width:620px}form{display:grid;gap:18px}label{display:grid;gap:7px;color:var(--soft)}.path-row{display:flex;gap:8px;min-width:0}.path-row input{flex:1}.path-row :global(button){flex-shrink:0}.image-row{display:flex;gap:16px;align-items:center}.image-preview{position:relative;display:grid;place-items:center;width:160px;aspect-ratio:16/9;flex-shrink:0;overflow:hidden;border:1px solid var(--line);border-radius:6px;background:var(--surface-raised);color:var(--muted)}.image-preview img{width:100%;height:100%;object-fit:cover}.image-row p{margin:8px 0;color:var(--muted)}.error{margin:0;color:var(--danger)}@media(max-width:500px){.image-row{align-items:start;flex-direction:column}}
</style>
