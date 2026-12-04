import {companionObservations} from '../companion-observations';
import {CompanionPresenceModel,type CompanionPresenceState} from './model';
let shared:CompanionPresenceModel|undefined;
export function observeCompanionPresence(listener:(state:CompanionPresenceState)=>void):()=>void{
 return(shared??=new CompanionPresenceModel(companionObservations())).subscribe(listener);
}
