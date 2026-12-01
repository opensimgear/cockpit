import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {randomUUID} from 'node:crypto';
import {mkdir, mkdtemp, readFile, realpath, rename, rm, writeFile} from 'node:fs/promises';
import {homedir, release} from 'node:os';
import {join, resolve} from 'node:path';
import {createInterface} from 'node:readline';
import {Readable} from 'node:stream';
import {createServer} from 'vite';

assert.equal(process.platform,'darwin');
assert.equal(process.env.RUNNER_ENVIRONMENT,'github-hosted','Use a disposable GitHub-hosted Mac');
const key=randomUUID(), route='/__autostart_'+key;
await mkdir('.tmp',{recursive:true});
const scratch=await mkdtemp(join(await realpath('.tmp'),'cockpit-autostart-'));
const uri='cockpit://observations/settings.autostart';
const origin='http://127.0.0.1:1420';
const receipt=Promise.withResolvers();
const abort=new AbortController();
let file, ownsFile=false, frames, child, server;
const transitions=[];
let lastHash;
const planned=['open','create','replace','remove','create','remove','done'];
const plist=revision=>`<?xml version="1.0"?><plist version="1.0"><dict><key>Label</key><string>qualification.${key}.${revision}</string><key>Disabled</key><true/></dict></plist>`;
async function observe(enabled) {
  for (;;) {
    const {value,done}=await frames.next();
    assert.ok(!done,'MCP observation stream ended');
    if (!value.startsWith('data:')) continue;
    const message=JSON.parse(value.slice(5));
    if (message.method==='notifications/subscriptions/acknowledged' && !transitions.length) continue;
    assert.equal(message.method,'notifications/resources/updated');
    assert.equal(message.params.uri,uri);
    const frame=message.params._meta['opensimgear.com/observation'];
    assert.notEqual(frame.kind,'loss',JSON.stringify(frame));
    if (frame.payload.enabled===null && !transitions.length) continue;
    assert.equal(frame.payload.enabled,enabled);
    assert.equal(frame.payload.error,null);
    assert.match(frame.payload.registrationHash,/^sha256:[a-f0-9]{64}$/);
    assert.doesNotMatch(JSON.stringify(frame.payload),/qualification\.|LaunchAgents|<plist/);
    assert.notEqual(frame.payload.registrationHash,lastHash,'Exact registration changes must publish a new fingerprint');
    lastHash=frame.payload.registrationHash;
    transitions.push(enabled);
    return;
  }
}
async function action(data) {
  if(data.action==='failed') throw Error(data.error);
  assert.equal(data.action,planned.shift());
  switch(data.action) {
    case 'open': {
      const {productName}=JSON.parse(await readFile('src-tauri/tauri.conf.json','utf8'));
      assert.equal(productName,'OpenSimGear Cockpit');
      const endpoint=new URL(data.endpoint);
      assert.equal(endpoint.hostname,'127.0.0.1');
      assert.equal(endpoint.protocol,'http:');
      assert.equal(endpoint.pathname,'/mcp');
      const version='2026-07-28';
      const res=await fetch(endpoint,{method:'POST',signal:abort.signal,headers:{
        Authorization:'Bearer '+data.token,Accept:'application/json, text/event-stream','Content-Type':'application/json',
        'MCP-Protocol-Version':version,'Mcp-Method':'subscriptions/listen',
      },body:JSON.stringify({jsonrpc:'2.0',id:key,method:'subscriptions/listen',params:{notifications:{resourceSubscriptions:[uri]},
        _meta:{'io.modelcontextprotocol/protocolVersion':version,'io.modelcontextprotocol/clientInfo':{name:'LaunchAgent qualification',version:'1'},'io.modelcontextprotocol/clientCapabilities':{}}}})});
      assert.equal(res.status,200);
      frames=createInterface({input:Readable.fromWeb(res.body)})[Symbol.asyncIterator]();
      const directory=join(homedir(),'Library','LaunchAgents');
      await mkdir(directory,{recursive:true});
      file=join(directory,productName+'.plist');
      await observe(false);
      break;
    }
    case 'create':
      await writeFile(file,plist(1),{flag:'wx'}); ownsFile=true;
      await observe(true); break;
    case 'replace': {
      assert.ok(ownsFile);
      const replacement=join(scratch,'replacement.plist');
      await writeFile(replacement,plist(2),{flag:'wx'});
      await rename(replacement,file);
      await observe(true); break;
    }
    case 'remove':
      assert.ok(ownsFile);
      await rm(file); ownsFile=false;
      await observe(false); break;
    case 'done':
      assert.equal(data.reads,2);
      return true;
  }
  return false;
}
try {
  process.env.TAURI_ENV_PLATFORM='macos';
  server=await createServer({server:{host:'127.0.0.1',port:1420,strictPort:true},plugins:[{
    name:'private-autostart-qualification',enforce:'pre',
    transformIndexHtml() {return [{tag:'script',attrs:{type:'module',src:'/tests/ui/autostart-macos-page.mjs?receipt='+route},injectTo:'body'}];},
    transform(source,id) {
      if(!id.endsWith('/DesktopPreferences.svelte')) return;
      const read="await invoke<Preferences>('desktop_preferences')";
      assert.ok(source.includes(read));
      return source.replace(read,"(window.__autostartReads = (window.__autostartReads ?? 0) + 1, "+read+")");
    },
    configureServer(vite) {vite.middlewares.use(route,async(req,res)=>{
      if(req.method!=='POST'||req.headers.origin!==origin){res.writeHead(403).end();return;}
      try{
        let body='';for await(const chunk of req){body+=chunk;assert.ok(body.length<8192);}
        const done=await action(JSON.parse(body));res.writeHead(200).end();
        if(done)receipt.resolve();
      }catch(error){res.writeHead(500).end(String(error));receipt.reject(error);}
    });},
  }]});
  await server.listen();
  child=spawn(resolve('src-tauri/target/debug/osg-cockpit'),[],{stdio:'inherit',env:{...process.env,
    OSG_SQLITE_DATABASE:join(scratch,'cockpit.sqlite'),OSG_DCS_BIOS_CONFIG:join(scratch,'dcs.json')}});
  child.once('error',receipt.reject);
  child.once('exit',(code,signal)=>receipt.reject(Error('Cockpit exited '+(signal??code))));
  const timeout=setTimeout(()=>receipt.reject(Error('LaunchAgent qualification timed out at '+planned[0])),100000);
  try {await receipt.promise;} finally {clearTimeout(timeout);}
  console.log(JSON.stringify({revision:process.env.GITHUB_SHA,macOS:release(),transitions,preferencesReads:2}));
} finally {
  abort.abort();child?.kill();
  if(ownsFile)await rm(file,{force:true});
  await server?.close();
  await rm(scratch,{recursive:true,force:true});
}
