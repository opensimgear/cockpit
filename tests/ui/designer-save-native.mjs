import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {until} from '../../scripts/reactive/cdp.mjs';

export async function verifyMountedSaves({call, invoke, writer, reader, outsider, before, source, draft,
  openEditor, openArgs, changeTitle, readEditor, draftOf, editDraft, editArgs, mountedStatus}) {
  const revisions = state => ({
    expectedWorkspaceRevision:state.revision,expectedLibraryRevision:state.libraryRevision,
  });
  const prepareArgs = (editor,workspace) => ({
    operationId:randomUUID(),sessionId:editor.sessionId,expectedEditorRevision:editor.editorRevision,
    ...revisions(workspace),
  });
  const prepareSave = (client,args) => call(client,'designer_editor_prepare_save',args);
  const save = (client,args) => call(client,'designer_editor_save',args);
  const saveWidgetEditor = await openEditor(writer,openArgs('widget',{kind:'saved',id:source.id}));
  assert.equal(saveWidgetEditor.ok,true,JSON.stringify(saveWidgetEditor));
  const saveWidgetTitle = 'Toggle saved through MCP';
  await changeTitle('Widget name',saveWidgetTitle);
  const widgetDraft = await readEditor(writer,saveWidgetEditor.data.sessionId);
  const prepareWidgetArgs = prepareArgs(widgetDraft.data,before.data);
  assert.equal((await prepareSave(outsider,prepareWidgetArgs)).ok,false);
  await assert.rejects(() => prepareSave(reader,prepareWidgetArgs),/does not permit changes/i);
  const widgetPlan = await prepareSave(writer,prepareWidgetArgs);
  assert.equal(widgetPlan.ok,true,JSON.stringify(widgetPlan));
  assert.match(widgetPlan.data.expectedBuild.artifactHash,/^sha256:[a-f0-9]{64}$/);
  assert.equal(widgetPlan.data.expectedBuild.target.kind,'browser');
  assert.ok(widgetPlan.data.expectedBuild.target.width > 0);
  assert.deepEqual(await call(writer,'designer_workspace_read',{}),before);
  const saveWidgetArgs = {...prepareWidgetArgs,operationId:randomUUID(),expectedBuild:widgetPlan.data.expectedBuild};
  assert.equal((await save(outsider,saveWidgetArgs)).ok,false);
  assert.equal((await save(writer,{...saveWidgetArgs,operationId:randomUUID(),expectedBuild:{
    ...saveWidgetArgs.expectedBuild,artifactHash:'sha256:'+'0'.repeat(64),
  }})).ok,false);
  assert.deepEqual(await call(writer,'designer_workspace_read',{}),before);
  const widgetSaved = await save(writer,saveWidgetArgs);
  assert.equal(widgetSaved.ok,true,JSON.stringify(widgetSaved));
  assert.equal(widgetSaved.data.artifactHash,widgetPlan.data.expectedBuild.artifactHash);
  assert.equal(widgetSaved.data.revision,before.data.revision+1);
  assert.equal(widgetSaved.data.libraryRevision,before.data.libraryRevision+1);
  assert.deepEqual(await save(writer,saveWidgetArgs),widgetSaved);
  assert.equal((await readEditor(writer,widgetDraft.data.sessionId)).ok,false);
  await until(async () => !(await mountedStatus()).ok);
  const afterWidget = await invoke('persistence_workspace',{request:{operation:'read'}});
  assert.equal(afterWidget.value.sources.find(item=>item.id===source.id).title,saveWidgetTitle);

  const savePanelEditor = await openEditor(writer,{
    ...openArgs('panel',{kind:'blank'}),...revisions(widgetSaved.data),
  });
  assert.equal(savePanelEditor.ok,true,JSON.stringify(savePanelEditor));
  const draftToSave = {...draftOf(await readEditor(writer,savePanelEditor.data.sessionId)),title:'Panel saved through MCP'};
  draftToSave.widgets.push({...draft.widgets[0],pageId:draftToSave.pages[0].id});
  const panelEdited = await editDraft(writer,editArgs(savePanelEditor.data,{kind:'replace',draft:draftToSave}));
  assert.equal(panelEdited.ok,true,JSON.stringify(panelEdited));
  const preparePanelArgs = prepareArgs(panelEdited.data,widgetSaved.data);
  const panelPlan = await prepareSave(writer,preparePanelArgs);
  assert.equal(panelPlan.ok,true,JSON.stringify(panelPlan));
  assert.ok(panelPlan.data.expectedBuild.expectedHostToken);
  const savePanelArgs = {...preparePanelArgs,operationId:randomUUID(),expectedBuild:panelPlan.data.expectedBuild};
  const stalePanelSave = await save(writer,{...savePanelArgs,operationId:randomUUID(),expectedBuild:{
    ...savePanelArgs.expectedBuild,expectedHostToken:'stale-host-token',
  }});
  assert.equal(stalePanelSave.ok,false,JSON.stringify(stalePanelSave));
  assert.match(JSON.stringify(stalePanelSave),/assignments changed/i);
  assert.equal((await call(writer,'designer_workspace_read',{})).data.revision,widgetSaved.data.revision);
  const panelSaved = await save(writer,savePanelArgs);
  assert.equal(panelSaved.ok,true,JSON.stringify(panelSaved));
  assert.equal(panelSaved.data.selection.state,'committed',JSON.stringify(panelSaved));
  assert.equal(panelSaved.data.revision,widgetSaved.data.revision+1);
  assert.deepEqual(await save(writer,savePanelArgs),panelSaved);
  const afterPanel = await invoke('persistence_workspace',{request:{operation:'read'}});
  assert.equal(afterPanel.revision,panelSaved.data.revision);
  assert.equal(afterPanel.libraryRevision,panelSaved.data.libraryRevision);
  assert.deepEqual(afterPanel.value.drafts.find(item=>item.id===draftToSave.id),draftToSave);
  assert.equal(afterPanel.value.publications[draftToSave.id][0].publicationHash,panelSaved.data.artifactHash);
  const mountedSavedPanel = (await mountedStatus()).data;
  assert.equal(mountedSavedPanel.kind,'panel');
  assert.equal(mountedSavedPanel.dirty,false);
  assert.equal(mountedSavedPanel.editorRevision,panelSaved.data.editorRevision);
}
