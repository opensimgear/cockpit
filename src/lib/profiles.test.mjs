import assert from 'node:assert/strict';
import test from 'node:test';
import { readFile } from 'node:fs/promises';
import {
  DEFAULT_PROFILE_ID, MAX_PROFILE_BYTES, ProfilesClient, captureProfileSession, captureProfileSummaries, captureProfilePublicationReferences,
  exportProfileDocument, parseProfileDocument, profileDocumentError, profileDraft, profileDraftDirty, profileContractError, profileScalarValid, profileScalarAccepts, profileAssignmentsError, profilePortIdValid, profileDocumentAssignmentsError,
} from './profiles.ts';

const clone = value => JSON.parse(JSON.stringify(value));
const blank = () => ({ schemaVersion: 2, id: DEFAULT_PROFILE_ID, name: 'Default', revision: 1,
  eligibility: { gameIds: [] }, resources: [], bindings: [], processingNodes: [], virtualOutputs: [],
  visibility: [], overrides: [], companionAssignments: [], editor: { positions: [], viewport: { x: 0, y: 0, zoom: 1 } } });
const nativeSession = () => ({ selectedProfileId: DEFAULT_PROFILE_ID, selectionMode: 'manual', state: 'stopped', appliedSnapshot: null, fault: null });
const port = (id = 'button') => ({ id, name: id, direction: 'output', contract: {delivery:'state',schema:{type:'boolean'},freshnessMs:1500,fallback:false} });
const resource = () => ({ id: 'wheel', name: 'Wheel', kind: 'device', required: true, ports: [port()] });
test('native-loaded portable validator preserves desktop-only action definitions and rejects malformed output authority',async()=>{
  const source=await readFile(new URL('../../tests/fixtures/profiles/desktop-only.json',import.meta.url),'utf8');
  const document=parseProfileDocument(source);
  assert.deepEqual(parseProfileDocument(exportProfileDocument(document)),document);
  assert.equal(document.virtualOutputs.length,0);
  assert.deepEqual(document.desktopOutputs[0].actions.map(action=>action.action.kind),['key-hold','key-tap']);
  for(const mutate of [value=>value.desktopOutputs=null,value=>value.desktopOutputs.push({...clone(value.desktopOutputs[0]),id:'second'}),value=>value.desktopOutputs[0].actions[0].action.key=65535,value=>value.desktopOutputs[0].actions[1].portId='hold',value=>value.desktopOutputs[0].ports[0].contract={delivery:'event',schema:{type:'boolean'}}]){
    const value=clone(document);mutate(value);assert.ok(profileDocumentError(value));assert.throws(()=>parseProfileDocument(JSON.stringify(value)));
  }
  assert.ok(profileDocumentError({...document,enabled:true}));
  assert.ok(profileDocumentError({...document,scope:{kind:'desktop-wide'}}));
});
const withResource = () => ({ ...blank(), resources: [resource()] });
test('portable keyboard transform rules roundtrip and reject malformed settings before saving',()=>{
 const document=blank(),contract={delivery:'state',schema:{type:'boolean'},freshnessMs:1000,fallback:false};
 const node={id:'key-behavior',name:'Behavior',operation:{kind:'builtin',rule:{kind:'tap',edge:'press'},inputs:['in']},
  inputs:[{id:'in',name:'Input',direction:'input',contract}],outputs:[{id:'out',name:'Output',direction:'output',contract}]};
 document.processingNodes=[node];
 for(const rule of [{kind:'tap',edge:'press'},{kind:'tap',edge:'release'},
  {kind:'repeat',frequencyHz:0.1},{kind:'repeat',frequencyHz:7.5},{kind:'repeat',frequencyHz:60}]){
  node.operation.rule=rule;assert.equal(profileDocumentError(document),'');
  assert.deepEqual(parseProfileDocument(exportProfileDocument(document)),document);
 }
 node.draft={preset:'repeat',configured:['rule']};assert.equal(profileDocumentError(document),'');delete node.draft;
 for(const rule of [{kind:'hold'},{kind:'hold',edge:'press'},{kind:'tap',edge:'rising'},{kind:'tap'},
  {kind:'repeat'},{kind:'repeat',frequencyHz:0},{kind:'repeat',frequencyHz:61},
  {kind:'repeat',frequencyHz:NaN},{kind:'repeat',frequencyHz:'10'}]){
  node.operation.rule=rule;assert.ok(profileDocumentError(document));
 }
});
const invalid = document => assert.ok(profileDocumentError(document));

test('editor groups and collapsed categories are optional, bounded and reject stale or ambiguous membership', () => {
  const document=withResource();document.resources.push({...resource(),id:'pedals',name:'Pedals'});
  const editor={...document.editor,groups:[{id:'controls',name:'Driving controls',members:['wheel','pedals']}],collapsedPortGroups:[{nodeId:'wheel',group:'outputs'},{nodeId:'wheel',group:'inputs'},{nodeId:'wheel',group:'actions'}]};
  document.editor=editor;assert.equal(profileDocumentError(document),'');assert.deepEqual(parseProfileDocument(exportProfileDocument(document)),document);
  assert.equal(profileDocumentError({...document,editor:{...editor,groups:[],collapsedPortGroups:[]}}),'');
  assert.equal(profileDocumentError({...document,editor:{...editor,groups:[{id:'empty',name:'Empty',members:[]}]}}),'');
  for(const patch of [
    {groups:null},{groups:{}},{groups:Array(1)},{groups:[{id:'controls',name:'Controls',members:Array(1)}]},{groups:[{id:'controls',name:'',members:['wheel']}]},{groups:[{id:'bad id',name:'Controls',members:['wheel']}]},
    {groups:[{id:'controls',name:'Controls',members:['missing']}]},
    {groups:[{id:'controls',name:'Controls',members:['wheel','wheel']}]},{groups:[{id:'controls',name:'Controls',members:['wheel'],extra:true}]},
    {groups:[{id:'controls',name:'Controls',members:['wheel']},{id:'other',name:'Other',members:['wheel']}]},
    {groups:[{id:'same',name:'Controls',members:['wheel']},{id:'same',name:'Other',members:['pedals']}]},
    {groups:[{id:'controls',name:'x'.repeat(81),members:['wheel']}]},{groups:[{id:'controls',name:'Controls',members:Array(337).fill('wheel')}]},
    {collapsedPortGroups:null},{collapsedPortGroups:Array(1)},{collapsedPortGroups:[{nodeId:'missing',group:'outputs'}]},{collapsedPortGroups:[{nodeId:'wheel',group:'unknown'}]},{collapsedPortGroups:[{nodeId:'wheel',group:{toString(){return 'outputs';}}}]},
    {collapsedPortGroups:[{nodeId:'wheel',group:'outputs',extra:false}]},{collapsedPortGroups:[{nodeId:'wheel',group:'outputs'},{nodeId:'wheel',group:'outputs'}]},
    {collapsedPortGroups:Array(1009).fill({nodeId:'wheel',group:'outputs'})},{unexpected:[]},
    {positions:[{nodeId:'missing',x:0,y:0}]},{positions:[{nodeId:'wheel',x:0,y:0},{nodeId:'wheel',x:1,y:1}]},
  ])invalid({...document,editor:{...editor,...patch}});
  const many={...document,resources:Array.from({length:33},(_,index)=>({...resource(),id:`node-${index}`}))};
  many.editor={...document.editor,positions:[],groups:many.resources.slice(0,32).map(node=>({id:`group-${node.id}`,name:node.name,members:[node.id]})),collapsedPortGroups:many.resources.flatMap(node=>['outputs','inputs','actions'].map(group=>({nodeId:node.id,group})))};
  assert.equal(profileDocumentError(many),'');many.editor.groups.push({id:'last-group',name:'Last group',members:['node-32']});invalid(many);
});

