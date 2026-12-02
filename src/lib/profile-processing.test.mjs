import assert from 'node:assert/strict';import test from 'node:test';import{readFile}from'node:fs/promises';import{loadModules}from'./test-module-loader.mjs';
const modules=await loadModules(['./profiles','./profile-inventory','./profile-graph','./profile-processing','./profile-transform-drafts']);
const {processingTemplate:make,processingNodeError:error,processingActionPack:pack,processingSummary:summary,processingUnitConversion:conversion,formattedTextSchema,PROCESSING_PRESETS}=modules.get('./profile-processing');
const {processingDerivedNode}=modules.get('./profile-transform-drafts');
const plain=value=>JSON.parse(JSON.stringify(value));const bool={type:'boolean'};const number=(min=-100,max=100,unit=null)=>({type:'number',min,max,unit});const integer=(min=-32768,max=32767)=>({type:'integer',min,max,unit:null});const state=(schema=bool)=>({delivery:'state',schema,freshnessMs:500,fallback:null});const event=(schema=bool)=>({delivery:'event',schema});
const action=(parameters=[],semantics='one-shot')=>({delivery:'action',parameters,semantics,endpoint:'device/endpoint',readable:semantics==='setter',display:null,ownership:null});
const assertValid=node=>assert.equal(error(node),'',node.name);

test('built-in summaries expose the actual rule parameters and change with timing, polarity and curve edits',()=>{
  const pulse=make('pulse','pulse');const before=summary(pulse);pulse.operation.rule.durationUs=125000;pulse.operation.rule.repeatUs=500000;
  assert.notEqual(summary(pulse),before);assert.ok(summary(pulse).includes('duration 125 ms'));assert.ok(summary(pulse).includes('repeat 500 ms'));assertValid(pulse);
  for(const preset of ['double-tap']){const node=make(preset,preset),before=summary(node);node.operation.rule.holdUs=750000;assert.notEqual(summary(node),before);for(const value of [preset,'hold 750 ms','double 250 ms','pulse 100 ms','explicit inputs: in'])assert.ok(summary(node).includes(value),value);}
  const macro=make('macro','macro');macro.operation.rule.steps[1].afterUs=123456;assertValid(macro);assert.ok(summary(macro).includes('2 steps'));assert.ok(summary(macro).includes('0 µs on → 123.456 ms off'));
  const rules=[
    [{kind:'axis',deadZone:120,invert:true,scale:950,curve:[{input:0,output:123},{input:32767,output:32767}]},['deadzone 120','inverted','scale 950','0→123']],
    [{kind:'axis',deadZone:0,invert:false,scale:1000,curve:[]},['normal','curve linear']],
    [{kind:'split',positive:true},['positive half']],[{kind:'split',positive:false},['negative half']],
    [{kind:'button-axis',range:'bipolar',pressed:32767,released:-32768},['bipolar','pressed 32767, released -32768']],
    [{kind:'threshold',press:20000,release:10000},['press 20000, release 10000']],
    ...['merge','chord','gate','toggle'].map(kind=>[{kind},[kind,'explicit inputs: in']]),
  ];
  for(const [rule,values]of rules){const node=make('identity','summary');node.operation={kind:'builtin',rule,inputs:['in']};const before=plain(node);for(const value of values)assert.ok(summary(node).includes(value),value);assert.deepEqual(plain(node),before);}
});
test('built-in summaries remain bounded UTF-8 previews with complete parameters available in the inspector',()=>{
  const node=make('macro','bounded');node.operation.rule.steps=Array.from({length:16},(_,index)=>({afterUs:index*3000000,pressed:index%2===0}));node.operation.inputs=Array.from({length:8},()=> 'é'.repeat(40));
  const text=summary(node);assert.ok(new TextEncoder().encode(text).length<256);assert.ok(text.endsWith('…'));assert.ok(!text.includes('�'));assert.ok(text.includes('16 steps'));assert.ok(text.includes('duration 45000 ms'));assert.equal(node.operation.rule.steps.length,16);
  const pulse=make('pulse','microseconds');pulse.operation.rule.durationUs=999;assert.ok(summary(pulse).includes('999 µs'));assert.ok(summary(pulse).includes('no repeat'));
});

