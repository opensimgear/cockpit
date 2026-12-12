import assert from 'node:assert/strict';
import {createHash, randomUUID} from 'node:crypto';
import {createServer} from 'node:net';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from './mcp-approval-page.mjs';
import {compileWidget, createToggleSource} from '../../packages/widget-compiler/src/index.ts';
import {compilePanelDraft, newCompiledDraft} from '../../src/lib/compiled-companion-library.ts';
import {panelControlValue} from '../../packages/widget-runtime/src/panel.ts';
import {verifyMountedSaves} from './designer-save-native.mjs';
import {verifyBoundedTextMcp} from './mcp-bounded-text-scenario.mjs';

async function unusedPort() {
  const server = createServer();
  await new Promise((resolve,reject) => server.once('error',reject).listen(0,'127.0.0.1',resolve));
  const {port} = server.address();
  await new Promise(resolve => server.close(resolve));
  return port;
}

test('native MCP compiles browser widgets and panels into private immutable artifacts', {
  skip: process.env.OSG_MCP_DESIGNER_COMPILER_NATIVE !== '1', timeout: 180_000,
}, async () => {
  const page = await nativePage();
  const invoke = async (name,args = {}) => {
    const data = JSON.stringify(args);
    const command = JSON.stringify(name);
    // Keep multi-megabyte fixture drafts out of a single inspector frame.
    // The WebView still submits one complete native command and revision.
    if (!process.env.OSG_MCP_WEBKIT_URL || data.length < 16_384)
      return page.evaluate(`window.__TAURI_INTERNALS__.invoke(${command},${data})`);
    const chunks = `window[${JSON.stringify(randomUUID())}]`;
    try {
      await page.evaluate(`(${chunks} = [], true)`);
      for (let offset = 0; offset < data.length; offset += 16_384)
        await page.evaluate(`${chunks}.push(${JSON.stringify(data.slice(offset,offset+16_384))})`);
      return await page.evaluate(`window.__TAURI_INTERNALS__.invoke(${command},JSON.parse(${chunks}.join('')))`);
    } finally {
      await page.evaluate(`delete ${chunks}`);
    }
  };
  const settings = () => invoke('mcp_settings_get');
  const configure = async (enabled,port) => invoke('mcp_settings_update', {settings:{
    enabled,port,expectedSettingsRevision:(await settings()).settingsRevision,
  }});
  const credentials = [], clients = [];
  let initial;
  const connect = async (endpoint,scope) => {
    const record = await invoke('mcp_credential_create', {
      name:`Designer compiler ${scope} fixture`,scope,expectedSettingsRevision:(await settings()).settingsRevision,
    });
    credentials.push(record.credential.id);
    const client = new Client({name:`Designer compiler ${scope} fixture`,version:'1'});
    clients.push(client);
    await client.connect(new StreamableHTTPClientTransport(new URL(endpoint), {
      requestInit:{headers:{Authorization:`Bearer ${record.token}`}},reconnectionOptions:{maxRetries:0},
    }));
    return client;
  };
  const call = async (client,name,args) => (await client.callTool({name,arguments:args})).structuredContent;
  try {
    await until(() => page.evaluate('typeof window.__TAURI_INTERNALS__?.invoke === "function"'));
    initial = await settings();
    assert.equal(initial.enabled,false,'Use an isolated dev Cockpit instance');
    const {endpoint} = await configure(true,await unusedPort());
    const writer = await connect(endpoint,'write'), reader = await connect(endpoint,'read');
    const tools = (await writer.listTools()).tools;
    assert.ok(tools.some(tool => tool.name === 'designer_compile_start'),'MCP exposes the shared designer compiler');
    assert.ok(tools.some(tool => tool.name === 'designer_try_begin'),'MCP exposes local designer Try');
    assert.ok(tools.some(tool => tool.name === 'designer_editor_attach'),'MCP exposes mounted designer inspection');
    assert.ok(tools.some(tool => tool.name === 'designer_editor_edit'),'MCP exposes mounted designer editing');
    assert.ok(tools.some(tool => tool.name === 'designer_editor_open'),'MCP opens the real designer for blank and saved drafts');
    assert.ok(tools.some(tool => tool.name === 'designer_editor_discard'),'MCP can discard exact designer drafts through trusted review');
    assert.ok(tools.some(tool => tool.name === 'designer_editor_save'),'MCP saves mounted designer widgets and panels');
    assert.ok(tools.some(tool => tool.name === 'designer_editor_prepare_save'),'MCP prepares the exact mounted build');
    await assert.rejects(() => invoke('designer_compiler_take'),/not allowed|cannot operate/i);
    await assert.rejects(() => invoke('designer_try_take'),/not allowed|cannot operate/i);
    const target = {kind:'browser',motion:false,audio:false};
    const source = createToggleSource();
    const request = {operationId:randomUUID(),input:{kind:'widget',source,parameters:{},width:24,height:24},target};
    await assert.rejects(() => call(reader,'designer_compile_start',request),/does not permit changes/i);
    const submit = async arguments_ => {
      const start = await call(writer,'designer_compile_start',arguments_);
      assert.equal(start.ok,true,JSON.stringify(start));
      const {compileId} = start.data;
      assert.equal((await call(writer,'designer_compile_start',arguments_)).data.compileId,compileId);
      assert.equal((await call(reader,'designer_compile_status',{compileId})).ok,false);
      const status = await until(() => call(writer,'designer_compile_status',{compileId}),
        current => ['completed','failed','cancelled'].includes(current?.data?.state), 30_000);
      assert.equal(status.data.state,'completed',JSON.stringify(status));
      const {artifactId,artifactHash,byteLength} = status.data.result;
      assert.match(artifactHash,/^sha256:[a-f0-9]{64}$/);
      const chunks = [];
      let offset = 0;
      do {
        const chunk = await call(writer,'designer_compiled_read',{artifactId,expectedHash:artifactHash,offset});
        assert.equal(chunk.ok,true,JSON.stringify(chunk));
        const bytes = Buffer.from(chunk.data.base64,'base64');
        assert.ok(bytes.length <= 48 * 1024);
        chunks.push(bytes);
        offset = chunk.data.nextOffset;
      } while (offset !== null);
      const artifact = Buffer.concat(chunks);
      assert.equal(artifact.length,byteLength);
      assert.equal('sha256:'+createHash('sha256').update(artifact).digest('hex'),artifactHash);
      assert.equal((await call(reader,'designer_compiled_read',{artifactId,expectedHash:artifactHash,offset:0})).ok,false);
      return {artifact:JSON.parse(artifact.toString('utf8')),compileId,artifactId,artifactHash};
    };
    await verifyBoundedTextMcp({call,writer,reader,submit,target});
    const savedPanel = newCompiledDraft('Saved panel fixture');
    const nativeWorkspace = await invoke('persistence_workspace',{request:{operation:'read'}});
    const workspaceWithPanel = nativeWorkspace.value ?? {sources:[],drafts:[],publications:{}};
    await invoke('persistence_workspace',{request:{
      operation:'write',expectedRevision:nativeWorkspace.revision,expectedLibraryRevision:nativeWorkspace.libraryRevision,
      value:{...workspaceWithPanel,drafts:[...workspaceWithPanel.drafts,savedPanel]},
    }});
    const before = await call(writer,'designer_workspace_read',{});
    const widgetResult = await submit(request);
    const widget = widgetResult.artifact;
    assert.ok(widget.artifact?.frames?.length > 0);
    assert.deepEqual(widget,await compileWidget(source,{width:24,height:24,motion:false,audio:false}));
    const outsider = await connect(endpoint,'write');
    const mountedStatus = () => call(writer,'designer_editor_status',{});
    const attachEditor = (client,state,operationId=randomUUID()) => call(client,'designer_editor_attach',{
      operationId,editorId:state.editorId,expectedEditorRevision:state.editorRevision,
    });
    const readEditor = (client,sessionId,expectedEditorRevision) => call(client,'designer_editor_inspect',{
      sessionId,...(expectedEditorRevision === undefined ? {} : {expectedEditorRevision}),
    });
    const draftOf = ({data}) => JSON.parse(Buffer.from(data.base64,'base64').toString('utf8'));
    const openArgs = (kind,source,visible) => ({
      operationId:randomUUID(),kind,source,
      expectedWorkspaceRevision:before.data.revision,expectedLibraryRevision:before.data.libraryRevision,
      ...(visible ? {expectedEditor:{editorId:visible.editorId,editorRevision:visible.editorRevision}} : {}),
    });
    const openEditor = (client,args) => call(client,'designer_editor_open',args);
    const rejectOpen = async (client,args,message) => {
      const response = await openEditor(client,args);
      assert.equal(response.ok,false,JSON.stringify(response));
      assert.match(JSON.stringify(response),message);
    };
    const editArgs = (state,edit) => ({
      operationId:randomUUID(),sessionId:state.sessionId,expectedEditorRevision:state.editorRevision,edit,
    });
    const editDraft = (client,args) => call(client,'designer_editor_edit',args);
    const discardArgs = state => ({
      operationId:randomUUID(),sessionId:state.sessionId,expectedEditorRevision:state.editorRevision,
    });
    const discard = (client,args) => call(client,'designer_editor_discard',args);
    const decideDiscard = async (proposal,approved) => {
      assert.equal(proposal.data?.state,'awaiting-approval',JSON.stringify(proposal));
      const review = await until(() => invoke('mcp_approval_review'),
        current => current?.proposalId === proposal.data.proposalId);
      await invoke('mcp_approval_respond',{proposalId:review.proposalId,approved,password:null});
    };
    const discardStatus = args => until(
      () => call(writer,'operation_status',{operationId:args.operationId}),
      current => !['awaiting-approval','executing'].includes(current?.data?.state),
    );
    const editorValue = label => page.evaluate(`document.querySelector(${JSON.stringify('[aria-label="'+label+'"]')}).value`);
    const click = async selector => {
      await until(() => page.evaluate(`!!document.querySelector(${JSON.stringify(selector)})`));
      await page.evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);
    };
    const changeTitle = async (label,title) => {
      await page.evaluate(`(() => {
        const input = document.querySelector('[aria-label="' + ${JSON.stringify(label)} + '"]');
        input.value = ${JSON.stringify(title)};
        input.dispatchEvent(new Event('change',{bubbles:true}));
      })()`);
    };
    const back = async selector => {
      await page.evaluate(`window.confirm = () => true`);
      await click(selector);
      await until(async () => !(await mountedStatus()).ok);
    };
    const savedPanelArgs = openArgs('panel',{kind:'saved',id:savedPanel.id});
    await assert.rejects(() => openEditor(reader,savedPanelArgs),/does not permit changes/i);
    await rejectOpen(writer,{
      ...savedPanelArgs,operationId:randomUUID(),expectedWorkspaceRevision:before.data.revision+1,
    },/workspace changed/i);
    await rejectOpen(writer,{
      ...savedPanelArgs,operationId:randomUUID(),expectedLibraryRevision:before.data.libraryRevision+1,
    },/workspace changed/i);
    await rejectOpen(writer,openArgs('widget',{kind:'saved',id:'missing-widget'}),/source no longer exists/i);
    assert.equal((await mountedStatus()).ok,false);
    const openedPanel = await openEditor(writer,savedPanelArgs);
    assert.equal(openedPanel.ok,true,JSON.stringify(openedPanel));
    assert.equal(openedPanel.data.revision,before.data.revision);
    assert.equal(openedPanel.data.libraryRevision,before.data.libraryRevision);
    assert.equal(await editorValue('Panel name'),savedPanel.title);
    assert.deepEqual(draftOf(await readEditor(writer,openedPanel.data.sessionId)),savedPanel);
    assert.deepEqual(await openEditor(writer,savedPanelArgs),openedPanel);
    const savedWidgetArgs = openArgs('widget',{kind:'saved',id:source.id},openedPanel.data);
    await rejectOpen(outsider,savedWidgetArgs,/different MCP client/i);
    await rejectOpen(writer,openArgs('widget',{kind:'saved',id:source.id},{
      ...openedPanel.data,editorRevision:openedPanel.data.editorRevision+1,
    }),/observed editor has changed/i);
    assert.equal(await editorValue('Panel name'),savedPanel.title);
    const openedWidget = await openEditor(writer,savedWidgetArgs);
    assert.equal(openedWidget.ok,true,JSON.stringify(openedWidget));
    assert.equal((await readEditor(writer,openedPanel.data.sessionId)).ok,false);
    await until(() => page.evaluate(`!!document.querySelector('section.generic-designer')`));
    const widgetMounted = await mountedStatus();
    assert.equal(widgetMounted.ok,true,JSON.stringify(widgetMounted));
    const widgetStatus = widgetMounted.data;
    assert.equal(widgetStatus.kind,'widget');
    assert.equal(widgetStatus.dirty,false);
    assert.equal(widgetStatus.draft,undefined);
    await assert.rejects(() => attachEditor(reader,widgetStatus),/does not permit changes/i);
    const operationId = randomUUID();
    const widgetEditor = (await attachEditor(writer,widgetStatus,operationId)).data;
    assert.equal(widgetEditor.sessionId,openedWidget.data.sessionId);
    assert.equal((await attachEditor(writer,widgetStatus,operationId)).data.sessionId,widgetEditor.sessionId);
    assert.equal((await attachEditor(outsider,widgetStatus)).ok,false);
    assert.equal((await readEditor(outsider,widgetEditor.sessionId)).ok,false);
    await changeTitle('Widget name','Unsaved MCP inspection fixture');
    assert.equal((await readEditor(writer,widgetEditor.sessionId,widgetStatus.editorRevision)).ok,false);
    assert.equal((await editDraft(writer,editArgs(widgetEditor,{kind:'undo'}))).ok,false);
    const editedWidget = await readEditor(writer,widgetEditor.sessionId);
    assert.equal(draftOf(editedWidget).title,'Unsaved MCP inspection fixture');
    assert.equal(editedWidget.data.canUndo,true);
    await page.evaluate(`(() => {window.designerOpenPrompts=0; window.confirm=()=>{window.designerOpenPrompts++;return false;}})()`);
    await rejectOpen(writer,openArgs('panel',{kind:'blank'},editedWidget.data),/unsaved changes/i);
    assert.equal(await page.evaluate('window.designerOpenPrompts'),0);
    assert.equal(await editorValue('Widget name'),'Unsaved MCP inspection fixture');
    await click('section.generic-designer [aria-label="Undo"]');
    const undoneWidget = await readEditor(writer,widgetEditor.sessionId);
    assert.equal(draftOf(undoneWidget).title,'Toggle');
    assert.equal(undoneWidget.data.canRedo,true);
    await click('section.generic-designer [aria-label="Redo"]');
    const beforeRemote = await readEditor(writer,widgetEditor.sessionId);
    assert.equal(draftOf(beforeRemote).title,'Unsaved MCP inspection fixture');
    await page.evaluate(`[...document.querySelectorAll('nav[aria-label="Designer workspaces"] button')].find(button=>button.textContent.trim()==='Preview').click()`);
    await until(() => page.evaluate(`!!document.querySelector('.try-canvas .compiled-widget canvas')`));
    const replacement = {...draftOf(beforeRemote),title:'Widget changed through MCP'};
    const requestEdit = editArgs(beforeRemote.data,{kind:'replace',draft:replacement});
    assert.equal((await editDraft(outsider,requestEdit)).ok,false);
    await assert.rejects(() => editDraft(reader,requestEdit),/does not permit changes/i);
    const changed = await editDraft(writer,requestEdit);
    assert.equal(changed.ok,true,JSON.stringify(changed));
    assert.ok(changed.data.editorRevision > beforeRemote.data.editorRevision);
    assert.equal(await editorValue('Widget name'),replacement.title);
    assert.deepEqual(draftOf(await readEditor(writer,widgetEditor.sessionId)),replacement);
    assert.equal(await page.evaluate(`document.querySelector('.generic-designer .buildbar [role="status"]').textContent`),'Compile required');
    assert.equal(await page.evaluate(`!!document.querySelector('.try-canvas .compiled-widget')`),false);
    assert.deepEqual(await editDraft(writer,requestEdit),changed);
    assert.equal((await editDraft(writer,editArgs(beforeRemote.data,{kind:'undo'}))).ok,false);
    assert.equal((await editDraft(writer,editArgs(changed.data,{
      kind:'replace',draft:{...replacement,id:'replacement-widget'},
    }))).ok,false);
    assert.equal(await editorValue('Widget name'),replacement.title);
    const undoRemote = await editDraft(writer,editArgs(changed.data,{kind:'undo'}));
    assert.equal(undoRemote.ok,true,JSON.stringify(undoRemote));
    assert.equal(await editorValue('Widget name'),'Unsaved MCP inspection fixture');
    const redoRemote = await editDraft(writer,editArgs(undoRemote.data,{kind:'redo'}));
    assert.equal(redoRemote.ok,true,JSON.stringify(redoRemote));
    assert.equal(await editorValue('Widget name'),replacement.title);
    assert.equal((await call(writer,'designer_editor_release',{
      operationId:randomUUID(),sessionId:widgetEditor.sessionId,
    })).data.released,true);
    assert.equal((await readEditor(writer,widgetEditor.sessionId)).ok,false);
    await back('section.generic-designer button.header-back');

    const blankPanel = await openEditor(writer,openArgs('panel',{kind:'blank'}));
    assert.equal(blankPanel.ok,true,JSON.stringify(blankPanel));
    await until(() => page.evaluate(`!!document.querySelector('[aria-label="Panel configuration"]')`));
    const panelMounted = await mountedStatus();
    assert.equal(panelMounted.ok,true,JSON.stringify(panelMounted));
    const panelStatus = panelMounted.data;
    assert.equal(panelStatus.kind,'panel');
    assert.equal(panelStatus.dirty,true);
    const panelEditor = (await attachEditor(writer,panelStatus)).data;
    assert.equal(panelEditor.sessionId,blankPanel.data.sessionId);
    await changeTitle('Panel name','Unsaved panel inspection fixture');
    const beforePanelEdit = await readEditor(writer,panelEditor.sessionId);
    assert.equal(draftOf(beforePanelEdit).title,'Unsaved panel inspection fixture');
    const panelReplacement = {...draftOf(beforePanelEdit),title:'Panel changed through MCP'};
    const panelBytes = Buffer.from(JSON.stringify(panelReplacement));
    const editorUpload = await call(writer,'designer_editor_upload_begin',{
      operationId:randomUUID(),byteLength:panelBytes.length,expectedHash:'sha256:'+createHash('sha256').update(panelBytes).digest('hex'),
    });
    assert.equal(editorUpload.ok,true,JSON.stringify(editorUpload));
    const panelUploadId = editorUpload.data.uploadId;
    for (let offset=0;offset<panelBytes.length;offset+=64) {
      const chunk = await call(writer,'designer_editor_upload_chunk',{
        uploadId:panelUploadId,offset,base64:panelBytes.subarray(offset,offset+64).toString('base64'),
      });
      assert.equal(chunk.ok,true,JSON.stringify(chunk));
    }
    const changedPanel = await editDraft(writer,editArgs(beforePanelEdit.data,{kind:'replace',uploadId:panelUploadId}));
    assert.equal(changedPanel.ok,true,JSON.stringify(changedPanel));
    assert.equal(await editorValue('Panel name'),panelReplacement.title);
    assert.deepEqual(draftOf(await readEditor(writer,panelEditor.sessionId)),panelReplacement);
    const invalidPanel = await editDraft(writer,editArgs(changedPanel.data,{kind:'replace',draft:{...panelReplacement,pages:[]}}));
    assert.equal(invalidPanel.ok,false);
    assert.equal((await readEditor(writer,panelEditor.sessionId)).data.editorRevision,changedPanel.data.editorRevision);
    const undonePanel = await editDraft(writer,editArgs(changedPanel.data,{kind:'undo'}));
    assert.equal(undonePanel.ok,true,JSON.stringify(undonePanel));
    assert.equal(await editorValue('Panel name'),'Unsaved panel inspection fixture');
    await page.evaluate(`(() => {window.designerDiscardPrompts=0; window.confirm=()=>{window.designerDiscardPrompts++;return false;}})()`);
    const rejectedDiscard = discardArgs(undonePanel.data);
    await assert.rejects(() => discard(reader,rejectedDiscard),/does not permit changes/i);
    assert.equal((await discard(outsider,rejectedDiscard)).ok,false);
    const spoofedDiscard = await discard(writer,{...rejectedDiscard,approvedDirty:true});
    assert.equal(spoofedDiscard.error.code,'invalid_arguments',JSON.stringify(spoofedDiscard));
    assert.equal(await invoke('mcp_approval_review'),null);
    await decideDiscard(await discard(writer,rejectedDiscard),false);
    assert.equal((await discardStatus(rejectedDiscard)).data.state,'rejected');
    assert.equal(await editorValue('Panel name'),'Unsaved panel inspection fixture');
    const staleDiscard = discardArgs(undonePanel.data);
    const staleReview = await discard(writer,staleDiscard);
    await changeTitle('Panel name','Changed while under review');
    await decideDiscard(staleReview,true);
    assert.equal((await discardStatus(staleDiscard)).data.state,'stale');
    assert.equal(await editorValue('Panel name'),'Changed while under review');
    const latestPanel = await readEditor(writer,panelEditor.sessionId);
    const approvedDiscard = discardArgs(latestPanel.data);
    const pendingDiscard = await discard(writer,approvedDiscard);
    assert.equal(pendingDiscard.data.state,'awaiting-approval',JSON.stringify(pendingDiscard));
    assert.equal(await editorValue('Panel name'),'Changed while under review');
    await decideDiscard(pendingDiscard,true);
    const discardedPanel = await discardStatus(approvedDiscard);
    assert.equal(discardedPanel.data.state,'completed',JSON.stringify(discardedPanel));
    assert.equal(discardedPanel.data.result.data.discarded,true);
    assert.equal(discardedPanel.data.result.data.revision,before.data.revision);
    assert.equal(discardedPanel.data.result.data.libraryRevision,before.data.libraryRevision);
    assert.deepEqual(await discard(writer,approvedDiscard),discardedPanel.data.result);
    assert.equal((await readEditor(writer,panelEditor.sessionId)).ok,false);
    assert.equal(await page.evaluate(`!!document.querySelector('[aria-label="Panel configuration"]')`),false);
    const blankWidget = await openEditor(writer,openArgs('widget',{kind:'blank'}));
    assert.equal(blankWidget.ok,true,JSON.stringify(blankWidget));
    assert.notEqual(draftOf(await readEditor(writer,blankWidget.data.sessionId)).id,source.id);
    const originalTitle = await editorValue('Widget name');
    await page.evaluate(`(() => {
      const input=document.querySelector('[aria-label="Widget name"]');
      input.focus(); input.value='Typed before blur';
      input.dispatchEvent(new Event('input',{bubbles:true}));
    })()`);
    const blockedDiscard = await discard(writer,discardArgs(blankWidget.data));
    assert.equal(blockedDiscard.ok,false,JSON.stringify(blockedDiscard));
    assert.match(JSON.stringify(blockedDiscard),/busy/i);
    assert.equal(await editorValue('Widget name'),'Typed before blur');
    await changeTitle('Widget name',originalTitle);
    const cleanWidget = await readEditor(writer,blankWidget.data.sessionId);
    assert.equal(cleanWidget.data.dirty,false);
    const cleanDiscard = await discard(writer,discardArgs(cleanWidget.data));
    assert.equal(cleanDiscard.ok,true,JSON.stringify(cleanDiscard));
    assert.equal(cleanDiscard.data.discarded,true);
    assert.equal(await invoke('mcp_approval_review'),null);
    assert.equal(await page.evaluate('window.designerDiscardPrompts'),0);
    assert.equal(await page.evaluate(`!!document.querySelector('section.generic-designer')`),false);
    assert.deepEqual(await call(writer,'designer_workspace_read',{}),before);
    const begin = async (result, pageId) => {
      const args = {operationId:randomUUID(),artifactId:result.artifactId,expectedHash:result.artifactHash,
        ...(pageId ? {pageId} : {})};
      const ready = await call(writer,'designer_try_begin',args);
      assert.equal(ready.ok,true,JSON.stringify(ready));
      assert.equal(ready.data.state,'ready');
      assert.equal(ready.data.sequence,0);
      assert.equal((await call(writer,'designer_try_begin',args)).data.tryId,ready.data.tryId);
      assert.equal((await call(outsider,'designer_try_begin',{...args,operationId:randomUUID()})).ok,false);
      return ready.data.tryId;
    };
    const tryArgs = (tryId,expectedSequence,events,advanceMs=0) => ({
      operationId:randomUUID(),tryId,expectedSequence,events,advanceMs,
    });
    const simulate = args => call(writer,'designer_try_step',args);
    const end = tryId => call(writer,'designer_try_end',{operationId:randomUUID(),tryId});
    const widgetTry = await begin(widgetResult);
    const press = {kind:'input',event:'activate'};
    const first = tryArgs(widgetTry,0,[press],12);
    assert.equal((await call(outsider,'designer_try_step',first)).ok,false);
    await assert.rejects(() => call(reader,'designer_try_step',first),/does not permit changes/i);
    const activated = await simulate(first);
    assert.equal(activated.ok,true,JSON.stringify(activated));
    assert.equal(activated.data.sequence,1);
    assert.deepEqual(activated.data.requestedOutputs.map(output => output.value),[true]);
    assert.deepEqual((await simulate(first)).data,activated.data);
    assert.equal((await simulate(tryArgs(widgetTry,0,[press]))).ok,false);
    assert.equal((await simulate(tryArgs(widgetTry,1,[press,{kind:'input',event:'unknown'}]))).ok,false);
    const afterRejected = await simulate(tryArgs(widgetTry,1,[press],8));
    assert.equal(afterRejected.data.sequence,2);
    assert.deepEqual(afterRejected.data.requestedOutputs.map(output => output.value),[false]);
    assert.equal((await end(widgetTry)).data.state,'ended');
    assert.equal((await end(widgetTry)).data.state,'already-ended');
    assert.equal((await simulate(tryArgs(widgetTry,2,[press]))).ok,false);
    const draft = newCompiledDraft('Compiler fixture',320,320);
    draft.pages.push({id:'2page',title:'Second',width:320,height:320});
    draft.widgets.push({id:'toggle',sourceId:source.id,pageId:draft.pages[0].id,label:'Toggle',
      parameters:{},bounds:{x:.125,y:.125,width:.125,height:.125}});
    draft.widgets.push({...draft.widgets[0],id:'2toggle',pageId:'2page'});
    const input = {kind:'panel',draft,sources:[source]};
    const inputBytes = Buffer.from(JSON.stringify(input));
    const upload = await call(writer,'designer_compile_upload_begin',{operationId:randomUUID(),
      byteLength:inputBytes.length,expectedHash:'sha256:'+createHash('sha256').update(inputBytes).digest('hex')});
    assert.equal(upload.ok,true,JSON.stringify(upload));
    const chunk = {uploadId:upload.data.uploadId,offset:0,base64:inputBytes.toString('base64')};
    assert.equal((await call(reader,'designer_compile_status',{compileId:widgetResult.compileId})).ok,false);
    assert.equal((await call(writer,'designer_compile_upload_chunk',chunk)).data.complete,true);
    assert.equal((await call(writer,'designer_compile_upload_chunk',chunk)).data.offset,inputBytes.length);
    const panel = await submit({operationId:randomUUID(),input:{kind:'uploaded',uploadId:chunk.uploadId},target});
    assert.deepEqual(panel.artifact,await compilePanelDraft(draft,[source],{motion:false,audio:false}));
    const panelTry = await begin(panel,draft.pages[0].id);
    assert.equal((await simulate(tryArgs(panelTry,0,[{...press,widgetId:'2toggle'}]))).ok,false);
    const requested = await simulate(tryArgs(panelTry,0,[{kind:'page',pageId:'2page'},{...press,widgetId:'2toggle'}],20));
    assert.equal(requested.ok,true,JSON.stringify(requested));
    assert.equal(requested.data.sequence,1);
    const output = panelControlValue(panel.artifact,'2toggle','toggle',true);
    assert.deepEqual(requested.data.requestedOutputs.map(({controlId,value})=>({controlId,value})),[output]);
    const placement = panel.artifact.document.presentation.widgets.find(item => item.id === '2toggle');
    const feedback = panel.artifact.document.ui.feedbackWidgets.find(item => item.id === placement.outputBindings[0].feedbackId);
    const injected = await simulate(tryArgs(panelTry,1,[{kind:'feedback',channelId:feedback.channelId,
      sample:{status:'fresh',value:true,provenance:'game-confirmed',sourceKind:'simulator'}}]));
    assert.equal(injected.ok,true,JSON.stringify(injected));
    assert.equal(injected.data.sequence,2);
    assert.deepEqual(injected.data.requestedOutputs,[]);
    assert.equal((await end(panelTry)).data.state,'ended');
    assert.equal((await end(await begin(widgetResult))).data.state,'ended');
    const noCancel = await call(writer,'designer_compile_cancel',{operationId:randomUUID(),compileId:panel.compileId});
    assert.equal(noCancel.data.state,'already-terminal');
    const longDraft = structuredClone(draft);
    longDraft.widgets = Array.from({length:24},(_,index) => ({
      ...draft.widgets[0],id:`cancel-${index}`,pageId:draft.pages[index%2].id,
      bounds:{x:0,y:0,width:.125+index*.005,height:.125},
    }));
    const pending = await call(writer,'designer_compile_start',{operationId:randomUUID(),
      input:{kind:'panel',draft:longDraft,sources:[source]},target});
    assert.equal(pending.ok,true,JSON.stringify(pending));
    const ids = {compileId:pending.data.compileId};
    assert.equal((await call(writer,'designer_compile_cancel',{operationId:randomUUID(),...ids})).data.state,'cancelled');
    const cancelled = await call(writer,'designer_compile_status',ids);
    assert.equal(cancelled.data.state,'cancelled');
    assert.equal(cancelled.data.result,undefined);
    assert.deepEqual(await call(writer,'designer_workspace_read',{}),before);

    await verifyMountedSaves({call,invoke,writer,reader,outsider,before,source,draft,
      openEditor,openArgs,changeTitle,readEditor,draftOf,editDraft,editArgs,mountedStatus});
    console.log(JSON.stringify({widgetCompiled:true,panelUploadedAndCompiled:true,artifactHashVerified:true,mountedDraftsVerified:true,mountedEditsVerified:true,mountedOpenVerified:true,designerDiscardVerified:true,
      ownershipVerified:true,exactReplayVerified:true,cancelledWithoutArtifact:true,workspaceUnchangedUntilSave:true,
      designerWidgetSaveVerified:true,designerPanelSaveVerified:true,staleBuildAndHostTokenRejected:true,
      widgetTryVerified:true,panelPageSelectionVerified:true,rejectedStepRetainedState:true}));
  } finally {
    await Promise.allSettled(clients.map(client => client.close()));
    try {
      for (const id of credentials) {
        await invoke('mcp_credential_revoke',{id,expectedSettingsRevision:(await settings()).settingsRevision});
      }
      if (initial && (await settings()).enabled) await configure(false,initial.port);
    } finally { page.close(); }
  }
});
