export type RequestTarget = {local:boolean; worker:string|null; extras?:string[]}
export type Summary = {
  name:string
  disabled:boolean
  watching?:boolean
  alerts?:string[]
  automaticIssue?:string
  accessWarning?:string
  warning:boolean
  waiting:RequestTarget|null
  last:{result:'passed'|'failed'|'stopped'|'interrupted';worker:string|null}|null
  work:{worker:string|null;stage:string}[]
}
type Capacity={os?:string;supported_os?:string[];arch?:string;cores:number;free_gib:number;busy:boolean}
/**
 * Describe the first limit in a computer report. Return an empty string when
 * usable or unknown. Reads only the supplied report and cannot throw.
 */
export function capacityProblem(report?:Capacity|null):string{
  if(report?.busy)return 'is busy'
  if(report&&report.free_gib<15)return 'needs 15 GiB free on the build drive'
  if(report&&report.cores<4)return 'needs four processor cores'
  return ''
}

export type Computers={
  workers?:{id:string;name:string;online:boolean;capacity?:Capacity|null}[]
  worker:{id:string;name:string;online:boolean;capacity?:Capacity|null}|null
  localCapacity?:Capacity|null
  paused?:string[]
  occupancy?:Record<string,string>
  managerOnly?:boolean
}

function computerProblem(data:Computers,id:string,name:string,capacity?:Capacity|null,online=true):string{
  if(data.paused?.includes(id))return name+' is paused'
  if(data.occupancy?.[id])return name+' is busy with '+data.occupancy[id]
  if(!online)return name+' is offline'
  const problem=capacityProblem(capacity)
  return problem?name+' '+problem:''
}

/**
 * Explain where a flexible automatic check can run using the current snapshot
 * and the approved worker ID. Returns a hint, never claims a slot or throws.
 */
export function flexibleStatus(data:Computers,id:string):string{
  const worker=data.worker
  if(!worker || worker.id!==id || data.managerOnly)return 'Review the computers for automatic checks.'
  const remote=computerProblem(data,id,worker.name,worker.capacity,worker.online)
  const local=computerProblem(data,'local','This computer',data.localCapacity)
  if(remote && local)return remote+'. '+local+'. Checks will wait.'
  if(remote)return remote+'. GitterUp will try this computer.'
  if(local)return local+'. GitterUp will try '+worker.name+'.'
  return 'Try '+worker.name+' first. If it’s unavailable, this computer can run the check.'
}

/**
 * Describe why a saved request is waiting on its approved computers.
 * Uses the dashboard snapshot only. Missing capacity means readiness is unknown.
 * For an automatic schedule, return an empty string when a worker can run.
 * Returns a message without making requests or throwing errors.
 */
export function waitReason(request:RequestTarget,data:Computers,automatic=false):string{
  const reasons:string[]=[]
  const check=(reason:string)=>{
    if(reason)reasons.push(reason)
    return !reason
  }
  let paired=false
  for(const id of [request.worker,...(request.extras??[])]){
    if(!id)continue
    const worker=data.workers?.find(w=>w.id===id)??data.worker
    if(worker?.id!==id)return automatic?'A worker was removed. Turn off automatic checks and choose again.':'The paired computer changed. Cancel this request and choose again.'
    if(check(computerProblem(data,worker.id,worker.name,worker.capacity,worker.online)))paired=true
  }
  const local=request.local && !data.managerOnly && check(computerProblem(data,'local','This computer',data.localCapacity))
  if(paired||local)return automatic?'':'Waiting for the manager to assign a computer.'
  return reasons.length?reasons.join('. ')+'.':'Review the computers for this request.'
}

/**
 * Return whether this project has a failed check, unresolved cleanup, or
 * automatic check warning. No external state or errors.
 */
export function attention(item:Summary):boolean{
  if(item.alerts)return item.alerts.length>0
  return item.warning || item.work.some(w=>['blocked','saving','reconnect'].includes(w.stage))
    || item.last?.result==='failed' || item.last?.result==='interrupted'
}

/** Explain the next disk limit for a whole GiB reading. Missing reports or ample space return empty text. Never throws. */
export function diskAdvice(free?:number):string{
  if(free===undefined||free>=24)return ''
  if(!free)return 'Check the build drive. It may be full or unavailable.'
  if(free<15)return 'Free '+(15-free)+' more GiB for checks. Refreshing the image needs 24 GiB free.'
  return 'Free '+(24-free)+' more GiB to refresh the image. Checks need only 15 GiB free.'
}
