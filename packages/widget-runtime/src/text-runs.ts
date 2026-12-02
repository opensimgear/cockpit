import type { BehaviorState, BehaviorSignal } from './behavior.ts';

export interface CompiledTextRun {signal:string;positions:Record<string,string>[]}

export function validateTextRuns(input:unknown,signals:BehaviorSignal[],frames:{id:string;selector?:unknown}[]):void{
  if(input===undefined)return;
  if(!Array.isArray(input)||input.length>8)throw new Error('Invalid compiled text runs');
  const ids=new Map(frames.map(frame=>[frame.id,frame]));
  for(const run of input){
    const signal=signals.find(signal=>signal.id===run?.signal);
    if(!run||Object.getPrototypeOf(run)!==Object.prototype||Object.keys(run).sort().join(',')!=='positions,signal'||signal?.type!=='text'||!Array.isArray(run.positions)||run.positions.length!==signal.maxLength)throw new Error('Invalid compiled text run signal/positions');
    const expected=[...signal.characters].filter(char=>char!==' ').sort().join('');
    for(const position of run.positions){
      if(!position||Object.getPrototypeOf(position)!==Object.prototype||Object.keys(position).some(key=>key.length!==1)||Object.keys(position).sort().join('')!==expected)throw new Error('Incomplete compiled text character coverage');
      for(const id of Object.values(position)){const frame=typeof id==='string'?ids.get(id):undefined;if(!frame||frame.selector)throw new Error('Invalid compiled text character frame');}
    }
  }
}

export function textRunFrames(runs:CompiledTextRun[]|undefined,state:Pick<BehaviorState,'values'>):string[]{
  const result:string[]=[];
  for(const run of runs??[]){
    const text=state.values[run.signal];
    if(typeof text!=='string'||text.length>run.positions.length)throw new Error('Invalid compiled text value');
    for(let position=0;position<text.length;position++){
      if(text[position]===' ')continue;
      const frame=run.positions[position][text[position]];
      if(!frame)throw new Error('Uncompiled text character');
      result.push(frame);
    }
  }
  return result;
}
