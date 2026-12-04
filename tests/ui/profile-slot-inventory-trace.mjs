// App keeps SystemDevices mounted while Profiles is visible. Its independent
// SystemInventoryController.native() reads pages of 32 after system.inventory
// notifications; ProfileVirtualSlot uses unpaged requests only for Refresh.
// Confirmed against the actual Windows IPC payload in picker188-inventory-origins.json.
export function isDevicesInventoryPage(request){
  return request.command==='system_inventory'&&request.refresh===undefined
    &&request.limit===32&&Number.isSafeInteger(request.offset)&&request.offset>=0
    &&(request.offset===0&&request.observedAt===undefined
      ||request.offset>0&&Number.isFinite(request.observedAt));
}
