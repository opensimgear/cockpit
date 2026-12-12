// Invoked by the browser_feedback Rust integration test. The browser pairs
// with a disposable loopback Hub, using the same TLS and worker path as users.
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {once} from 'node:events';
import {createInterface} from 'node:readline';
import {setTimeout as delay} from 'node:timers/promises';
import {redactDiagnostic, verifiedServerKey} from './native/browser-trust.mjs';

const {chromium}=createRequire(import.meta.url)(process.env.OSG_PLAYWRIGHT_MODULE??'playwright');
const input=createInterface({input:process.stdin});
const messages=input[Symbol.asyncIterator]();
async function host(action) {
  process.stdout.write(action+'\n');
  assert.equal((await messages.next()).value,'ok',action);
}

async function run() {
  const {url,certificate,secret}=JSON.parse((await messages.next()).value);
  assert.equal(new URL(url).hostname,'127.0.0.1');
  const pin=await verifiedServerKey(url,certificate);
  const browser=await chromium.launch({
    headless:true, executablePath:process.env.OSG_CHROMIUM_EXECUTABLE,
    args:['--ignore-certificate-errors-spki-list='+pin],
  });
  try {
    const page=await browser.newPage();
    page.setDefaultTimeout(10000);
    const errors=[];
    page.on('pageerror',error=>errors.push(redactDiagnostic(error)));
    await page.goto(url+'#pair='+secret);
    await page.waitForFunction(()=>localStorage.getItem('osg-browser-credential-v2')!==null);
    await host('assign');
    await page.getByText('Connected · panel active',{exact:true}).waitFor();
    await page.locator('summary').filter({hasText:'Feedback provenance'}).click();
    const row=page.locator('[data-feedback-channel="toggle_out_confirmation"]');
    await row.waitFor();
    await row.evaluate(element=>{
      window.observedStages=[];
      new MutationObserver(()=>window.observedStages.push(element.textContent))
        .observe(element,{subtree:true,childList:true,characterData:true});
    });
    await page.locator('button.compiled-hit').click();
    await host('press');

    // Pause just the renderer. The production SharedWorker must deliver
    // neutral input while the document cannot handle or acknowledge frames.
    const cdp=await page.context().newCDPSession(page);
    await cdp.send('Debugger.enable');
    const paused=once(cdp,'Debugger.paused');
    const resumed=page.evaluate(()=>{debugger;});
    await paused;
    try {
      await host('delayed');
      await Promise.all([delay(1300),host('release')]);
    } finally {
      await cdp.send('Debugger.resume');
      await resumed;
      await cdp.detach();
    }
    await row.getByText('Stage: Historical simulator confirmation',{exact:true}).waitFor();
    const stages=await page.evaluate(()=>window.observedStages);
    assert.ok(stages.length>0);
    assert.ok(!stages.some(text=>text.includes('Stage: Simulator confirmed')),
      'Delayed feedback briefly looked current after the page resumed');
    await host('fresh');
    await row.getByText('Stage: Simulator confirmed',{exact:true}).waitFor();
    await row.getByText('Stage: Historical simulator confirmation',{exact:true}).waitFor();
    assert.deepEqual(errors,[]);
  } finally {
    await browser.close();
  }
}

const timeout=setTimeout(()=>{console.error('Browser feedback acceptance timed out');process.exit(1);},45000);
try {
  await run();
} catch(error) {
  console.error(redactDiagnostic(error.stack??error));
  process.exitCode=1;
} finally {
  clearTimeout(timeout);
  input.close();
}