test('persisted group frames accept empty groups and touching edges, reject overlaps and malformed geometry',()=>{
  const document=withResource(),frame={x:0,y:0,width:440,height:360},group={id:'controls',name:'Controls',members:[],bounds:frame};
  document.editor.groups=[group,{id:'other',name:'Other',members:['wheel'],bounds:{...frame,x:440}}];
  assert.equal(profileDocumentError(document),'');assert.deepEqual(parseProfileDocument(exportProfileDocument(document)),document);
  for(const bounds of [null,{},[],{...frame,width:327},{...frame,height:299},{...frame,x:1_000_001},{...frame,y:-1_000_001},{...frame,width:NaN},{...frame,height:Infinity},{...frame,width:2_001_001},{...frame,height:2_001_001},{...frame,extra:true}])invalid({...document,editor:{...document.editor,groups:[{...group,bounds}]}});
  invalid({...document,editor:{...document.editor,groups:[group,{...document.editor.groups[1],bounds:{...frame,x:439}}]}});
});

test('saved display summaries are bounded immutable metadata and reject runtime or editor fields', () => {
  const rows=[{id:DEFAULT_PROFILE_ID,name:'Default',revision:1,isDefault:true,semanticHash:'sha256:'+'a'.repeat(64)}];
  const captured=captureProfileSummaries(rows);rows[0].name='Newer label';assert.equal(captured[0].name,'Default');assert.ok(Object.isFrozen(captured));assert.ok(Object.isFrozen(captured[0]));
  for(const value of [null,[],[null],Array(33).fill(captured[0]),[captured[0],captured[0]],[{...captured[0],owner:'browser'}],[{...captured[0],name:'  '}],[{...captured[0],revision:0}],[{...captured[0],isDefault:false}],[{...captured[0],semanticHash:''}],[{...captured[0],id:'11111111-1111-4111-8111-111111111111',isDefault:false}]])assert.throws(()=>captureProfileSummaries(value),/summaries/);
});

test('saved summaries expose immutable game contexts and reject malformed context lists',()=>{
 const row={id:DEFAULT_PROFILE_ID,name:'Default',revision:1,isDefault:true,semanticHash:`sha256:${'a'.repeat(64)}`,gameIds:['dcs']},captured=captureProfileSummaries([row]);row.gameIds.push('x-plane-12');assert.deepEqual(captured[0].gameIds,['dcs']);assert.ok(Object.isFrozen(captured[0].gameIds));
 for(const gameIds of [null,'dcs',['dcs','dcs'],[''],Array.from({length:33},(_,index)=>`game-${index}`)])assert.throws(()=>captureProfileSummaries([{...row,gameIds}]),/summaries/);
});

test('saved publication references require a bounded sorted native library capture and never start or prune anything',async()=>{
 const a='sha256:'+'a'.repeat(64),b='sha256:'+'b'.repeat(64),reply={schemaVersion:1,libraryFingerprint:a,hashes:[a,b]};
 const captured=captureProfilePublicationReferences(reply);reply.hashes.length=0;assert.deepEqual(captured.hashes,[a,b]);assert.ok(Object.isFrozen(captured));assert.ok(Object.isFrozen(captured.hashes));assert.deepEqual(captureProfilePublicationReferences({...reply,hashes:[]}).hashes,[]);
 for(const value of [undefined,null,{}, {...reply,schemaVersion:2},{...reply,libraryFingerprint:''},{...reply,hashes:[a,a]},{...reply,hashes:[b,a]},{...reply,hashes:Array(2049).fill(a)},{...reply,hashes:['sha256:'+'A'.repeat(64)]},{...reply,permission:true}])assert.throws(()=>captureProfilePublicationReferences(value),/Preserve/);
 const calls=[];let native=captured;const client=new ProfilesClient(async request=>{calls.push(request);return{publicationReferences:native};});assert.deepEqual((await client.companionReferences()).hashes,[a,b]);native=undefined;await assert.rejects(client.companionReferences(),/Preserve/);assert.deepEqual(calls,[{command:'profile_companion_references'},{command:'profile_companion_references'}]);assert.equal(client.editor,null);assert.equal(client.session,null);
});

// The same versioned documents are loaded by the Rust contract tests.
for (const name of ['default', 'blank', 'mixed']) {
  test(`shared native ${name} profile fixture roundtrips without legacy adapters`, async () => {
    const source = await readFile(new URL(`../../tests/fixtures/profiles/${name}.json`, import.meta.url), 'utf8');
    const document = parseProfileDocument(source);
    assert.equal(profileDocumentError(document), '');
    assert.deepEqual(parseProfileDocument(exportProfileDocument(document)), document);
  });
}

test('imports are bounded UTF-8 JSON and reject legacy/local assignments at every level', () => {
  for (const source of ['{', 'null', '[]', ' '.repeat(MAX_PROFILE_BYTES + 1), 'é'.repeat(MAX_PROFILE_BYTES / 2 + 1)]) assert.throws(() => parseProfileDocument(source));
  for (const extra of [{ assignments: [] }, { connection: {} }, { profile: blank() }, { document: blank() }, { machineAssignments: [] }]) invalid({ ...blank(), ...extra });
  for (const document of [{ ...blank(), schemaVersion: 1 }, { ...blank(), revision: 0 }, { ...blank(), revision: Number.MAX_SAFE_INTEGER + 1 }, { ...blank(), id: 'legacy' }, { ...blank(), id: 'ABCDEF00-0000-4000-8000-000000000001' }, { ...blank(), name: '\n' }, { ...blank(), name: 'x'.repeat(81) }, { ...blank(), eligibility: { gameIds: ['dcs', 'dcs'] } }, { ...blank(), eligibility: { gameIds: ['bad game'] } }]) invalid(document);
  invalid({ ...blank(), eligibility: { gameIds: [], executable: 'C:/private/game.exe' } });
  invalid({ ...withResource(), resources: [{ ...resource(), sourceId: 'private-device' }] });
  invalid({ ...withResource(), resources: [{ ...resource(), ports: [{ ...port(), path: 'private' }] }] });
  assert.ok(profileDocumentError(undefined));
  assert.ok(profileDocumentError({ value: 1n }));
  assert.ok(profileDocumentError({ ...blank(), name: 'é'.repeat(MAX_PROFILE_BYTES) }));
  assert.throws(() => exportProfileDocument({ ...blank(), sourceId: 'private' }));
});

