<script lang="ts">
  import {onMount} from 'svelte'
  import {ArrowUpRight, ArrowUp, Check, ChevronDown, Clock3, CircleAlert, CircleStop, LoaderCircle, Monitor, ShieldCheck} from '@lucide/svelte'
  import Machine from './Machine.svelte'

  type Job = {name:string;project:string;scenario:string;stage:string;started:number;finished:number|null;run_id:number|null;result:string|null;cleanup:string;detail:string|null;sha:string}
  type Snapshot={project:string;platform:string;jobs:Job[]}
  const token=location.hash.slice(1)||sessionStorage.getItem('session')||''
  if(location.hash){sessionStorage.setItem('session',token);history.replaceState(null,'',location.pathname)}
  let data=$state<Snapshot|null>(null)
  let error=$state('')
  let online=$state(false)
  let pending=$state(false)
  let current=$derived(data?.jobs[0])
  let busy=$derived(!!current&&!current.finished)
  let blocked=$derived(current?.cleanup==='blocked')
  const stages:Record<string,string>={checking:'Checking access',preparing:'Preparing a clean computer',dispatching:'Sending the check to GitHub',connecting:'Connecting to GitHub',queued:'Waiting for GitHub',running:'Running your check',cleaning:'Removing the temporary computer',cancelling:'Stopping the check'}
  const results:Record<string,string>={success:'Passed',failure:'Failed',cancelled:'Stopped',interrupted:'Interrupted',error:'Could not run'}
  let title=$derived(busy?stages[current!.stage]:blocked?'Cleanup needs attention':current?.result==='success'?'Your check passed':current?.result==='failure'?'The check failed':current?.result==='cancelled'?'Check stopped':current?'Check interrupted':'Ready to run?')
  let caption=$derived(blocked?'The check ended, but cleanup is incomplete. Check the machine before starting again.':busy?'You can close this window. The check will continue on this computer.':current?.detail || (current?.result==='success'?'The test program ran successfully. The temporary computer was removed.':current?.result==='failure'?'Open the run below to see which step failed. The temporary computer was removed.':'Build and run a small test program on this computer. Your project stays unchanged.'))
  function duration(job:Job){
    if(!job.finished)return 'In progress'
    const seconds=job.finished-job.started
    return seconds<60?seconds+'s':Math.floor(seconds/60)+'m '+seconds%60+'s'
  }
  async function api(path:string,method='GET'){
    const res=await fetch('/api/'+path,{method,headers:{'X-GitterUp':token}})
    if(res.status===401)throw Error('Open the dashboard from GitterUp to reconnect.')
    if(!res.ok)throw Error(await res.text()||'Could not reach the manager.')
    return res
  }
  async function action(){
    if(pending||!online)return
    pending=true;error=''
    try {
      await api(busy?'jobs/'+current!.name+'/cancel':'jobs','POST')
      data=await (await api('status')).json()
    }catch(e){error=(e as Error).message}finally{pending=false}
  }
  onMount(()=>{
    let stopped=false,ws:WebSocket|undefined,timer:number
    async function connect(){
      try{
        data=await (await api('status')).json()
        if(stopped)return
        ws=new WebSocket('ws://'+location.host+'/api/events',token)
        ws.onopen=()=>{online=true;error=''}
        ws.onmessage=e=>{data=JSON.parse(e.data)}
        ws.onclose=()=>{online=false;if(!stopped)timer=window.setTimeout(connect,2000)}
      }catch(e){online=false;error=(e as Error).message;if(!stopped)timer=window.setTimeout(connect,5000)}
    }
    connect()
    return ()=>{stopped=true;clearTimeout(timer);ws?.close()}
  })
</script>

<div class="wrap">
<header class="flex items-center justify-between">
  <div class="flex items-center gap-2 brand"><span class="mark"><ArrowUp strokeWidth={3.4} size={21}/></span>GitterUp</div>
  <div class="flex items-center gap-2 connection"><span class:online class="dot"></span>{online?'Manager connected':'Connecting…'}</div>
</header>
{#if error}<p class="alert" role="alert">{error}</p>{/if}
{#if data}
<section class="hero">
  <div class="content">
    <div class="eyebrow">{data.project.split('/')[0]} / <b>{data.project.split('/')[1]}</b></div>
    <h1 aria-live="polite">{title}</h1>
    <p>{caption}</p>
    <button class:busy onclick={action} disabled={pending||!online||blocked||current?.stage==='cleaning'||current?.stage==='cancelling'}>
      {#if pending}<LoaderCircle size={19}/>{:else if busy}<CircleStop size={19}/>{:else}<ArrowUp size={21} strokeWidth={2.7}/>{/if}
      {busy?'Stop check':current?'Run again':'Git it up!'}
    </button>
  </div>
  <div class="art"><Machine running={busy} passed={current?.result==='success'}/></div>
</section>
<div class="host flex flex-wrap items-center justify-between gap-3">
  <div class="flex items-center gap-2"><Monitor size={17}/>This computer <span>· {data.platform}</span></div>
  <div class="flex items-center gap-2"><ShieldCheck size={17}/>{busy?'Temporary environment':blocked?'Check cleanup':'One clean computer per check'}</div>
</div>
<section class="history">
  <h2>Recent checks</h2>
  {#if !data.jobs.length}<div class="empty"><Clock3 size={18}/>Your checks will appear here.</div>{/if}
  {#each data.jobs as j (j.name)}
    <details>
      <summary>
        <span class="icon" class:bad={!!j.result&&!['success','cancelled'].includes(j.result)} class:neutral={!j.finished||j.result==='cancelled'}>
          {#if !j.finished}<LoaderCircle class="motion-safe:animate-spin" size={16}/>{:else if j.result==='success'}<Check size={17}/>{:else if j.result==='cancelled'}<CircleStop size={16}/>{:else}<CircleAlert size={17}/>{/if}
        </span>
        <span class="item">{j.scenario==='check'?'Machine check':j.scenario==='failure'?'Failure test':'Cancellation test'}<small>{new Date(j.started*1000).toLocaleString(undefined,{month:'short',day:'numeric',hour:'numeric',minute:'2-digit'})}</small></span>
        <span>{j.finished?(results[j.result||'']||j.result):'Running'}</span>
        <span class="duration">{duration(j)}</span><ChevronDown size={16}/>
      </summary>
      <div class="detail">
        <span>Cleanup · {j.cleanup==='clean'?'Verified':j.cleanup==='blocked'?'Needs attention':'Pending'}</span>
        {#if j.sha}<span>Commit · {j.sha.slice(0,8)}</span>{/if}
        {#if j.run_id}<a href={'https://github.com/'+j.project+'/actions/runs/'+j.run_id} target="_blank" rel="noreferrer">View GitHub run <ArrowUpRight size={14}/></a>{/if}
        {#if j.detail}<span>{j.detail}</span>{/if}
      </div>
    </details>
  {/each}
</section>
{/if}
</div>