test('numeric presets preserve raw ranges and expose every conversion, condition and formatting parameter',()=>{
  const numeric=['identity','declare-quantity','invert','scale','range-map','unit-convert','deadzone','curve','compare','hysteresis','format','fallback','constant','script'];
  for(const kind of numeric){const node=make(kind,`node-${kind}`,state(number(-100,100,kind==='unit-convert'?'ft':null)));assertValid(node);assert.equal(node.outputs.length,1);assert.equal(node.inputs.length,kind==='constant'?0:1);assert.ok(summary(node).length>0);}
  const range=make('range-map','axis-normalization',state(number(0,65535)),state(integer(0,32767)));assert.deepEqual(plain(range.operation),{kind:'range-map',inputMin:0,inputMax:65535,outputMin:0,outputMax:32767,rounding:'nearest'});assert.equal(range.outputs[0].contract.schema.type,'integer');assert.ok(summary(range).includes('65535'));
  const units=make('unit-convert','altitude',state(number(0,100000,'ft')),state(number(0,30480,'m')));assert.equal(units.operation.from,'ft');assert.equal(units.operation.to,'m');assert.ok(summary(units).includes('ft → m'));assertValid(units);
  const independent=make('range-map','independent',state(number(0,10)));independent.outputs[0].contract.schema.unit='m';assert.equal(independent.inputs[0].contract.schema.unit,null);assert.equal(make('constant','next').outputs[0].contract.schema.type,'boolean');
});
test('FormatNumber derives a provable glyph alphabet and maximum byte bound from its numeric range',()=>{
  const input={type:'number',min:0,max:65535,unit:null},operation={kind:'format',decimals:1,prefix:'ALT ',suffix:' m',rounding:'nearest',overflow:'reject'};
  const derived=formattedTextSchema(input,operation),target={type:'text',maxBytes:16,encoding:'ascii',characters:'ALT -0123456789.m'};
  assert.deepEqual(plain(derived),{type:'text',maxBytes:14,encoding:'ascii',characters:' -.0123456789ALTm'});
  const node=make('format','altitude',state(input),state(target));node.operation={...node.operation,...operation};
  const derivedNode=processingDerivedNode(node);
  assertValid(derivedNode);assert.deepEqual(plain(derivedNode.outputs[0].contract.schema),plain(derived));
  const {graphScalarFits}=modules.get('./profile-graph');assert.equal(graphScalarFits(derived,target),true);
  assert.equal(graphScalarFits({type:'text',maxBytes:16,encoding:'utf8'},target),false,'unbounded UTF-8 output cannot promise the ASCII glyph subset');
  assert.equal(graphScalarFits(derived,{...target,characters:'ALT 0123456789.m'}),false,'the target must support the sign possible for -0.0 at a zero lower bound');
  const carry=formattedTextSchema({type:'number',min:0,max:999.995,unit:null},{...operation,decimals:2,prefix:'',suffix:''});
  assert.equal(carry.maxBytes,8,'carry across 999.99 to 1000.00 needs four integer places plus sign, point and decimals');
  assert.ok(carry.characters.includes('-'));assert.ok(carry.characters.includes('.'));
});

