import {mkdir,writeFile} from 'node:fs/promises';
import {resolve} from 'node:path';
import {until} from '../../../scripts/reactive/cdp.mjs';
import {redactDiagnostic} from '../native/browser-trust.mjs';

export async function openNewPanel(page,browser){
  // Native receipts measured repeated 4.5–5 s workspace operations. Preserve a
  // bounded readiness check without extending unrelated observation deadlines.
  const budgetMs=browser?15000:45000,started=performance.now();
  try{
    await until(()=>page.evaluate(`(()=>{
      const button=[...document.querySelectorAll('section[aria-label="Panels"] button')]
        .find(node=>node.textContent.trim()==='New');
      if(!button||button.disabled)return false;button.click();return true;
    })()`),Boolean,budgetMs);
    console.log(JSON.stringify({panelWorkspaceReady:true,transport:browser?'browser':'native',waitMs:performance.now()-started,budgetMs}));
  }catch(error){
    const directory=resolve('.tmp/navigation-workspace-'+(browser?'browser':'native'),String(Date.now()));await mkdir(directory,{recursive:true});
    const dom=await page.evaluate(`({text:document.body.innerText,buttons:[...document.querySelectorAll('section[aria-label="Panels"] button')]
      .map(node=>({text:node.textContent.trim(),disabled:node.disabled}))})`).catch(()=>null);
    await writeFile(resolve(directory,'failure.json'),redactDiagnostic(JSON.stringify({error:String(error),budgetMs,waitMs:performance.now()-started,dom},null,2)));
    console.log(JSON.stringify({workspaceFailureDirectory:directory}));throw error;
  }
}