test('floating telemetry schemas preserve finite ranges and integer precision remains bounded',()=>{assert.equal(profileScalarValid({type:'number',min:-3.4028234663852886e38,max:3.4028234663852886e38,unit:'N'}),true);assert.equal(profileScalarValid({type:'integer',min:0,max:Number.MAX_SAFE_INTEGER+1,unit:null}),false);});

test('full scalar contracts reject unknown fields and preserve byte, unit, enum and fallback constraints', () => {
  const valid = [
    {type:'boolean'}, {type:'rgb'},
    {type:'integer',min:-1,max:8,unit:null}, {type:'number',min:0,max:2,unit:'ratio'},
    {type:'text',maxBytes:4,encoding:'utf8'}, {type:'enum',values:['up','down']},
  ];
  const values = [true,'a0FF00',0,1.5,'éé','up'];
  for (let i=0;i<valid.length;i++) {
    assert.equal(profileScalarValid(valid[i]),true);
    assert.equal(profileScalarAccepts(valid[i],values[i]),true);
    const p=port();p.contract.schema=valid[i];p.contract.fallback=values[i];
    assert.equal(profileDocumentError({...withResource(),resources:[{...resource(),ports:[p]}]}),'');
    assert.equal(profileScalarValid({...valid[i],privateField:true}),false);
  }
  for (const schema of [null,{type:'unknown'},{type:'text',maxBytes:0,encoding:'utf8'},{type:'text',maxBytes:4097,encoding:'ascii'},{type:'text',maxBytes:2,encoding:'ansi'},{type:'integer',min:0.5,max:2,unit:null},{type:'number',min:2,max:1,unit:null},{type:'number',min:0,max:Infinity,unit:null},{type:'number',min:0,max:1,unit:''},{type:'enum',values:[]},{type:'enum',values:['a','a']},{type:'enum',values:['']},{type:'enum',values:Array(65).fill('a')}]) assert.equal(profileScalarValid(schema),false);
  for (let i=0;i<valid.length;i++) assert.equal(profileScalarAccepts(valid[i],{}),false);
  assert.equal(profileScalarAccepts({type:'text',maxBytes:3,encoding:'utf8'},'éé'),false);
  assert.equal(profileScalarAccepts({type:'text',maxBytes:4,encoding:'ascii'},'é'),false);
  assert.equal(profileScalarAccepts({type:'text',maxBytes:4,encoding:'ascii'},'a\n'),false);
  assert.equal(profileScalarAccepts({type:'text',maxBytes:4,encoding:'ascii'},''),true);
  for (const change of [{id:''},{id:'bad\nid'},{id:'é'.repeat(41)},{name:''},{direction:'both'},{contract:null},{contract:{...port().contract,freshnessMs:0}},{contract:{...port().contract,freshnessMs:600001}},{contract:{...port().contract,fallback:1}},{delivery:'state'}]) invalid({...withResource(),resources:[{...resource(),ports:[{...port(),...change}]}]});
  const unknown=port();unknown.contract.fallback=null;assert.equal(profileDocumentError({...withResource(),resources:[{...resource(),ports:[unknown]}]}),'');
  invalid({...withResource(),resources:[{...resource(),ports:[port(),port()]}]});
});

test('ordered invocations and provider actions retain explicit semantics, display and ownership constraints', () => {
  const parameter={id:'value',name:'Value',schema:{type:'text',maxBytes:16,encoding:'ascii'}};
  const invocation={delivery:'invocation',parameters:[parameter],semantics:'setter'};
  const action={delivery:'action',parameters:[parameter],semantics:'setter',endpoint:'display',readable:true,display:{columns:8,rows:2,encoding:'ascii'},ownership:{scope:'endpoint',maxLeaseMs:5000}};
  assert.equal(profileContractError(invocation,'output'),'');
  assert.ok(profileContractError(invocation,'input'));assert.ok(profileContractError(invocation,'output',true));
  assert.equal(profileContractError(action,'input',true),'');
  assert.ok(profileContractError(action,'output'));
  assert.equal(profileContractError({delivery:'event',schema:{type:'boolean'}},'output'),'');
  assert.ok(profileContractError({delivery:'event',schema:{type:'boolean'},fallback:false},'output'));
  for(const change of [{semantics:'implicit'},{parameters:[parameter,parameter]},{parameters:Array(5).fill(parameter)},{parameters:[{...parameter,private:true}]},{parameters:[{...parameter,id:''}]},{endpoint:''},{readable:null},{display:undefined},{ownership:undefined},{display:{columns:0,rows:1,encoding:'ascii'}},{display:{columns:63,rows:4,encoding:'ascii'}},{display:{columns:8,rows:2,encoding:'utf8'}},{readable:false},{semantics:'one-shot'},{parameters:[]},{ownership:{scope:'global',maxLeaseMs:1}},{ownership:{scope:'endpoint',maxLeaseMs:60001}},{ownership:{scope:'endpoint',maxLeaseMs:0}}]) assert.ok(profileContractError({...action,...change},'input'),JSON.stringify(change));
  assert.equal(profileContractError({...action,display:null,ownership:null},'input'),'');
});