test('ratio percentage preset uses explicit saturating unit conversion rather than normalizing the advertised source range',()=>{
  const input=state(number(0,100000,'ratio')),target=state(number(0,100,'%')),before=plain(input);
  const node=make('ratio-to-percent','rpm-percentage',input,target);assertValid(node);
  assert.deepEqual(plain(node.operation),{kind:'unit-convert',from:'ratio',to:'%',rounding:'none',clamp:true});
  assert.deepEqual(plain(node.inputs[0].contract),input);assert.deepEqual(plain(node.outputs[0].contract),target);
  assert.deepEqual(plain(input),before);assert.match(summary(node),/ratio → %.*clamp 0–100%/);
  const wider=make('ratio-to-percent','wide-gauge',input,state(number(-20,120,'%')));assert.deepEqual(plain(wider.outputs[0].contract.schema),number(0,100,'%'));assertValid(wider);
  const eventNode=make('ratio-to-percent','event-ratio',event(number(-2,4,'ratio')));assert.equal(eventNode.outputs[0].contract.delivery,'event');assertValid(eventNode);
  const integerRatio=make('ratio-to-percent','integer-ratio',state({...integer(0,2),unit:'ratio'}));assert.equal(integerRatio.outputs[0].contract.schema.type,'number');assertValid(integerRatio);
  assert.throws(()=>make('ratio-to-percent','raw-rpm',state(number(0,100000,'rpm')),target),/ratio source/);
  for(const schema of [number(1,100,'%'),number(0,99,'%'),number(0,100,'ratio'),{...integer(0,100),unit:'%'},bool])assert.throws(()=>make('ratio-to-percent','wrong-gauge',input,state(schema)),/full 0–100% range/);
  assert.throws(()=>make('ratio-to-percent','boolean',state()),/integer or number/);
});

test('unit conversion clamping is opt in, shape checked and does not bypass units, numeric safety or rounding requirements',()=>{
  assert.deepEqual(plain(conversion('ratio','%')),[100,0]);assert.deepEqual(plain(conversion('%','ratio')),[.01,0]);
  const input=state(number(-1,100000,'ratio')),target=state(number(0,100,'%'));
  assert.throws(()=>make('unit-convert','unbounded',input,target),/output range/);
  const node=make('ratio-to-percent','saturated',input,target);assertValid(node);
  for(const clamp of [false,undefined]){const edited=plain(node);if(clamp===undefined)delete edited.operation.clamp;else edited.operation.clamp=clamp;assert.match(error(edited),/output range/);}
  for(const clamp of [null,'true',1]){const edited=plain(node);edited.operation.clamp=clamp;assert.match(error(edited),/supported processing nodes/);}
  const wrongUnits=plain(node);wrongUnits.outputs[0].contract.schema.unit='rpm';assert.match(error(wrongUnits),/units/);
  const unsafe=plain(node);unsafe.inputs[0].contract.schema.max=Number.MAX_SAFE_INTEGER;assert.match(error(unsafe),/output range/);
  const lossy=plain(node);lossy.outputs[0].contract.schema.type='integer';assert.match(error(lossy),/rounding/);lossy.operation.rounding='nearest';assertValid(lossy);
  const changedDelivery=plain(node);changedDelivery.outputs[0].contract.delivery='event';delete changedDelivery.outputs[0].contract.freshnessMs;delete changedDelivery.outputs[0].contract.fallback;assert.ok(error(changedDelivery));
  const unchanged=make('unit-convert','plain-ratio',state(number(0,1,'ratio')),target);assert.equal(Object.hasOwn(unchanged.operation,'clamp'),false);assertValid(unchanged);assert.doesNotMatch(summary(unchanged),/clamp/);
});

test('quantity declaration is explicit and preserves raw numeric type, bounds and delivery without inferring a physical unit',()=>{
  for(const schema of [integer(0,65535),number(-123.5,30000.25)])for(const contract of [state(schema),event(schema)]){
    const before=plain(contract),node=make('declare-quantity','declared',contract,state(number(0,100,'ft')));
    assertValid(node);assert.deepEqual(plain(node.operation),{kind:'declare-quantity',quantity:'Raw count',unit:'count'});
    assert.deepEqual(plain(node.inputs[0].contract),before);assert.deepEqual(plain(node.outputs[0].contract.schema),{...schema,unit:'count'});assert.equal(node.outputs[0].contract.delivery,contract.delivery);
    assert.deepEqual(plain(contract),before);assert.ok(summary(node).includes('Raw count · declared count · value unchanged'));
  }
  const declared=make('declare-quantity','altitude',state(integer(0,65535)));declared.operation.quantity='Provider-reported altitude MSL';declared.operation.unit='ft';declared.outputs[0].contract.schema.unit='ft';assertValid(declared);
  assertValid(make('unit-convert','metres',declared.outputs[0].contract));assert.ok(summary(declared).includes('altitude MSL'));
  assert.throws(()=>make('declare-quantity','existing-unit',state(number(0,100,'ft'))),/unitless source/);assert.throws(()=>make('declare-quantity','boolean',state()),/integer or number/);
});

