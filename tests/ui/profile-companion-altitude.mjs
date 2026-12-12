import {writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {compileWidget} from '../../packages/widget-compiler/src/compiler.ts';
import {createToggleSource} from '../../packages/widget-compiler/src/seeds.ts';
import {compileDcsTextPanel} from './dcs-text-panel-fixture.mjs';
import {verifiedServerKey} from './native/browser-trust.mjs';

export async function launchAltitudeBrowser(chromium,{browserUrl,certificatePem}){
  if(!['127.0.0.1','localhost'].includes(new URL(browserUrl).hostname))throw Error('Expected a loopback test listener');
  const pin=await verifiedServerKey(browserUrl,certificatePem);
  return chromium.launch({
    headless:true,executablePath:process.env.OSG_CHROMIUM_EXECUTABLE,channel:process.env.OSG_BROWSER_CHANNEL,
    args:['--ignore-certificate-errors-spki-list='+pin],
  });
}

// The Rust test publishes the same validated artifact that supplies the pixel
// oracle. Neither the browser's inputs nor native feedback are injected here.
export async function compileAltitudeProof(directory,withPreset=false){
  const preset=await compileWidget(createToggleSource(),{motion:false,audio:false});
  const fixture=await compileDcsTextPanel('altitude-proof',{
    title:withPreset?'Authored altitude presets':'DCS-BIOS altitude protocol fixture',preset,
    presetLabel:withPreset?'Authored altitude: 9000 / 12000 ft':'Independent panel input',
  });
  await writeFile(join(directory,'altitude-publication.json'),JSON.stringify(fixture.upload),{flag:'wx'});
  return fixture;
}

export async function observeAltitude(page,expect,fixture){
  const active=()=>expect(page.getByText('Connected · panel active',{exact:true})).toBeVisible({timeout:15000});
  await active();
  await page.getByText('Feedback provenance',{exact:true}).click();
  const row=widget=>page.locator('[data-feedback-channel="'+fixture.feedback[widget].channelId+'"]');
  const view=()=>page.evaluate(async()=>{
    const hashes=await Promise.all(['dcs-altitude-text','dcs-altitude-indicator'].map(async id=>{
      const canvas=document.querySelector('[data-artifact-id="'+id+'"] canvas');
      if(!canvas)return null;
      const rgba=canvas.getContext('2d').getImageData(0,0,canvas.width,canvas.height).data;
      const digest=new Uint8Array(await crypto.subtle.digest('SHA-256',rgba));
      return [...digest].map(byte=>byte.toString(16).padStart(2,'0')).join('');
    }));
    return {hashes,status:document.querySelector('.toolbar')?.textContent,
      provenance:[...document.querySelectorAll('[data-feedback-channel]')].map(node=>node.textContent)};
  });
  const pixels=async(text,lit)=>{
    const expected=await fixture.expectedPixels(text,lit);
    await expect.poll(async()=>(await view()).hashes).toEqual(expected);
  };
  const safe=()=>pixels('',false);
  const low=async()=>{
    await active();
    await expect(row('warning')).toContainText(/Freshness: (Fresh|Aging)/);
    await expect(row('altitude')).toContainText(/Freshness: (Unknown|No sample)/);
    await safe();
  };
  const high=async(text='ALT 3048.0 m')=>{
    await active();
    await pixels(text,true);
    for(const channel of ['warning','altitude']){
      await expect(row(channel)).toContainText('Stage: Local');
      await expect(row(channel)).toContainText('Source: host');
      await expect(row(channel)).toContainText(/Freshness: (Fresh|Aging)/);
    }
  };
  return {active,view,row,low,high,safe};
}