test('every explicit operation has a strict portable shape and no hidden processing override', () => {
  const document=withResource();
  const node={id:'processor',name:'Processor',operation:{kind:'identity'},inputs:[{...port('input'),direction:'input'}],outputs:[port('output')]};
  const operations=[
    ...['identity','not','invert','gate','any','all','event-to-state'].map(kind=>({kind})),
    {kind:'constant',value:1},{kind:'scale',factor:2,offset:1},
    {kind:'declare-quantity',quantity:'Provider-reported altitude MSL',unit:'ft'},
    {kind:'range-map',inputMin:0,inputMax:1,outputMin:0,outputMax:32767,rounding:'nearest'},
    {kind:'unit-convert',from:'ft',to:'m',rounding:'none'},
    {kind:'deadzone',centerPercent:50,deadzonePercent:2,rounding:'nearest'},{kind:'curve',points:[{input:0,output:0},{input:1,output:1}],rounding:'none'},
    {kind:'compare',comparison:'greater',threshold:1},{kind:'hysteresis',comparison:'greater-equal',press:10,release:9},
    {kind:'priority',order:['input']},{kind:'event-edge',edge:'rising'},{kind:'select',whenTrue:1,whenFalse:0},
    {kind:'format',decimals:2,prefix:'ALT ',suffix:' m',rounding:'nearest',overflow:'reject'},
    {kind:'fallback',unknown:0,stale:1,unavailable:2},{kind:'action-pack',arguments:[]},{kind:'set-on-change',arguments:['input']},
    {kind:'script',source:'x',parameters:{name:'kept semantic',gain:2}},
  ];
  const rules=[
    ...['merge','chord','gate','toggle'].map(kind=>({kind})),
    {kind:'axis',deadZone:0,invert:false,scale:1000,curve:[]},{kind:'split',positive:true},
    {kind:'button-axis',range:'unipolar',pressed:32767,released:0},{kind:'threshold',press:10,release:9},
    {kind:'gesture',gesture:'hold',holdUs:1000,doubleUs:1000,pulseUs:1000},
    {kind:'pulse',durationUs:1000,repeatUs:0},{kind:'macro',steps:[{afterUs:1000,pressed:false}]},
  ];
  operations.push(...rules.map(rule=>({kind:'builtin',rule,inputs:['input']})));
  for(const operation of operations) {
    assert.equal(profileDocumentError({...document,processingNodes:[{...node,operation}]}),'',JSON.stringify(operation));
    invalid({...document,processingNodes:[{...node,operation:{...operation,backend:'private'}}]});
  }
  for(const operation of [null,{kind:'trigger'},{kind:'deadzone',center:0,radius:1},{kind:'curve',points:[{input:0,output:0},{input:1,output:1}]},{kind:'scale',factor:Infinity,offset:0},{kind:'hysteresis',comparison:'bad',press:0,release:1},{kind:'priority',order:['x','x']},{kind:'script',source:'',parameters:{}},{kind:'script',source:'x'.repeat(16385),parameters:{}},{kind:'script',source:'x',parameters:{secret:{raw:true}}},{kind:'format',decimals:7,prefix:'',suffix:'',rounding:'none',overflow:'reject'}]) invalid({...document,processingNodes:[{...node,operation}]});
  invalid({...document,overrides:[{resourceId:'wheel',enabled:true,debounceMs:10,invertPorts:[]}]});
  assert.equal(profileDocumentError({...document,overrides:[{resourceId:'wheel',enabled:false}]}),'');
  invalid({...document,overrides:[{resourceId:'wheel',enabled:null}]});
});

test('quantity declarations use a strict portable shape and trimmed UTF-8 byte limits on both author-supplied fields',()=>{
  const node={id:'quantity',name:'Quantity',operation:{kind:'declare-quantity',quantity:'é'.repeat(64),unit:'ü'.repeat(64)},inputs:[{...port('in'),direction:'input'}],outputs:[port('out')]};
  const document={...withResource(),processingNodes:[node]};assert.equal(profileDocumentError(document),'');
  for(const field of ['quantity','unit'])for(const value of [undefined,null,1,'',' ',' untrimmed','untrimmed ','\u00a0trimmed','line\nbreak','bad\u007f','é'.repeat(65)])invalid({...document,processingNodes:[{...node,operation:{...node.operation,[field]:value}}]});
  invalid({...document,processingNodes:[{...node,operation:{...node.operation,factor:1}}]});
  assert.deepEqual(parseProfileDocument(exportProfileDocument(document)),document);
});

test('graph structure, explicit layouts and editor metadata stay bounded', () => {
  const document=withResource(), node={id:'gain',name:'Gain',operation:{kind:'identity'},inputs:[port('in')],outputs:[port('out')]};
  invalid({...document,processingNodes:[{...node,id:'wheel'}]});
  invalid({...document,resources:Array(65).fill(resource())});
  invalid({...document,processingNodes:Array(257).fill(node)});
  const virtual={id:'controller',name:'Controller',required:true,ports:[{...port(),direction:'input'}],layout:{buttons:['button'],axes:[],hats:[]}};
  assert.equal(profileDocumentError({...document,virtualOutputs:[virtual]}),'');
  for(const layout of [{buttons:[],axes:[],hats:[]},{buttons:['button','button'],axes:[],hats:[]},{buttons:[],axes:[{portId:'axis',range:'bipolar',fallback:-32769}],hats:[]},{buttons:[],axes:[{portId:'axis',range:'unipolar',fallback:1}],hats:['hat','hat']}]) invalid({...document,virtualOutputs:[{...virtual,layout}]});
  assert.equal(profileDocumentError({...document,virtualOutputs:[{...virtual,layout:{buttons:['button'],axes:[{portId:'axis',range:'bipolar',fallback:-1}],hats:['hat']}}]}),'');
  invalid({...document,virtualOutputs:Array(17).fill(virtual)});
  invalid({...document,virtualOutputs:[{...virtual,slot:1}]});
  const manyPorts=Array.from({length:128},(_,i)=>port('p'+i));
  invalid({...blank(),resources:Array.from({length:9},(_,i)=>({...resource(),id:'r'+i,ports:manyPorts}))});
  const binding={id:'route',from:{nodeId:'wheel',portId:'button'},to:{nodeId:'gain',portId:'in'}};
  assert.equal(profileDocumentError({...document,processingNodes:[node],bindings:[binding],visibility:[{resourceId:'wheel',mode:'hidden-while-active'}],overrides:[{resourceId:'wheel',enabled:false}],companionAssignments:[{resourceId:'tablet',publicationHash:'sha256:'+'a'.repeat(64)}],editor:{positions:[{nodeId:'wheel',x:-5,y:20}],viewport:{x:0,y:0,zoom:2}}}),'');
  for(const change of [{bindings:[binding,binding]},{bindings:[{...binding,from:{...binding.from,sourceId:'private'}}]},{visibility:[{resourceId:'wheel',mode:'hide-all'}]},{companionAssignments:[{resourceId:'tablet',publicationHash:'unhashed'}]},{editor:{positions:[],viewport:{x:0,y:0,zoom:0}}},{editor:{positions:[{nodeId:'wheel',x:1000001,y:0}],viewport:{x:0,y:0,zoom:1}}}]) invalid({...document,...change});
});

test('draft and captured session snapshots never alias their source or each other', () => {
  const document = withResource(), editor = profileDraft(document);
  editor.document.resources[0].name = 'Draft wheel';
  assert.equal(profileDraftDirty(editor), true);
  assert.equal(editor.baseDocument.resources[0].name, 'Wheel');
  assert.equal(document.resources[0].name, 'Wheel');
  assert.equal(profileDraftDirty(profileDraft(document)), false);
  const session = nativeSession();
  session.appliedSnapshot = { profileId: document.id, revision: document.revision, semanticHash: 'sha256:' + 'a'.repeat(64) };
  const captured = captureProfileSession(session);
  session.appliedSnapshot.revision = 99;
  assert.equal(captured.appliedSnapshot.revision, 1);
  assert.ok(Object.isFrozen(captured)); assert.ok(Object.isFrozen(captured.appliedSnapshot));
  assert.throws(() => { captured.appliedSnapshot.revision = 3; }, TypeError);
});