test('quantity declaration rejects changed values, delivery, typed units and malformed bounded author interpretations',()=>{
  const original=make('declare-quantity','raw',state(integer(0,65535)));
  for(const mutate of [node=>node.inputs[0].contract.schema.unit='count',node=>node.outputs[0].contract.schema.unit=null,node=>node.outputs[0].contract.schema.unit='ft',node=>node.outputs[0].contract.schema.min=1,node=>node.outputs[0].contract.schema.max=65536,node=>node.outputs[0].contract.schema.type='number',node=>node.outputs[0].contract.delivery='event',node=>node.inputs[0].contract.schema={type:'boolean'},node=>node.inputs.push({...plain(node.inputs[0]),id:'extra'})]){const node=plain(original);mutate(node);assert.ok(error(node),JSON.stringify(node));}
  for(const field of ['quantity','unit'])for(const value of ['', ' ', ' trimmed', 'trimmed ', '\u00a0trimmed', 'line\nbreak','bad\u007f', 'é'.repeat(65)]){const node=plain(original);node.operation[field]=value;if(field==='unit')node.outputs[0].contract.schema.unit=value;assert.ok(error(node),JSON.stringify({field,value}));}
  const bounded=plain(original);bounded.operation.quantity='é'.repeat(64);bounded.operation.unit='ü'.repeat(64);bounded.outputs[0].contract.schema.unit=bounded.operation.unit;assertValid(bounded);assert.ok(new TextEncoder().encode(summary(bounded)).length<=255);assert.ok(!summary(bounded).includes('�'));
  const scale=make('scale','scale',state(integer(0,65535)));scale.outputs[0].contract.schema.unit='ft';assert.match(error(scale),/units/);assert.throws(()=>make('unit-convert','raw-conversion',original.inputs[0].contract),/declared source unit/);
});
test('boolean logic and timing presets are explicit typed nodes with deterministic named ports and no implicit wires',()=>{
  for(const kind of ['not','gate','any','all','priority','event-edge','select','toggle','pulse','tap','double-tap','macro']){const node=make(kind,`node-${kind}`);assertValid(node);assert.equal(node.inputs.every(port=>port.direction==='input'),true);assert.equal(node.outputs.every(port=>port.direction==='output'),true);}
  const priority=make('priority','axis-priority',state(integer()));assert.deepEqual(plain(priority.operation.order),['first','second']);assert.ok(summary(priority).includes('first → second'));
  const macro=make('macro','macro');assert.deepEqual(plain(macro.operation.rule.steps),[{afterUs:0,pressed:true},{afterUs:100000,pressed:false}]);assert.ok(summary(macro).includes('explicit inputs: in'));
  const gate=make('gate','telemetry-gate',state(number()));assert.deepEqual(plain(gate.inputs.map(port=>port.id)),['gate','value']);assert.equal(gate.outputs[0].contract.schema.type,'number');
});
test('event conversion remains explicit and incompatible type or delivery choices fail before graph changes',()=>{
  assertValid(make('event-to-state','event-state',event(number())));assertValid(make('event-edge','number-change',state(number())));assert.equal(make('event-edge','number-change',state(number())).operation.edge,'change');
  assert.throws(()=>make('event-to-state','wrong',state()),/event source/);assert.throws(()=>make('priority','event-priority',event()),/Event to state/);assert.throws(()=>make('not','number-not',state(number())),/boolean/);assert.throws(()=>make('scale','bool-scale',state()),/integer or number/);assert.throws(()=>make('scale','action-scale',action()),/argument pack/);assert.throws(()=>make('unit-convert','unitless',state(number())),/declared source unit/);assert.throws(()=>make('unit-convert','unknown-unit',state(number(0,100,'unknown'))),/supported explicit/);assert.throws(()=>make('not-supported','unknown'),/supported visible/);
  assert.throws(()=>make('identity','invalid',state({...number(),min:NaN})),/valid declared/);
  const changed=make('event-edge','edge',state(number()));changed.operation.edge='rising';assert.ok(error(changed));
});
test('numeric edits reject overflow, unit mismatch, integer precision loss and invalid range/curve/hysteresis configuration',()=>{
  const scale=make('scale','scale',state(number(0,100)));scale.operation.factor=2;assert.match(error(scale),/output range/);scale.operation.factor=Infinity;assert.ok(error(scale));
  const ranged=make('range-map','range',state(number(0,10)));ranged.operation.inputMin=5;assert.ok(error(ranged));ranged.operation.inputMin=0;ranged.outputs[0].contract.schema.unit='m';assert.match(error(ranged),/units/);
  const precise=make('scale','precision',state(integer(0,10)));precise.operation.factor=.5;assert.match(error(precise),/rounding/);
  const dead=make('deadzone','dead',state(integer()));dead.operation.deadzonePercent=20;dead.operation.rounding='none';assert.ok(error(dead));
  const curve=make('curve','curve',state(number()));curve.operation.points.reverse();assert.ok(error(curve));
  const hysteresis=make('hysteresis','hysteresis',state(number()));hysteresis.operation.release=hysteresis.operation.press;assert.ok(error(hysteresis));hysteresis.operation.comparison='less-equal';hysteresis.operation.release=100;assertValid(hysteresis);
  const formatted=make('format','format',state(number()));formatted.operation.prefix='\n';assert.ok(error(formatted));
});
test('nearest rounding follows native negative-half behavior and supported conversion values cannot be mutated',()=>{
  const node=make('range-map','negative',state(number(-1,0)),state(integer(-1,0)));node.operation.outputMin=-.5;node.operation.outputMax=0;node.outputs[0].contract.schema.min=0;assert.match(error(node),/output range/);
  assert.deepEqual(plain(conversion('ft','m')),[381/1250,0]);const copy=conversion('ft','m');copy[0]=999;assert.deepEqual(plain(conversion('ft','m')),[381/1250,0]);assert.deepEqual(plain(conversion('any','any')),[1,0]);assert.equal(conversion('__proto__','constructor'),null);assert.equal(conversion('ft','seconds'),null);
});

