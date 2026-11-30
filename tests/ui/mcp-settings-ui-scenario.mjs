import assert from 'node:assert/strict';

export async function desktopUiConflict({page,writer,ok,mutation}) {
  const until=async(operation,message)=>{
    for(let attempt=0;attempt<150;attempt++){
      const result=await operation();if(result)return result;
      await new Promise(resolve=>setTimeout(resolve,100));
    }
    throw Error(message);
  };
  const selector={scope:'desktop'},initial=await ok(writer,'local_settings_get',selector);
  assert.equal(initial.profileSession.owner,null,'The UI settings race must not interrupt an applied owner');
  const original={enabled:initial.settings.enabled,scope:initial.settings.scope};
  const candidate={enabled:!original.enabled,scope:{kind:original.scope.kind==='application'?'desktop-wide':'application'}};
  const approveSettings=async(settings,expectedSettingsRevision)=>{
    const request=mutation({...selector,expectedSettingsRevision,expectedActiveOwner:null,settings});
    const pending=await ok(writer,'local_settings_save',request);
    assert.equal(pending.state,'awaiting-approval');
    await until(async()=>(await page.invoke('mcp_approval_review'))?.proposalId===pending.proposalId,
      'The next desktop approval did not replace the cancelled profile review');
    await until(()=>page.evaluate(()=>!!document.querySelector('.approval-review[open] button[value=approve]')),
      'The desktop approval dialog did not open');
    await page.evaluate(()=>document.querySelector('.approval-review[open] button[value=approve]').click());
    await until(async()=>(await ok(writer,'operation_status',{operationId:request.operationId})).state==='completed',
      'The approved desktop output settings were not committed');
    return ok(writer,'local_settings_save',request);
  };
  let changed=false;
  try {
    await page.evaluate(()=>[...document.querySelectorAll('button')].find(button=>button.textContent.trim()==='Settings').click());
    await until(()=>page.evaluate(()=>!!document.querySelector('#settings-tab-outputs')),'Devices settings tab is missing');
    await page.evaluate(()=>document.querySelector('#settings-tab-outputs').click());
    await until(()=>page.evaluate(()=>[...document.querySelectorAll('.output-settings button')].some(button=>button.textContent.trim()==='Refresh'&&!button.disabled)),'Device management did not finish reading');
    await page.evaluate(()=>[...document.querySelectorAll('.output-settings button')].find(button=>button.textContent.trim()==='Refresh').click());
    await until(()=>page.evaluate(enabled=>{
      const label=[...document.querySelectorAll('.output-settings label')].find(label=>label.textContent.includes('Enable desktop output on this computer'));
      const input=label?.querySelector('input');return input&&!input.disabled&&input.checked===enabled;
    },original.enabled),'The real desktop output control did not capture its current settings');
    const nativeBaseline=(await page.native({command:'profile_local_settings_get',...selector})).localSettings;
    assert.equal(nativeBaseline.revision,initial.revision);
    const committed=await approveSettings(candidate,initial.revision);
    changed=true;assert.deepEqual(committed.settings.scope,candidate.scope);
    await until(()=>page.evaluate(enabled=>{
      const input=document.querySelector('input[aria-describedby="desktop-output-help"]');
      return input&&!input.disabled&&input.checked===enabled;
    },candidate.enabled),'The portal did not render the committed settings');
    const stale=await page.invoke('gateway_request',{request:{command:'profile_local_settings_save',
      clientId:'mcp-desktop-settings-fixture',...selector,expectedSettingsRevision:nativeBaseline.revision,
      expectedActiveOwner:null,settings:{...original,enabled:!original.enabled}}});
    assert.equal(stale.ok,false);
    const error=stale.error;
    assert.match(error,/revision conflict/i);
    const after=await ok(writer,'local_settings_get',selector);
    assert.equal(after.revision,committed.revision);assert.equal(after.settings.enabled,candidate.enabled);assert.deepEqual(after.settings.scope,candidate.scope);assert.equal(after.profileSession.owner,null);
    return{committedSettingsRendered:true,stalePortalRequestRejected:true,mcpConfigurationPreserved:true,ownerUnchanged:true,error};
  } finally {
    if(changed){
      const current=await ok(writer,'local_settings_get',selector);
      assert.equal(current.settings.enabled,candidate.enabled);assert.deepEqual(current.settings.scope,candidate.scope);
      await approveSettings(original,current.revision);
      const restored=await ok(writer,'local_settings_get',selector);assert.equal(restored.settings.enabled,original.enabled);assert.deepEqual(restored.settings.scope,original.scope);
    }
  }
}
