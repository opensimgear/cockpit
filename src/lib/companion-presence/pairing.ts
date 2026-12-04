import type {CompanionHostState} from '../companions';
/** The private receipt is read only after explicit Review or its active lifecycle signal. */
export function capturePairingIntent(value:CompanionHostState):CompanionHostState['pairingRequest']{
 const request=value.pairingRequest;
 if(request===null)return null;
 if(!request||typeof request.id!=='string'||!request.id||request.id.length>128
  ||!['browser','desktop','mobile'].includes(request.kind)||!['awaiting-desktop','presented','cancelled','expired'].includes(request.state)
  ||!Number.isSafeInteger(request.ttlMs)||request.ttlMs<0)throw Error('The private pairing request is unavailable or malformed.');
 return structuredClone(request);
}

type PrivateOffer=NonNullable<CompanionHostState['pairing']>;
/** One authorized staged reply may wait privately for a fresh visible intent check. */
export class StagedPairingOffer{
 private held?:{id:string;pairing:PrivateOffer;expires:number};
 has(id:string):boolean{return this.held?.id===id;}
 capture(id:string,result:CompanionHostState,now:number):boolean{
  const request=capturePairingIntent(result),pairing=result.pairing;
  if(request?.id!==id||request.state!=='presented'||!pairing||!Number.isSafeInteger(pairing.ttlMs)||pairing.ttlMs<=0)return false;
  this.held={id,pairing:structuredClone(pairing),expires:now+pairing.ttlMs};return true;
 }
 accept(id:string,request:CompanionHostState['pairingRequest'],now:number):{pairing:PrivateOffer;expires:number}|undefined{
  if(!this.has(id))return;
  if(request?.id!==id||!['awaiting-desktop','presented'].includes(request.state)||request.ttlMs<=0){this.clear();return;}
  if(request.state!=='presented')return;
  const held=this.held!;this.clear();const expires=Math.min(held.expires,now+request.ttlMs);
  return expires>now?{pairing:held.pairing,expires}:undefined;
 }
 clear(){this.held=undefined;}
}