test('deadzone percentages are independent of input scale and reject invalid ranges and percentages',()=>{
  for(const schema of [number(-1,1),number(0,100),integer(0,4095),integer()]){
    const node=make('deadzone','deadzone',state(schema));
    assert.equal(node.operation.centerPercent,50);assert.equal(node.operation.deadzonePercent,0);
    node.operation.deadzonePercent=10;assertValid(node);
    assert.match(summary(node),/Deadzone 10% · center 50%/);
    for(const key of ['centerPercent','deadzonePercent'])for(const invalid of [-1,101,Infinity,NaN]){
      const edited=plain(node);edited.operation[key]=invalid;assert.ok(error(edited));
    }
    for(const value of [0,100]){node.operation.centerPercent=value;node.operation.deadzonePercent=value;assertValid(node);}
  }
  assert.throws(()=>make('deadzone','constant-range',state(number(10,10))),/nonzero input range/);
});
test('atomic action pack creates every ordered argument and a distinct arbitrary event input even for reserved-looking argument names',()=>{
  const parameters=[{id:'fire',name:'Fire value',schema:bool},{id:'invoke',name:'Intensity',schema:number(0,100)},{id:'trigger',name:'Trigger label',schema:{type:'text',maxBytes:32,encoding:'utf8'}}],native=action(parameters);
  const node=pack('invoke-action',native,'action-pack',event({type:'enum',values:['press','release']}));assertValid(node);assert.deepEqual(plain(node.operation.arguments),['fire','invoke','trigger']);assert.equal(node.inputs[0].id,'fire-1');assert.equal(node.inputs[0].contract.delivery,'event');assert.equal(node.outputs[0].id,'invoke-1');assert.equal(node.outputs[0].contract.delivery,'invocation');assert.equal(node.outputs[0].contract.semantics,'one-shot');assert.equal(node.inputs[2].contract.schema.max,100);assert.ok(summary(node).includes('3 ordered arguments'));node.outputs[0].contract.parameters[0].name='Edited';assert.equal(native.parameters[0].name,'Fire value');
  const zero=pack('zero-argument-command',action(),'action-pack');assertValid(zero);assert.equal(zero.inputs.length,1);assert.deepEqual(plain(zero.operation.arguments),[]);
});
test('setter and one-shot semantics cannot collapse into an implicit raw value-to-action connection',()=>{
  const parameters=[{id:'value',name:'Value',schema:bool}];const setter=pack('setter',action(parameters,'setter'),'set-on-change');assertValid(setter);assert.equal(setter.inputs.length,1);assert.equal(setter.inputs[0].contract.delivery,'state');assert.ok(summary(setter).includes('On argument change'));
  assert.throws(()=>pack('wrong',action(parameters),'set-on-change'),/One-shot/);assert.throws(()=>pack('wrong',action(parameters),'action-pack',state()),/event trigger/);assert.throws(()=>pack('wrong',state(),'action-pack'),/advertised action/);
  const invalid=pack('invalid',action(parameters),'action-pack');invalid.inputs[1].contract={delivery:'event',schema:bool};assert.ok(error(invalid));invalid.inputs[1].contract=state();invalid.operation.arguments=['wrong'];assert.ok(error(invalid));
});
test('scripts retain bounded source, declared ports and typed parameters with an empty transaction starter',()=>{
  const node=make('script','script',state(number()));assertValid(node);assert.equal(node.inputs[0].id,'in');assert.equal(node.outputs[0].id,'out');assert.ok(node.operation.source.includes('transaction(ctx.state, #{}, [])'));assert.ok(!node.operation.source.includes('button('));assert.ok(summary(node).includes('1 declared inputs'));
  node.operation.parameters={threshold:5,label:'text',enabled:true};assertValid(node);node.operation.parameters.threshold=NaN;assert.ok(error(node));node.operation.parameters={};node.operation.source='é'.repeat(8193);assert.ok(error(node));
});
test('declared port and builtin bounds remain consistent with native validation',()=>{
  const node=make('not','not');node.inputs[0].id='out';assert.ok(error(node));node.inputs[0].id='in';node.inputs[0].direction='output';assert.ok(error(node));
  const pulse=make('pulse','pulse');pulse.operation.rule.repeatUs=pulse.operation.rule.durationUs;assert.ok(error(pulse));pulse.operation.rule.repeatUs=200000;assertValid(pulse);
  const macro=make('macro','macro');macro.operation.rule.steps[1].pressed=true;assert.ok(error(macro));
  const enumNode=make('event-to-state','enum',event({type:'enum',values:['one','two']}));enumNode.outputs[0].contract.schema.values.reverse();assert.ok(error(enumNode));
  assert.equal(PROCESSING_PRESETS.length,30);
});
test('native-validated fixed authoring fixture retains the exact generated preset and atomic invocation contracts',async()=>{
  const fixture=JSON.parse(await readFile(new URL('../../tests/fixtures/profile-authoring/visible-presets.json',import.meta.url),'utf8'));
  assert.equal(fixture.processingNodes.length,29);assert.equal(fixture.bindings.length,66);
  for(const node of fixture.processingNodes){let generated;const kind=node.id.slice('preset-'.length);if(kind==='action-pack'||kind==='set-on-change'){const binding=fixture.bindings.find(binding=>binding.from.nodeId===node.id),sink=fixture.resources.find(resource=>resource.id===binding.to.nodeId).ports.find(port=>port.id===binding.to.portId);generated=pack(node.id,sink.contract,kind);}else generated=make(kind,node.id,node.inputs[0]?.contract??node.outputs[0].contract);assert.deepEqual(plain(generated),node);assertValid(node);}
  assert.ok(!fixture.processingNodes.find(node=>node.operation.kind==='script').operation.source.includes('on_timer'));
});
