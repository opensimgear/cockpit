import type {ControllerControl} from './controllers';
import type {DeepReadonly,ProfileLocalAssignment,ProfilePort} from './profiles';

/** Cached control contracts keep the same preview when live reports disappear. */
export function profileControllerPreview(ports:readonly DeepReadonly<ProfilePort>[],assignment?:DeepReadonly<ProfileLocalAssignment>):ControllerControl[] {
  let buttons=0,axes=0;
  return ports.filter(port=>port.direction==='output').map((port,index)=>{
    const identity=assignment?.ports.find(pin=>pin.profilePortId===port.id)?.observedPortId??port.id;
    const hid=/^hid:([0-9a-f]{4}):([0-9a-f]{4}):(\d+):(\d+):(\d+)$/i.exec(identity);
    const schema='schema' in port.contract?port.contract.schema:undefined;
    const numeric=schema?.type==='integer'||schema?.type==='number';
    const button=schema?.type==='boolean',hat=numeric&&(hid?parseInt(hid[2],16)===0x39:/hat/i.test(`${port.id} ${port.name}`));
    const usage=button?++buttons:hat?0x39:0x30+axes++;
    return {capability:{id:port.id,kind:button?'button':hat?'hat':numeric?'axis':'diagnostic',
      usagePage:hid?parseInt(hid[1],16):button?9:1,usage:hid?parseInt(hid[2],16):usage,
      reportId:hid?Number(hid[3]):0,collection:hid?Number(hid[4]):0,dataIndex:hid?Number(hid[5]):index,bits:0,
      min:numeric?schema.min:0,max:numeric?schema.max:1,hasNull:hat},value:null};
  });
}