test('client storage CRUD and editor opening never select or apply a runtime', async () => {
  let saved = blank(); const session = nativeSession(), calls = [];
  const client = new ProfilesClient(async request => {
    calls.push(clone(request));
    if (request.command === 'profile_save') saved = { ...clone(request.document), revision: saved.revision + 1 };
    if (request.command === 'profile_create' || request.command === 'profile_duplicate' || request.command === 'profile_import') saved = { ...clone(request.document ?? saved), id: '00000000-0000-4000-8000-000000000002', name: request.name ?? saved.name, revision: 1 };
    if (request.command === 'profile_rename') saved = { ...saved, name: request.name, revision: saved.revision + 1 };
    return { document: saved, session, profiles: [{ id: saved.id, name: saved.name, revision: saved.revision, isDefault: true, semanticHash: 'a'.repeat(64) }], diagnostics: [], readOnly: false, deletedId: request.id };
  });
  assert.equal(client.editor, null); assert.equal(client.session, null);
  await client.status(); await client.list();
  const before = clone(client.session);
  const editor = await client.open(saved.id);
  editor.document.name = 'Local edit';
  assert.equal(client.editor.document.name, 'Default');
  client.updateDraft(editor.document);
  assert.equal(client.editor.document.name, 'Local edit');
  assert.deepEqual(client.session, before);
  await client.saveDraft();
  assert.equal(profileDraftDirty(client.editor), false);
  assert.equal(client.editor.baseRevision, 2);
  assert.deepEqual(client.session, before);
  assert.equal(calls.filter(call => call.command === 'profile_save').length, 1);
  assert.equal(calls.at(-1).expectedRevision, 1);
  const exported = await client.export(saved.id);
  const imported = await client.import(exported, 'Imported');
  assert.equal(imported.name, 'Imported');
  await client.import(exported);
  await client.create('New'); await client.rename(saved.id, 'Renamed', saved.revision);
  const duplicated = await client.duplicate(saved.id, 'Copy');
  duplicated.editor.viewport.zoom = 3;
  assert.equal(saved.editor.viewport.zoom, 1);
  await client.duplicate(saved.id); await client.delete(saved.id, saved.revision);
  assert.ok(calls.every(call => !['profile_select', 'profile_apply', 'mapping_virtual_start', 'controller_visibility_apply'].includes(call.command)));
  assert.deepEqual(client.session, before);
  client.close(); assert.equal(client.editor, null);
});

test('selection, mode and explicit recovery consume native state without activating', async () => {
  const calls = [], session = nativeSession();
  const client = new ProfilesClient(async request => {
    calls.push(request);
    if (request.command === 'profile_select') session.selectedProfileId = request.id;
    if (request.command === 'profile_selection_mode') session.selectionMode = request.mode;
    return { session };
  });
  await client.select('other');
  assert.equal(client.session.selectedProfileId, 'other');
  assert.equal(calls.at(-1).selectionSource, 'manual');
  await client.selectionMode('automatic'); await client.select(DEFAULT_PROFILE_ID, 'automatic');
  session.state = 'faulted'; session.fault = 'Test fault';
  await client.status(); assert.equal(client.session.fault, 'Test fault');
  await client.reset(); assert.deepEqual(calls.at(-1), { command: 'profile_reset', confirm: true });
  assert.ok(calls.every(call => call.command !== 'profile_apply'));
});

test('client errors and invalid imports leave drafts, session and transport untouched', async () => {
  let fail = false, count = 0;
  const client = new ProfilesClient(async () => { count++; if (fail) throw Error('revision conflict'); return { document: blank(), session: nativeSession() }; });
  await assert.rejects(client.saveDraft(), /Open a profile/);
  assert.throws(() => client.updateDraft(blank()), /Open this profile/);
  await client.open(DEFAULT_PROFILE_ID);
  assert.throws(() => client.updateDraft({ ...blank(), id: 'different' }));
  assert.throws(() => client.updateDraft({ ...blank(), revision: 2 }));
  const before = clone(client.editor), session = clone(client.session), previous = count;
  await assert.rejects(client.import(JSON.stringify({ ...blank(), assignments: [{ sourceId: 'private' }] })));
  await assert.rejects(client.save({ ...blank(), name: '' }));
  assert.equal(count, previous);
  fail = true;
  await assert.rejects(client.saveDraft(), /revision conflict/);
  await assert.rejects(client.import(JSON.stringify(blank())), /revision conflict/);
  assert.deepEqual(client.editor, before); assert.deepEqual(client.session, session);
  const missing = new ProfilesClient(async () => ({}));
  await assert.rejects(missing.get(DEFAULT_PROFILE_ID), /missing its document/);
  assert.deepEqual(await missing.status(), {}); assert.equal(missing.session, null);
});

test('a save completing after another draft opens cannot replace the newly opened editor', async () => {
  let finish;
  const first = blank(), second = { ...blank(), id: '00000000-0000-4000-8000-000000000003', name: 'Other' };
  const client = new ProfilesClient(async request => request.command === 'profile_save'
    ? new Promise(resolve => { finish = () => resolve({ document: { ...first, revision: 2 } }); })
    : { document: request.id === second.id ? second : first });
  await client.open(first.id);
  const saving = client.saveDraft();
  await client.open(second.id);
  finish(); await saving;
  assert.equal(client.editor.document.id, second.id);
});

test('edits made during a save rebase onto its committed revision and can save again', async () => {
  let document = blank(), finish, delayed = true;
  const requests = [];
  const client = new ProfilesClient(async request => {
    requests.push(clone(request));
    if (request.command === 'profile_save') {
      if (request.expectedRevision !== document.revision) throw Error('revision conflict');
      if (delayed) await new Promise(resolve => { finish = resolve; });
      document = { ...clone(request.document), revision: document.revision + 1 };
    }
    return { document };
  });
  await client.open(document.id);
  client.updateDraft({ ...client.editor.document, name: 'First edit' });
  const saving = client.saveDraft();
  const newer = client.editor.document;
  newer.name = 'Later edit'; newer.editor.viewport.zoom = 2;
  client.updateDraft(newer);
  finish(); await saving;
  assert.equal(document.name, 'First edit');
  assert.equal(client.editor.document.name, 'Later edit');
  assert.equal(client.editor.document.editor.viewport.zoom, 2);
  assert.equal(client.editor.baseDocument.name, 'First edit');
  assert.equal(client.editor.baseDocument.editor.viewport.zoom, 1);
  assert.equal(client.editor.document.revision, 2);
  assert.equal(client.editor.baseRevision, 2);
  assert.equal(profileDraftDirty(client.editor), true);
  delayed = false;
  await client.saveDraft();
  assert.equal(requests.at(-1).expectedRevision, 2);
  assert.equal(document.name, 'Later edit');
  assert.equal(document.revision, 3);
  assert.equal(profileDraftDirty(client.editor), false);
});

test('a pending save does not rebase a freshly reopened editor for the same profile', async () => {
  const document = blank(); let finish;
  const client = new ProfilesClient(async request => request.command === 'profile_save'
    ? new Promise(resolve => { finish = () => resolve({ document: { ...document, revision: 2 } }); })
    : { document });
  await client.open(document.id);
  const saving = client.saveDraft();
  await client.open(document.id);
  finish(); await saving;
  assert.equal(client.editor.baseRevision, 1);
  assert.equal(client.editor.document.revision, 1);
});

test('late editor loads and closed editors cannot replace newer user choices', async () => {
  const pending = new Map();
  const client = new ProfilesClient(request => new Promise(resolve => { pending.set(request.id, resolve); }));
  const first = client.open('first'), second = client.open('second');
  pending.get('second')({ document: { ...blank(), name: 'Second' } }); await second;
  pending.get('first')({ document: { ...blank(), name: 'First' } }); await first;
  assert.equal(client.editor.document.name, 'Second');
  const closing = client.open('third'); client.close();
  pending.get('third')({ document: blank() }); await closing;
  assert.equal(client.editor, null);
});

test('successful removal clears only its own editor and failed removal preserves the draft', async () => {
  let fail = false;
  const client = new ProfilesClient(async request => {
    if (fail) throw Error('storage unavailable');
    return request.command === 'profile_get' ? { document: blank() } : { deletedId: request.id };
  });
  await client.open(DEFAULT_PROFILE_ID);
  await client.delete('other', 1); assert.ok(client.editor);
  fail = true;
  await assert.rejects(client.delete(DEFAULT_PROFILE_ID, 1), /storage unavailable/); assert.ok(client.editor);
  fail = false;
  await client.delete(DEFAULT_PROFILE_ID, 1); assert.equal(client.editor, null);
});

test('non-finite draft values cannot normalize into null and reach storage', async () => {
  let calls = 0;
  const client = new ProfilesClient(async () => { calls++; return { document: blank() }; });
  await assert.rejects(client.save({ ...withResource(), resources: [{ ...resource(), ports: [{ ...port(), contract:{...port().contract,freshnessMs:NaN} }] }] }));
  assert.equal(calls, 0);
});

test('invalid enable policy is rejected before cloning and preserves the draft', async () => {
  const document={...withResource(),overrides:[{resourceId:'wheel',enabled:true}]},requests=[];
  const client=new ProfilesClient(async request=>{requests.push(request);return {document};});
  await client.open(document.id);const before=client.editor;
  for(const value of [NaN,Infinity,null]) {
    const invalid=client.editor.document;invalid.overrides[0].enabled=value;
    assert.throws(()=>client.updateDraft(invalid),/runtime overrides/);
    assert.throws(()=>profileDraft(invalid),/runtime overrides/);assert.deepEqual(client.editor,before);
  }
  await client.saveDraft();assert.equal(requests.at(-1).document.overrides[0].enabled,true);
});

test('local assignment CRUD captures exact native IDs without exporting or activating', async () => {
  const assignments=[{resourceId:'wheel',sourceId:'native:opaque',ports:[{profilePortId:'button',observedPortId:'button:0',expectedContractHash:'sha256:'+'a'.repeat(64)}]}],calls=[];
  const client=new ProfilesClient(async request=>{calls.push(clone(request));return {document:withResource(),assignments:clone(assignments),session:nativeSession()};});
  assert.equal(profileAssignmentsError(assignments),'');
  const read=await client.getAssignments(DEFAULT_PROFILE_ID);read.assignments[0].sourceId='changed';assert.equal(assignments[0].sourceId,'native:opaque');
  await client.saveAssignments(DEFAULT_PROFILE_ID,1,assignments);
  assert.deepEqual(calls.map(c=>c.command),['profile_assignments_get','profile_assignments_save']);
  assert.equal(exportProfileDocument(withResource()).includes('native:opaque'),false);
  const malformed=[null,[{...assignments[0],ports:undefined}],[{...assignments[0],sourceId:''}],[{...assignments[0],ports:[{...assignments[0].ports[0],expectedContractHash:'stale'}]}],[assignments[0],assignments[0]],[{...assignments[0],ports:[assignments[0].ports[0],assignments[0].ports[0]]}]];
  for(const value of malformed) {assert.ok(profileAssignmentsError(value));await assert.rejects(client.saveAssignments(DEFAULT_PROFILE_ID,1,value));}
  await assert.rejects(client.saveAssignments(DEFAULT_PROFILE_ID,0,assignments));assert.equal(calls.length,2);
  const invalidClient=new ProfilesClient(async()=>({document:blank()}));await assert.rejects(invalidClient.getAssignments(DEFAULT_PROFILE_ID),/Malformed/);await assert.rejects(invalidClient.saveAssignments(DEFAULT_PROFILE_ID,1,assignments),/Malformed/);
});

test('native argument port identities remain exact while node IDs keep logical naming rules', () => {
  for (const id of ['0', 'gain:0', 'trigger', 'native argument', 'é'.repeat(40)]) {
    assert.equal(profilePortIdValid(id), true);
    const p={...port(),id};
    const document={...blank(),resources:[{...resource(),ports:[p]}],
      bindings:[{id:'edge',from:{nodeId:'wheel',portId:id},to:{nodeId:'pack',portId:id}}],
      processingNodes:[{id:'pack',name:'Pack',operation:{kind:'set-on-change',arguments:[id]},
        inputs:[{...p,direction:'input'}],outputs:[{id:'request',name:'Request',direction:'output',contract:{delivery:'invocation',parameters:[{id,name:'Argument',schema:{type:'boolean'}}],semantics:'setter'}}]}]};
    assert.equal(profileDocumentError(document),'');
    assert.deepEqual(parseProfileDocument(exportProfileDocument(document)),document);
    assert.equal(profileAssignmentsError([{resourceId:'wheel',sourceId:'native:resource',ports:[{profilePortId:id,observedPortId:'native:0',expectedContractHash:'sha256:'+'a'.repeat(64)}]}]),'');
    assert.equal(profileDocumentError({...blank(),virtualOutputs:[{id:'controller',name:'Controller',required:true,ports:[{...p,direction:'input'}],layout:{buttons:[id],axes:[],hats:[]}}]}),'');
  }
  for(const id of ['', 'bad\nport', 'bad\u0085port', 'é'.repeat(41)]) {
    assert.equal(profilePortIdValid(id),false);
    invalid({...withResource(),resources:[{...resource(),ports:[{...port(),id}]}]});
    assert.ok(profileAssignmentsError([{resourceId:'wheel',sourceId:'native:resource',ports:[{profilePortId:id,observedPortId:'native:0',expectedContractHash:'sha256:'+'a'.repeat(64)}]}]));
  }
  invalid({...withResource(),resources:[{...resource(),id:'0'}]});
  invalid({...withResource(),bindings:[{id:'route',from:{nodeId:'gain:0',portId:'button'},to:{nodeId:'wheel',portId:'button'}}]});
});

test('retained script static budgets match the actual evaluator envelope', () => {
  const node={id:'script',name:'Script',operation:{kind:'script',source:'x',parameters:{}},
    inputs:[{...port('input'),direction:'input'}],outputs:[port('output')]};
  const document={...blank(),processingNodes:[node]};
  assert.equal(profileDocumentError(document),'');
  for(const change of [{inputs:[]},{inputs:Array.from({length:33},(_,i)=>({...port('in'+i),direction:'input'}))},
    {outputs:[]},{outputs:Array.from({length:17},(_,i)=>port('out'+i))},
    {operation:{...node.operation,source:'x'.repeat(16385)}},
    {operation:{...node.operation,parameters:{text:'é'.repeat(2045)}}},
    {operation:{...node.operation,parameters:{numeric:Number.MAX_SAFE_INTEGER+1}}}]) invalid({...document,processingNodes:[{...node,...change}]});
  assert.equal(profileDocumentError({...document,processingNodes:[{...node,operation:{...node.operation,parameters:{text:'é'.repeat(2000)}}}]}),'');
});


const editorSummaries = document => [{id:DEFAULT_PROFILE_ID,name:'Default',revision:document.id===DEFAULT_PROFILE_ID?document.revision:1,isDefault:true,semanticHash:'sha256:'+'a'.repeat(64)},...(document.id===DEFAULT_PROFILE_ID?[]:[{id:document.id,name:document.name,revision:document.revision,isDefault:false,semanticHash:'sha256:'+'b'.repeat(64)}])];

test('editor save commits graph and local pins in one typed request without selecting or changing drafts', async () => {
  const pins=[{resourceId:'wheel',sourceId:'native:opaque',ports:[{profilePortId:'button',observedPortId:'button:0',expectedContractHash:'sha256:'+'a'.repeat(64)}]}];
  const created={...withResource(),id:'4bef570c-7bfa-4fac-85d4-e84b4239bd3d',name:'Flight'}, calls=[];
  const client=new ProfilesClient(async request=>{calls.push(clone(request));const saved={...clone(request.document),revision:request.expectedRevision===null?1:request.expectedRevision+1};return {document:saved,assignments:clone(request.assignments),profiles:editorSummaries(saved),session:nativeSession()};});
  const first=await client.editorSave(created,null,pins);assert.equal(first.document.revision,1);assert.deepEqual(first.assignments,pins);assert.equal(first.profiles.find(p=>p.id===created.id).semanticHash,"sha256:"+"b".repeat(64));assert.equal(client.editor,null);
  first.assignments[0].sourceId='mutated';assert.equal(pins[0].sourceId,'native:opaque');
  const second=await client.editorSave({...created,name:'Edited graph'},1,pins);assert.equal(second.document.revision,2);
  assert.deepEqual(calls.map(call=>call.command),['profile_editor_save','profile_editor_save']);assert.equal(calls[0].expectedRevision,null);assert.equal(calls[1].expectedRevision,1);assert.equal(client.session.selectedProfileId,DEFAULT_PROFILE_ID);assert.equal(client.session.state,'stopped');assert.equal(exportProfileDocument(second.document).includes('native:opaque'),false);
  const zero={...created,resources:[{...resource(),ports:[]}]};assert.equal(profileDocumentAssignmentsError(zero,[{resourceId:'wheel',sourceId:'native:seed',ports:[]}]),'');assert.equal(profileDocumentAssignmentsError(created,[]),'');
});

test('editor save returns native application success, failure and inactivity without treating saved changes as persistence failure',async()=>{
  for(const application of [{state:'applied',error:null},{state:'failed',error:'Profile saved, but its running changes could not be applied: Required controller is offline. Reconnect it, then save again.'},{state:'inactive',error:null}]){
    const document=blank(),saved={...blank(),revision:2},calls=[];
    const currentSession={...nativeSession(),state:application.state==='inactive'?'stopped':'running',appliedSnapshot:application.state==='inactive'?null:{profileId:DEFAULT_PROFILE_ID,revision:application.state==='applied'?2:1,semanticHash:'sha256:'+'c'.repeat(64)}};
    const reply={document:saved,assignments:[],profiles:editorSummaries(saved),session:currentSession,saveApplication:clone(application)};
    const client=new ProfilesClient(async request=>{calls.push(clone(request));return reply;});
    const result=await client.editorSave(document,1,[]);
    assert.equal(result.document.revision,2);assert.deepEqual(result.saveApplication,application);
    assert.deepEqual(result.session,currentSession);assert.deepEqual(client.session,currentSession);
    assert.deepEqual(calls.map(call=>call.command),['profile_editor_save']);assert.equal(client.editor,null);
    result.saveApplication.error='Changed by caller';assert.deepEqual(reply.saveApplication,application);
    reply.saveApplication.state='changed-later';assert.equal(result.saveApplication.state,application.state);
  }
});

test('atomic editor save rejects incomplete pins, invalid revisions and protected builtin labels before transport', async () => {
  let calls=0;const client=new ProfilesClient(async()=>{calls++;return {}});const document=withResource();
  const pins=[{resourceId:'wheel',sourceId:'native:opaque',ports:[{profilePortId:'button',observedPortId:'button:0',expectedContractHash:'sha256:'+'a'.repeat(64)}]}];
  for(const value of [null,[{...pins[0],ports:[]}],[{...pins[0],resourceId:'missing'}],[{...pins[0],ports:[{...pins[0].ports[0],profilePortId:'missing'}]}]]) await assert.rejects(client.editorSave(document,1,value));
  for(const revision of [0,2,true,'1',NaN,Number.MAX_SAFE_INTEGER+1]) await assert.rejects(client.editorSave(document,revision,pins));
  await assert.rejects(client.editorSave(document,null,pins));await assert.rejects(client.editorSave({...document,revision:2,id:'4bef570c-7bfa-4fac-85d4-e84b4239bd3d'},null,pins));await assert.rejects(client.editorSave({...document,name:'Renamed builtin'},1,pins));await assert.rejects(client.editorSave({...document,schemaVersion:1},1,pins));assert.equal(calls,0);
});

test('atomic editor save validates complete native acknowledgement and preserves session after failures', async () => {
  const document={...withResource(),id:'4bef570c-7bfa-4fac-85d4-e84b4239bd3d'}, pins=[];
  let reply={document,assignments:pins,session:nativeSession()}, fail=false;
  const client=new ProfilesClient(async request=>{if(fail) throw Error('revision conflict');return request.command==='profile_status'?{session:nativeSession()}:reply});await client.status();const session=client.session;
  for(const bad of [{assignments:pins,session:nativeSession()},{document,session:nativeSession()},{document,assignments:pins},{document:{...document,id:DEFAULT_PROFILE_ID},assignments:pins,session:nativeSession()},{document:{...document,revision:2},assignments:pins,session:nativeSession()}]){reply=bad;await assert.rejects(client.editorSave(document,null,pins));assert.deepEqual(client.session,session);}
  fail=true;await assert.rejects(client.editorSave(document,null,pins),/revision conflict/);assert.deepEqual(client.session,session);assert.equal(client.editor,null);
});


test('atomic save requires bounded real matching native profile summaries', async () => {
  const document={...withResource(),id:'4bef570c-7bfa-4fac-85d4-e84b4239bd3d',name:'Flight'};
  const valid={document,assignments:[],profiles:editorSummaries(document),session:nativeSession()};
  let reply=valid;const client=new ProfilesClient(async()=>reply);
  assert.equal((await client.editorSave(document,null,[])).profiles.length,2);
  for(const profiles of [undefined,[],[valid.profiles[0]],Array(33).fill(valid.profiles[0]),[valid.profiles[0],{...valid.profiles[1],name:'Different'}],[valid.profiles[0],{...valid.profiles[1],revision:2}],[valid.profiles[0],{...valid.profiles[1],isDefault:true}],[valid.profiles[0],{...valid.profiles[1],semanticHash:''}],[valid.profiles[0],valid.profiles[1],valid.profiles[1]]]) {reply={...valid,profiles};await assert.rejects(client.editorSave(document,null,[]));}
});

test('canonical action contracts preserve an explicit restoration policy without changing legacy shape', () => {
  const contract={delivery:'action',parameters:[],semantics:'setter',endpoint:'lamp',readable:true,display:null,ownership:{scope:'endpoint',maxLeaseMs:5000}};
  assert.equal(profileContractError(contract,'input'),'');
  assert.equal(profileContractError({...contract,ownership:{...contract.ownership,restorePolicy:'if-unchanged'}},'input'),'');
  for(const restorePolicy of [null,undefined,'always',true]) assert.match(profileContractError({...contract,ownership:{...contract.ownership,restorePolicy}},'input'),/ownership/);
  assert.match(profileContractError({...contract,ownership:{...contract.ownership,restorePolicy:'if-unchanged',secret:'no'}},'input'),/ownership/);
});

test('portable action contracts retain atomic fallback advertisement separately from legacy restore policy',()=>{
 const contract={delivery:'action',parameters:[],semantics:'setter',endpoint:'lamp',readable:true,display:null,ownership:{scope:'endpoint',maxLeaseMs:5000,restorePolicy:'if-unchanged',fallbackPolicy:'capture-at-claim'}};
 assert.equal(profileContractError(contract,'input'),'');for(const fallbackPolicy of [null,undefined,'always',true])assert.match(profileContractError({...contract,ownership:{...contract.ownership,fallbackPolicy}},'input'),/ownership/);const ownership={...contract.ownership};delete ownership.restorePolicy;assert.match(profileContractError({...contract,ownership},'input'),/ownership/);
});

test('vehicle-specific nodes survive import and export with one owner in a single game', async () => {
  const tab = { id: 'tab', gameId: 'dcs', vehicleId: 'training', vehicleName: 'Trainer', nodeIds: ['wheel'] };
  const doc = { ...blank(), resources: [resource()], eligibility: { gameIds: ['dcs'] }, vehicleTabs: [tab] };
  assert.deepEqual(parseProfileDocument(exportProfileDocument(doc)), doc);
  const sends = [];
  const client = new ProfilesClient(async request => { sends.push(request); });
  for (const changes of [
    { eligibility: { gameIds: ['dcs', 'another'] } },
    { vehicleTabs: [{ ...tab, vehicleId: ' training' }] },
    { vehicleTabs: [{ ...tab, gameId: 'another' }] },
    { vehicleTabs: [tab, { ...tab, id: 'other', nodeIds: [] }] },
    { vehicleTabs: [tab, { ...tab, id: 'other', vehicleId: 'alternate' }] },
    { vehicleTabs: [{ ...tab, nodeIds: ['missing'] }] },
  ]) {
    const source = JSON.stringify({ ...doc, ...changes });
    await assert.rejects(client.import(source), /vehicle/i);
  }
  assert.deepEqual(sends, []);
});

test('vehicle-specific keyboards can coexist only when they are never active together', async () => {
  const profile = parseProfileDocument(await readFile(
    new URL('../../tests/fixtures/profiles/desktop-only.json', import.meta.url), 'utf8',
  ));
  profile.eligibility.gameIds = ['dcs'];
  const keyboard = profile.desktopOutputs[0];
  profile.desktopOutputs.push({ ...clone(keyboard), id: 'alternate' });
  const tabs = profile.desktopOutputs.map(({ id }) => ({
    id: 'tab-' + id, gameId: 'dcs', vehicleId: id, vehicleName: id, nodeIds: [id],
  }));
  const separate = { ...profile, vehicleTabs: tabs };
  assert.deepEqual(parseProfileDocument(exportProfileDocument(separate)), separate);

  const writes = [];
  const client = new ProfilesClient(async message => { writes.push(message); });
  for (const vehicleTabs of [[], [tabs[0]], [{ ...tabs[0], nodeIds: ['desktop', 'alternate'] }]]) {
    const source = JSON.stringify({ ...profile, vehicleTabs });
    await assert.rejects(client.import(source), /active vehicle combination/i);
  }
  assert.deepEqual(writes, []);
});

test('exported routes preserve bends and handles and refuse ambiguous paths before saving', async () => {
  const binding = { id: 'wire', from: { nodeId: 'wheel', portId: 'button' }, to: { nodeId: 'panel', portId: 'lamp' } };
  const lamp = { ...port('lamp'), direction: 'input' };
  const document = { ...blank(), resources: [resource(), { ...resource(), id: 'panel', ports: [lamp] }], bindings: [binding] };
  const start = { x: 0, y: 0 }, end = { x: 10, y: 10 };
  const route = { bindingId: 'wire', points: [start, { x: 10, y: 0 }, end] };
  const handles = [{ x: 3, y: 0 }, { x: 10, y: 8 }];
  const profile = (...wireRoutes) => ({ ...document, editor: { ...document.editor, wireRoutes } });
  for (const path of [
    route,
    { ...route, handles },
    { ...route, automatic: true, handles: [] },
    { ...route, points: [...route.points].reverse(), handles: [start, ...handles, end] },
  ]) {
    const value = profile(path);
    assert.deepEqual(parseProfileDocument(exportProfileDocument(value)), value);
  }
  const writes = [];
  const client = new ProfilesClient(async request => { writes.push(request); });
  for (const invalid of [
    profile(route, route),
    profile({ ...route, bindingId: 'unknown' }),
    profile({ ...route, points: [start, end] }),
    profile({ ...route, points: [start, start] }),
    profile({ ...route, handles: [start, start] }),
    profile({ ...route, handles: [{ x: 3, y: 8 }] }),
    profile({ ...route, handles: [{ x: 11, y: 0 }] }),
    profile({ ...route, handles: [{ x: 10, y: -1 }] }),
    profile({ ...route, automatic: 'yes' }),
    profile({ ...route, points: [start, { x: 1_000_001, y: 0 }] }),
    profile({ ...route, handles, automatic: true }),
    profile({ ...route, handles: [{ x: 3 }] }),
  ]) {
    await assert.rejects(client.save(invalid), /paths|reroute/);
  }
  assert.deepEqual(writes, []);
});

test('text port alphabets accept distinct UTF-8 characters and respect the selected encoding', () => {
  const text = { type: 'text', encoding: 'utf8', maxBytes: 32, characters: 'ñ🚗' };
  assert.equal(profileScalarValid(text), true);
  assert.equal(profileScalarValid({ ...text, encoding: 'ascii' }), false);
  assert.equal(profileScalarValid({ ...text, characters: 'aa' }), false);
  assert.equal(profileScalarValid({ ...text, characters: 'x\ny' }), false);
});
