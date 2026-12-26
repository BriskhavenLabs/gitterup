<script lang="ts">
  import {onMount} from 'svelte'
  import {ArrowUpRight, ArrowUp, Check, ChevronDown, Clock3, CircleAlert, CircleStop, LoaderCircle, Monitor, ShieldCheck} from '@lucide/svelte'
  import ServiceBuilds, {type Build} from './ServiceBuilds.svelte'
  import CheckReport from './CheckReport.svelte'
  import Activity from './Activity.svelte'
  import QueueCheck from './QueueCheck.svelte'
  import {capacityProblem,flexibleStatus,waitReason,type RequestTarget,type Summary,type Computers as Hosts} from './activity'
  import Organizations from './Organizations.svelte'
  import Computers from './Computers.svelte'
  import BuildImage from './BuildImage.svelte'
  import ProjectAccess from './ProjectAccess.svelte'
  import Workflows from './Workflows.svelte'
  import ProjectSetup from './ProjectSetup.svelte'
  import Machine from './Machine.svelte'

  type Job = {manager_build?:Build;worker_build?:Build;local_wait?:number|null;github_wait?:number|null;prepare_seconds?:number|null;cleanup_seconds?:number|null;execution_seconds?:number|null;no_cleanup?:boolean;cleanup_help?:string|null;template?:string|null;failed_job?:number|null;waiting_id?:string|null;queued_job?:number|null;worker_id:string|null;automatic:boolean;worker_name:string|null;step_name:string|null;name:string;project:string;scenario:string;stage:string;started:number;finished:number|null;run_id:number|null;result:string|null;cleanup:string;detail:string|null;sha:string}
  type Snapshot={additional?:string[];reserved?:string[];ubuntuWorker?:string|null;workers?:import('svelte').ComponentProps<typeof Computers>['workers'];allowed?:{local:boolean;worker:string|null};overview?:Summary[];localCapacity?:Hosts["localCapacity"];image?:import('svelte').ComponentProps<typeof BuildImage>['image']|null;waiting?:{extras?:string[];id:string;worker:string|null;local:boolean;sha:string;scenario:string}|null;revision?:number;checksDisabled?:boolean;managerOnly?:boolean;container?:boolean;recovering?:string[];addProject?:boolean;addOrganization?:boolean;desktop?:boolean;paused?:string[];projects?:string[];occupancy?:Record<string,string>;pairing?:import('svelte').ComponentProps<typeof Computers>['pairing'];lastScan?:number|null;watch:{first_pending?:boolean;extras?:string[];review_run?:number;either?:boolean;worker?:string|null;queue?:boolean;branch:string;computer:string;warning:string|null}|null;worker:import('svelte').ComponentProps<typeof Computers>['worker'];project:string;platform:string;jobs:Job[]}
  const token=location.hash.slice(1)||sessionStorage.getItem('session')||''
  if(location.hash){sessionStorage.removeItem('project');sessionStorage.setItem('session',token);history.replaceState(null,'',location.pathname)}
  let scope=locationScope()
  function locationScope(){
    const saved=sessionStorage.getItem('project')
    return saved?'?project='+encodeURIComponent(saved):''
  }
  function switchProject(name:string){
    sessionStorage.setItem('project',name)
    location.reload()
  }
  function openActivity(item:Summary){
    const work=item.work.find(w=>['blocked','reconnect','saving'].includes(w.stage))??item.work[0]
    const focus=work??item.waiting??item.last
    if(focus){
      const id=focus.worker||'local'
      sessionStorage.setItem('computer/'+item.name,id)
      if(!work&&!item.waiting)sessionStorage.setItem('showProject',item.name)
    }
    switchProject(item.name)
  }
  let data=$state<Snapshot|null>(null)
  let owners=$derived([...new Set((data?.projects||[]).map(name=>name.split('/')[0]))])
  let error=$state('')
  let online=$state(false)
  let trigger=$state('changes')
  let eitherId=$state('')
  let canLocal=$derived(!data?.managerOnly && (data?.allowed?.local??true))
  let canWorker=$derived(!!data?.worker && (!data.allowed || data.allowed.worker===data.worker.id))
  let pending=$state(false)
  let selected=$state<'check'|'project'|null>(null)
  let setup=$state<import('svelte').ComponentProps<typeof ProjectSetup>['info']|null>(null)
  let testPlan=$state<'npm'|'script'|null>(null)
  let inspection=0
  function inspectProject(){return previewProject()}
  async function previewProject(choice?:{folder:string;revision:string}){
    const request=++inspection
    testPlan=null
    selected='project'
    setup={state:'loading'}
    try{
      const result=await (await api('project-setup',choice?'POST':'GET',choice)).json()
      if(request!==inspection)return
      if(result.state==='ready')testPlan=result.plan??null
      setup=result.state==='ready'?null:result
    }catch(e){if(request===inspection)setup={state:'error',message:(e as Error).message}}
  }
  let target=$state<string|null>(null)
  function chooseComputer(id:string){
    selectedPool=''
    target=id
    if(data)sessionStorage.setItem('computer/'+data.project,id)
  }
  let extras=$derived(data?.workers?.filter(w=>data?.additional?.includes(w.id))??[])
  let extra=$derived(extras.find(w=>w.id===target))
  let chosen=$derived(extra??data?.worker)
  let both=$derived(canLocal && canWorker && !extra)
  let selectedPool=$state('')
  let poolKey=$derived(JSON.stringify([data?.project,data?.worker?.id,data?.additional]))
  let poolChanged=$derived(!!selectedPool && selectedPool!==poolKey)
  let pool=$derived(!!selectedPool && !poolChanged)
  let either=$derived(both && eitherId===data?.worker?.id)
  let remote=$derived(!!chosen && (!!data?.managerOnly || target===chosen.id))
  let permitted=$derived(remote?!!extra||canWorker:canLocal)
  let computerId=$derived(remote?chosen!.id:'local')
  let onComputer=$derived(data?.jobs.filter(j=>(j.worker_id||'local')===computerId)||[])
  let activeJob=$derived(onComputer.find(j=>!j.finished || j.cleanup==='blocked'))
  let mode=$derived(selected??(onComputer[0]?.scenario==='project'?'project':'check'))
  let current=$derived(activeJob??onComputer.find(j=>j.scenario===mode))
  let project=$derived(current ? current.scenario==='project' : mode==='project')
  let reviewing=$derived(project && !activeJob && !data?.checksDisabled && !!setup)
  let recovering=$derived(!!current&&!!data?.recovering?.includes(current.name))
  let busy=$derived(recovering || (!!current&&!current.finished))
  let occupied=$derived(data?.occupancy?.[computerId])
  let otherId=$derived(remote?'local':data?.worker?.id)
  let otherBusy=$derived(otherId&&data?.occupancy?.[otherId])
  let otherName=$derived(remote?'This computer':data?.worker?.name)
  let paused=$derived(data?.paused?.includes(computerId))
  let watchPaused=$derived(data?.watch && !data.watch.extras?.length && !data.watch.either && data.paused?.includes(data.watch.worker||'local'))
  let watchBusy=$derived(!!data?.watch && [data.watch.worker||'local',...(data.watch.extras??[])].some(id=>data?.occupancy?.[id]))
  let watchStatus=$derived.by(()=>{
    const watch=data?.watch
    if(!watch)return ''
    if(watch.queue && watch.review_run && watch.warning)return watch.warning
    if(watchPaused)return 'Waiting for '+watch.computer+' to resume.'
    if(!watch.extras?.length && !watch.either && watchBusy)return 'Waiting for '+watch.computer+' to be free before checking again.'
    if(!watch.extras?.length && !watch.either && watch.worker && (watch.worker!==data?.worker?.id||!data.worker.online))return 'Waiting for '+watch.computer+' to reconnect.'
    if(watch.warning)return watch.warning
    if(watch.extras?.length){
      const reason=waitReason({local:false,worker:watch.worker??null,extras:watch.extras},data!,true)
      if(reason)return reason
    }
    if(watch.first_pending)return 'Waiting to test the latest code on '+watch.branch+'.'
    if(!data?.lastScan)return watch.queue?'Waiting for the first GitHub queue check.':'Waiting to check GitHub for new code.'
    return (watch.queue?'Looking for requests on ':'Checking for new code on ')+watch.branch+' every minute when available.'
  })
  let machine=$derived(busy?current?.worker_name:remote?chosen?.name:null)
  let offline=$derived(remote&&!chosen?.online)
  let blocked=$derived(current?.cleanup==='blocked')
  let report=$derived(remote?chosen?.capacity:data?.localCapacity)
  let limit=$derived(permitted&&!activeJob&&!offline&&!occupied&&!paused?capacityProblem(report):'')
  let unavailable=$derived(!!(busy||occupied||paused||offline||limit||blocked))
  let alternative=$derived(both && otherId && !otherBusy && !data?.paused?.includes(otherId)
    && (remote || data?.worker?.online) && !capacityProblem(remote?data?.localCapacity:data?.worker?.capacity))
  let reconnecting=$derived(blocked && current?.stage==='reconnect' && !recovering)
  let saving=$derived(current?.stage==='saving' && busy)
  let releasing=$derived(current?.stage==='releasing' && busy)
  const stages:Record<string,string>={saving:'Saving your result',checking:'Checking access',preparing:'Preparing a clean computer',dispatching:'Sending the check to GitHub',connecting:'Connecting to GitHub',queued:'Waiting for GitHub',running:'Running your check',confirming:'Confirming the result',cleaning:'Removing the temporary computer',cancelling:'Stopping the check'}
  const progress:Record<string,string>={saving:'Saving',checking:'Checking access',preparing:'Preparing',dispatching:'Sending',connecting:'Connecting',queued:'Waiting',running:'Running',confirming:'Confirming',cleaning:'Cleaning up',releasing:'Waiting for GitHub',cancelling:'Stopping'}
  const results:Record<string,string>={success:'Passed',failure:'Failed',cancelled:'Stopped',interrupted:'Interrupted',error:'Could not run'}
  let title=$derived(releasing?'Waiting for GitHub':recovering?'Verifying cleanup':busy?stages[current!.stage]:reconnecting?'Waiting for the computer':blocked?'Cleanup needs attention':offline?'Computer offline':paused?'Computer paused':occupied?'Computer busy':limit?'Computer unavailable':current?.result==='success'?'Your check passed':current?.result==='failure'?'The check failed':current?.result==='cancelled'?'Check stopped':current?'Check interrupted':'Ready to run?')
  const phaseNames=['Prepare', 'Connect', 'Run', 'Clean up']
  const phaseIndex:Record<string,number>={checking:0,preparing:0,dispatching:1,connecting:1,queued:1,running:2,confirming:2,cleaning:3,releasing:3}
  const description=$derived(offline?'The selected computer is offline. Wait for it to reconnect.':project?'Run the latest code from GitHub on a temporary computer. Only test projects and dependencies you trust.':'Build and run a small test program on '+(machine||'this computer')+'. Your project stays unchanged.')
  function runUrl(job:Job){
    const run='https://github.com/'+job.project+'/actions/runs/'+job.run_id
    return job.result==='failure' && job.failed_job ? run+'/job/'+job.failed_job : run
  }
  function failureHelp(job:Job){
    switch(job.step_name){
      case 'Read this revision':return 'GitHub could not download the project. Check access to the project before trying again.'
      case 'Set up Node':return 'The computer could not set up Node.js. Project tests have not started.'
      case 'Check guest isolation':
      case 'Check the new environment':return 'The temporary computer failed its safety check. Verify the computer before using it again.'
      case 'Compile and run a small program':return 'The computer could not build or run the sample program. Check the build tools.'
      case 'Choose project tests':return 'The project is missing test instructions. Check the test script or the two npm files before trying again.'
      case 'Install npm dependencies':return 'npm could not install the packages. Tests never started. Open the failed job and check the first npm error.'
      case 'Run npm tests':return 'Packages installed. The npm test command failed. Open the failed job to find the first error.'
      case 'Run project tests':return 'The project check failed. Open the failed job to find the first error in the project commands.'
      case 'Exercise failure reporting':return 'This test failed on purpose to verify failure reporting.'
      default:return job.step_name?'The step “'+job.step_name+'” failed. Review the error before trying again.':'GitHub reported a failure without identifying a step. Review the run before trying again.'
    }
  }
  function outcome(job:Job){
    if(job.result==='failure')return failureHelp(job)
    if(job.detail)return job.detail
    switch(job.result){
      case 'success':return job.scenario==='project'?'The project tests passed.':'The test program ran successfully.'
      case 'cancelled':return 'The check was stopped.'
      case 'interrupted':return 'The manager restarted before the check finished.'
      case 'timed_out':return 'The check ran out of time. Review how long each step took.'
      case 'action_required':return 'GitHub needs your attention before this check can continue.'
      default:return 'GitterUp could not verify the result.'
    }
  }
  let caption=$derived.by(()=>{
    if(saving)return 'Check free space and write access on the manager’s drive. We’ll keep trying to save your result without running the check again.'
    if(releasing)return 'The temporary computer is gone. GitHub can take a few minutes to release it. We’ll keep checking automatically.'
    if(recovering)return 'Checking the previous run and removing its temporary computer.'
    if(reconnecting)return 'Cleanup will resume automatically when '+(current?.worker_name||'the paired computer')+' reconnects. The check won’t run again.'
    if(blocked && current?.cleanup_help)return current.cleanup_help+' Retry cleanup after resolving the problem.'
    if(blocked)return offline?'Reconnect this computer before retrying cleanup.':'Retry cleanup to release this computer. This won’t start another check.'
    if(busy && current?.stage==='confirming')return 'The build process has ended. We’re waiting for GitHub to report the result.'
    if(busy && current?.stage==='running' && current.step_name==='Install npm dependencies')return 'Installing packages for your project…'
    if(busy && current?.stage==='running' && current.step_name==='Run npm tests')return 'Running your project’s npm tests…'
    if(busy && current?.stage==='running' && current.step_name)return current.step_name+'…'
    if(busy)return 'You can close this window. The check will continue on '+(machine||'this computer')+'.'
    if(!permitted&&remote&&data?.worker?.online)return 'Choose Allow for this project in the computer settings below to use '+data.worker.name+'.'
    if(!permitted)return 'Use Manage projects to allow this computer to run checks for '+data?.project+'.'
    if(paused)return 'Resume this computer or queue a check for later.'
    if(occupied)return 'Queue a check to run after cleanup.'
    if(limit)return (machine||'This computer')+' '+limit+'.'+(report&&report.free_gib<15&&!report.busy?' Currently '+report.free_gib+' GiB free.':'')
    if(offline || !current)return description
    return outcome(current)
  })
  let finishedChecks=$derived(data?.jobs.filter(j=>j.finished!=null)??[])
  let measured=$derived(finishedChecks.flatMap(j=>j.execution_seconds==null?[]:[j.execution_seconds]))
  let totalSeconds=$derived(measured.reduce((sum,value)=>sum+value,0))
  function duration(job:Job){
    if(!job.finished)return 'In progress'
    return elapsed(job.finished-job.started)
  }
  function elapsed(seconds:number){
    return seconds<60?seconds+'s':Math.floor(seconds/60)+'m '+seconds%60+'s'
  }
  async function api(path:string,method='GET',body?:object,query=scope){
    const headers:Record<string,string>={'X-GitterUp':token}
    if(body)headers['Content-Type']='application/json'
    const res=await fetch('/api/'+path+query,{method,headers,body:body?JSON.stringify(body):undefined})
    if(res.status===401)throw Error('Open the dashboard from GitterUp to reconnect.')
    if(!res.ok)throw Error(await res.text()||'Could not reach the manager.')
    return res
  }
  function update(next:Snapshot){
    // Ignore a late response from before another tab's change.
    if((next.revision??0)>=(data?.revision??0))data=next
  }
  let reviewHost=$state<{id:string;resume:boolean}|null>(null)
  let hostName=$derived(remote?chosen?.name:'This computer')
  let automaticIssue=$derived(data?.overview?.find(item=>item.name===data?.project)?.automaticIssue)
  let waitingCount=$derived(data?.overview?.filter(p=>p.waiting && (remote?p.waiting.worker===computerId||p.waiting.extras?.includes(computerId):p.waiting.local)).length)
  let pauseStatus=$derived.by(()=>{
    if(!online||!data?.reserved)return 'Reconnect to the manager to verify that checks have stopped.'
    if(offline)return 'Reconnect the computer so GitterUp can verify that checks have stopped.'
    if(blocked)return 'Cleanup needs attention before maintenance.'
    if(data.reserved.includes(computerId)||occupied||busy||report?.busy)return 'Wait for active checks and cleanup to finish.'
    if(remote&&!report)return 'Waiting for the computer to report that it is idle.'
    if(!remote&&(data.image?.task?.busy||data.image?.info?.changing))return 'Wait for the image change to finish.'
    return 'Idle. No check cleanup pending.'
  })
  // A second tab can change the pause state while this review is open.
  $effect(()=>{
    if(!online||reviewHost?.id!==computerId||reviewHost.resume!==!!paused)reviewHost=null
  })
  async function availability(){
    if(pending||!online||!reviewHost||reviewHost.id!==computerId||reviewHost.resume!==!!paused)return
    pending=true;error=''
    try{
      await api('computers/'+reviewHost.id+'/'+(reviewHost.resume?'resume':'pause'),'POST')
      reviewHost=null
      update(await (await api('status')).json())
    }catch(e){error=(e as Error).message}finally{pending=false}
  }
  async function toggleWatch(){
    if(pending||!online)return
    pending=true;error=''
    try {
      const computer=either?'either-'+eitherId:remote?'paired-'+data!.worker!.id:'local'
      if(!data?.watch && poolChanged)throw Error('Review the worker list before turning on automatic checks.')
      if(!data?.watch && pool){
        await api('watch/workers','POST',{primary:data!.worker!.id,extras:data!.additional,queue:trigger==='queue',...(trigger==='first'?{first:true}:{})})
      }else await api('watch/'+(data?.watch?'off':(trigger==='queue'?'queue-':trigger==='first'?'first-':'')+computer),'POST')
      if(trigger==='first')trigger='changes'
      selectedPool=''
      eitherId=''
      update(await (await api('status')).json())
    }catch(e){error=(e as Error).message}finally{pending=false}
  }
  function cancelWaiting(id:string){
    return ()=>queueCheck(id)
  }
  async function queueCheck(request:RequestTarget|string){
    if(!data||!online||pending)return
    // A late click must never change a cancellation into a new submission.
    if(typeof request==='string' ? request!==data.waiting?.id : !!data.waiting)return
    pending=true;error=''
    try{
      if(typeof request==='string')await api('waiting/'+request+'/cancel','POST')
      else await api('waiting/'+(project?'project':'check'),'POST',request)
      update(await (await api('status')).json())
    }catch(e){error=(e as Error).message}finally{pending=false}
  }
  async function saveComputers(previous:{local:boolean;worker:string|null},local:boolean,worker:string|null){
    await api('projects/computers','POST',{previous,next:{local,worker}})
    update(await (await api('status')).json())
    eitherId=''
    if(!activeJob&&!permitted && (canLocal||canWorker))chooseComputer(canLocal?'local':worker!)
  }
  async function allowWorker(id:string){
    const choice=data?.workers?.find(w=>w.id===id)??(data?.worker?.id===id?data.worker:null)
    if(!online||pending||!data?.allowed||!choice?.online||data.allowed.worker===id){
      throw Error('Check the connection and computer permissions before trying again.')
    }
    pending=true
    try{
      await saveComputers(data.allowed,canLocal,id)
      if(!activeJob&&data.worker?.id===id&&canWorker)chooseComputer(id)
    }finally{pending=false}
  }
  async function manualAccess(worker:string,allow:boolean){
    if(!online||pending||!data?.allowed?.worker)throw Error('Review the project connection and try again.')
    pending=true
    try{
      await api('projects/manual','POST',{primary:data.allowed.worker,worker,allow})
      update(await (await api('status')).json())
      if(!allow && target===worker)chooseComputer(data.allowed.worker)
    }finally{pending=false}
  }
  async function runOnce(workerId:string,pool=false){
    if(pending||!online||(!pool&&busy)||blocked||!data?.worker||data.worker.id!==workerId)return
    pending=true;error=''
    try{
      const job:Job=await (await api((pool?'available/':'either/')+workerId+'/'+mode,'POST')).json()
      chooseComputer(job.worker_id||'local')
      selected=job.scenario==='project'?'project':'check'
      update(await (await api('status')).json())
    }catch(e){error=(e as Error).message}finally{pending=false}
  }
  async function action(){
    if(pending||!online)return
    pending=true;error=''
    try {
      await api(blocked?'jobs/'+current!.name+'/cleanup':busy?'jobs/'+current!.name+'/cancel':remote?'remote/'+computerId+'/'+mode:mode==='project'?'project-check':'jobs','POST')
      update(await (await api('status')).json())
    }catch(e){error=(e as Error).message}finally{pending=false}
  }
  onMount(()=>{
    let stopped=false,ws:WebSocket|undefined,timer:number
    async function connect(){
      try{
        data=await (await api('status')).json()
        if(stopped)return
        if(data && target===null){
          if(sessionStorage.getItem('showProject')===data.project){
            selected='project'
            sessionStorage.removeItem('showProject')
          }
          const saved=sessionStorage.getItem('computer/'+data.project)
          const latest=data.jobs.find(j=>!j.finished||j.cleanup==='blocked')??data.jobs[0]
          target=saved??latest?.worker_id??'local'
          if(!activeJob&&!permitted && (canLocal||canWorker))target=canLocal?'local':data.worker!.id
        }
        if(data?.addProject || data?.addOrganization || (data?.projects && data.projects.length>1))scope='?project='+encodeURIComponent(data.project)
        ws=new WebSocket('ws://'+location.host+'/api/events'+scope,token)
        ws.onopen=()=>{online=true;error=''}
        ws.onmessage=e=>update(JSON.parse(e.data))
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
  <div class="flex items-center gap-2 connection"><span class={['dot',{online}]}></span>{online?'Manager connected':'Connecting…'}</div>
</header>
{#if error}<p class="alert" role="alert">{error}</p>{/if}
{#if data}
{#if data.projects && data.projects.length>1}
  <label class="chooser">Project
    <select value={data.project} disabled={pending} onchange={e=>switchProject(e.currentTarget.value)}>
      {#each owners as owner}
        <optgroup label={owner}>
          {#each data.projects.filter(name=>name.startsWith(owner+'/')) as name}<option value={name}>{name}</option>{/each}
        </optgroup>
      {/each}
    </select>
  </label>
  {#if data.overview?.length}
    <Activity items={data.overview} {data} {pending} choose={openActivity}/>
  {/if}
{/if}
{#if data.overview?.find(item=>item.name===data?.project)?.accessWarning}
  <p class="alert" role="status">GitHub access check failed for {data.project}. Open Manage projects to review and retry.</p>
{/if}
{#if automaticIssue}
  <p class="alert" role="status">Automatic checks · {automaticIssue}</p>
{/if}
{#if occupied && !activeJob}
  <p class="alert" role="status">Waiting for {occupied} to finish its check and cleanup.</p>
{/if}
{#if data.checksDisabled}
  <p class="pause-note" role="status">Checks are off for {data.project}. Use Manage projects to allow new checks.</p>
{/if}
{#if data.managerOnly && !data.worker}
  <h1>Add a computer to run your first check</h1>
  <p>This manager coordinates checks. Connect a Mac or Linux computer to run them.</p>
{:else}
<div class="mode" role="group" aria-label="What to check">
  <button aria-pressed={!project} disabled={busy||blocked} onclick={()=>selected='check'}>{data.worker?'Machine check':'This computer'}</button>
  <button aria-pressed={project} disabled={busy||blocked||data.checksDisabled} onclick={inspectProject}>Project code</button>
</div>
{#if reviewing && setup}
  <ProjectSetup info={setup} project={data.project} retry={inspectProject} choose={previewProject} {online}/>
{:else}
<section class="hero">
  <div class="content">
    <div class="eyebrow">{data.project.split('/')[0]} / <b>{data.project.split('/')[1]}</b></div>
    {#if data.checksDisabled && !activeJob}
      <h1 aria-live="polite">Project checks are off</h1>
      <p>Other projects can still run. Your previous results are below.</p>
    {:else}
      <h1 aria-live="polite">{!permitted&&!activeJob?'Computer not allowed':title}</h1>
      {#if current?.result && (blocked || releasing || current.stage==='cleaning' || offline || paused || occupied || limit)}
        <p class="outcome">{outcome(current)}</p>
      {/if}
      <p>{caption}</p>
      {#if project && testPlan && !activeJob && permitted}
        <p class="plan">{testPlan==='script'?'Found the project’s own test instructions in .gitterup/check.sh.':'Found npm tests. The computer will install dependencies with npm ci and run npm test.'}</p>
      {/if}
      {#if current && !busy}
        <div class="result-info">
          {#if current.cleanup==='clean'}<span><ShieldCheck size={16}/> {current.no_cleanup?'No cleanup needed':'Cleanup verified'}</span>{/if}
          {#if current.run_id && current.result!=='success'}
            <a href={runUrl(current)} target="_blank" rel="noreferrer">
              {current.failed_job?'View failed job':'View GitHub run'} <ArrowUpRight size={15}/>
            </a>
          {/if}
        </div>
      {/if}
    {/if}
    {#if current && busy && !saving && !recovering && current.stage!=='cancelling'}
      <ol class="trail" aria-label="Progress">
        {#each phaseNames as phase,index}
          <li class={{done:index<phaseIndex[current.stage]}} aria-current={index===phaseIndex[current.stage]?'step':undefined}>{phase}</li>
        {/each}
      </ol>
    {/if}
    <button class={{busy}} onclick={action} disabled={pending||!online||((data.checksDisabled||!permitted)&&!activeJob)||Boolean(occupied && !activeJob)||saving||recovering||releasing||reconnecting||(!busy&&(offline||!!limit||(!blocked&&paused)))||(busy&&(current?.stage==='cleaning'||current?.stage==='cancelling'))}>
      {#if pending||saving}<LoaderCircle size={19}/>{:else if busy}<CircleStop size={19}/>{:else}<ArrowUp size={21} strokeWidth={2.7}/>{/if}
      {saving?'Saving…':recovering||releasing?'Cleaning up…':reconnecting?'Waiting to reconnect…':blocked?'Retry cleanup':busy?'Stop check':current?'Run again':project?'Test project':'Git it up!'}
    </button>
    {#if data.worker && extras.length && !blocked && !data.checksDisabled}
      <button class="anywhere" disabled={pending||!online} onclick={()=>runOnce(data!.worker!.id,true)}>
        {project?'Test project':'Run check'} on a free worker
      </button>
      <p class="preference">Start a new check on {data.worker.name} or another allowed worker. This computer stays free.</p>
    {/if}
    {#if data.worker && both && !unavailable && !data.checksDisabled}
      <button class="anywhere" disabled={pending||!online} onclick={()=>runOnce(data!.worker!.id)}>
        {project?'Test project':'Run check'} on either computer
      </button>
      <p class="preference">Try {data.worker.name} first, then this computer. One run only.</p>
    {/if}
  </div>
  <div class="art"><Machine running={busy} passed={current?.result==='success'}/></div>
</section>
{/if}
<div class="host flex flex-wrap items-center justify-between gap-3">
  <div class="flex items-center gap-2"><Monitor size={17}/>
    {#if data.managerOnly && data.worker && !extras.length}{data.worker.name}
    {:else if data.worker}
      <select aria-label="Run on" value={extra?.id??(remote?'paired':'local')} disabled={pending} onchange={e=>chooseComputer(e.currentTarget.value==='paired'?data!.worker!.id:e.currentTarget.value)}>
        {#if !data.managerOnly}<option value="local">This computer{canLocal?'':' · Not allowed'}</option>{/if}
        {#each extras as w}<option value={w.id}>{w.name} · {data.watch?.extras?.includes(w.id)?'Automatic and one-time checks':'One-time checks'}{w.online?'':' · Offline'}</option>{/each}
        <option value="paired">{data.worker.name}{!canWorker?' · Not allowed':data.worker.online?'':' · Offline'}</option>
      </select>
    {:else}{current?.worker_name || 'This computer'}{/if}
    <span>· {data.platform}</span></div>
  <button class="availability" disabled={pending||!online} aria-expanded={!!reviewHost} onclick={()=>reviewHost=reviewHost?null:{id:computerId,resume:!!paused}}>{paused?'Resume':'Pause'}</button>
  <div class="flex items-center gap-2"><ShieldCheck size={17}/>{busy?'Temporary environment':blocked?'Check cleanup':'One clean computer per check'}</div>
</div>
{#if reviewHost}
  <section class="watch" aria-label="Computer availability">
    <div>
      <b>{reviewHost.resume?'Resume':'Pause'} {remote?hostName:'this computer'} for all projects?</b>
      {#if reviewHost.resume}
        {#if waitingCount}<p>{waitingCount===1?'1 waiting check can use this computer.':waitingCount+' waiting checks can use this computer.'}</p>{/if}
        <p>Waiting and automatic checks may start immediately. Project permissions stay the same.</p>
      {:else}
        <p>Active checks will finish. New checks will wait or use another allowed computer until you resume.</p>
      {/if}
    </div>
    <div class="controls">
      <button disabled={pending||!online} onclick={availability}>{reviewHost.resume?'Confirm resume':'Confirm pause'}</button>
      <button class="quiet" disabled={pending} onclick={()=>reviewHost=null}>Cancel</button>
    </div>
  </section>
{/if}
{#if otherBusy && otherId}
  <button class="switch" disabled={pending} onclick={()=>chooseComputer(otherId!)}>{otherName} is busy with {otherBusy} · View computer</button>
{:else if unavailable && alternative && otherId && !data.checksDisabled}
  <button class="switch" disabled={pending||!online} onclick={()=>chooseComputer(otherId!)}>Switch to {remote?'this computer':otherName}</button>
{/if}
{#if paused}
  <p class="pause-note" role="status">{hostName} is paused for all projects. {pauseStatus}</p>
{/if}
{/if}
{#if data.waiting}
  <section class="watch" aria-label="Waiting check">
    <div>
      <b>{data.waiting.scenario==='project'?'Project tests':'Machine check'} waiting · {data.waiting.sha.slice(0,8)}</b>
      <p>{waitReason(data.waiting,data)}</p>
      {#if otherId && !data.managerOnly && data.paused?.includes(otherId) && (remote?data.waiting.local:data.waiting.worker===otherId)}
        <button class="quiet" disabled={pending} onclick={()=>chooseComputer(otherId!)}>View {remote?'this computer':otherName}</button>
      {/if}
      {#if data.waiting.extras?.length}
        <p>Runs once on the first free worker from this list. You can close this window.</p>
        <p>{[data.waiting.worker,...data.waiting.extras].map(id=>data?.workers?.find(w=>w.id===id)?.name??'Removed computer').join(' · ')}</p>
      {:else if !data.waiting.worker || data.waiting.worker===data.worker?.id}
        <p>Starts once when {data.waiting.worker?(data.worker?.name+(data.waiting.local?' or this computer':'')):'this computer'} is available. You can close this window.</p>
      {/if}
    </div>
    <button disabled={pending||!online} onclick={cancelWaiting(data.waiting.id)}>Cancel request</button>
  </section>
{:else if permitted && !data.checksDisabled && !reviewing && (busy||occupied||paused||offline||limit) && (!data.managerOnly||data.worker)}
  {#key JSON.stringify([data.project,computerId,data.worker?.id,both,project,data.additional])}
    <QueueCheck worker={data.worker} {extras} poolOnly={!!extra} {remote} {both} {project} disabled={pending||!online} submit={queueCheck}/>
  {/key}
{/if}
{#if data.pairing}<Computers automaticExtras={data.watch?.extras} waitingExtras={data.waiting?.extras} {manualAccess} additional={data.additional} ubuntuWorker={data.ubuntuWorker} project={data.project} {allowWorker} ready={online&&!pending} {canWorker} container={!!data.container} pairing={data.pairing} worker={data.worker} workers={data.workers} occupied={data.occupancy} busy={!!(data.worker && data.occupancy?.[data.worker.id])} {token}/>{/if}
{#if data.image}
  <BuildImage free={data.localCapacity?.free_gib} image={data.image} {online} change={async ({action,info})=>{
    await api('image/'+action,'POST',{current:info.current,previous:info.previous})
    update(await (await api('status')).json())
  }}/>
{/if}
<Workflows project={data.project} {online} inspect={async()=>(await api('workflows')).json()}/>
<ProjectAccess project={data.project} worker={data.worker} managerOnly={!!data.managerOnly}
  warning={data.overview?.find(item=>item.name===data?.project)?.accessWarning}
  verify={async()=>{await api('projects/verify','POST')}}
  {canLocal} {canWorker} {saveComputers} disabled={!!data.checksDisabled} {online} canAdd={!!(data.addProject??data.addOrganization)}
  setEnabled={async enabled=>{
    await api('projects/checks/'+(enabled?'enable':'disable'),'POST')
    update(await (await api('status')).json())
    setup=null
  }}
  connected={data.projects??[]}
  list={async source=>(await api('projects/available','GET',undefined,'?project='+encodeURIComponent(source))).json()}
  connect={async ({source,name,id})=>(await api('projects/connect','POST',{name,id},'?project='+encodeURIComponent(source))).json()}
  choose={switchProject}/>
{#if data.addOrganization || (data.container && data.addProject)}
  <Organizations compose={!!data.container} projects={data.projects||[]} desktop={!!data.desktop} {online}
    connect={async (name,linkOnly)=>(await api('organizations/'+encodeURIComponent(name)+(linkOnly?'/link':''),'POST')).json()}
    choose={switchProject}/>
{/if}
{#if data.watch || (!extra && permitted && project && !data.checksDisabled && !reviewing && !busy && !blocked && (!data.managerOnly||data.worker))}
  <section class="watch" aria-label="Automatic checks">
    <div>
      {#if data.watch}
        <b>{data.watch.queue?'GitHub queue on':'Automatic checks on'} · {data.watch.computer}</b>
        <p>{watchStatus}</p>
        {#if data.watch.queue && data.watch.review_run && data.watch.warning}
          <a href={'https://github.com/'+data.project+'/actions/runs/'+data.watch.review_run} target="_blank" rel="noreferrer">Review waiting run on GitHub <ArrowUpRight size={14}/></a>
        {/if}
        {#if data.watch.extras?.length}
          <p>Only the workers listed above can take these automatic checks. Turn off and choose again to change the list.</p>
        {/if}
        {#if data.watch.either && data.watch.worker}
          <p>{flexibleStatus(data,data.watch.worker)}</p>
        {/if}
        {#if data.lastScan}
          <p>Last checked GitHub <time datetime={new Date(data.lastScan*1000).toISOString()}>{new Date(data.lastScan*1000).toLocaleString(undefined,{month:'short',day:'numeric',hour:'numeric',minute:'2-digit',second:'2-digit'})}</time></p>
        {/if}
        {#if busy || watchBusy}<p>Turning this off keeps active jobs running.</p>{/if}
      {:else}
        <label>Run automatically
          <select bind:value={trigger} disabled={pending} aria-label="Run automatically">
            <option value="changes">When code changes</option>
            <option value="first">Test now and when code changes</option>
            <option value="queue">When requested on GitHub</option>
          </select>
        </label>
        {#if poolChanged}
          <p role="alert">The list of workers changed. Review it before turning on automatic checks.</p>
          <button class="quiet" onclick={()=>selectedPool=''}>Review computers</button>
        {:else if canWorker && extras.length}
          <label class="either">
            <input type="checkbox" checked={pool} disabled={pending}
              onchange={event=>{selectedPool=event.currentTarget.checked?poolKey:'';eitherId=''}}/>
            Use the first free worker for automatic checks
          </label>
        {/if}
        {#if data.worker && both && !selectedPool}
          <label class="either">
            <input type="checkbox" checked={either} disabled={pending}
              onchange={event=>eitherId=event.currentTarget.checked?data!.worker!.id:''}/>
            Use either computer
          </label>
        {/if}
        <p>{trigger==='queue'?'Pick up waiting and future Test project requests for the latest default branch revision. Leave the ticket blank on GitHub.':trigger==='first'?'Test the latest code as soon as a computer is ready. Then check for changes every minute.':'Skip the current version. Check for new code every minute.'} {#if pool}Turning this on allows these workers to read and run project code automatically until you turn it off. <strong>{[data.worker?.name,...extras.map(w=>w.name)].join(' · ')}</strong>{:else if either}{flexibleStatus(data,eitherId)}{:else}Run on {machine || 'this computer'}.{/if} Only enable this for a project you trust.</p>
      {/if}
    </div>
    <button disabled={pending||!online||(!data.watch&&(poolChanged||(!pool&&!either&&(offline||paused))))} onclick={toggleWatch}>{data.watch?'Turn off':trigger==='first'?'Test and turn on':'Turn on'}</button>
  </section>
{/if}
<section class="history">
  <h2>Recent checks</h2>
  <CheckReport project={data.project} {api} {elapsed}/>
  {#if measured.length}
    <p class="usage">Local job time · <strong>{elapsed(totalSeconds)}</strong> across {measured.length} of {finishedChecks.length} finished checks shown</p>
  {/if}
  {#if !data.jobs.length}<div class="empty"><Clock3 size={18}/>Your checks will appear here.</div>{/if}
  {#each data.jobs as j (j.name)}
    <details>
      <summary>
        <span class={['icon',{bad:!!j.result&&!['success','cancelled'].includes(j.result),neutral:!j.finished||j.result==='cancelled'}]}>
          {#if !j.finished}<LoaderCircle class="motion-safe:animate-spin" size={16}/>{:else if j.result==='success'}<Check size={17}/>{:else if j.result==='cancelled'}<CircleStop size={16}/>{:else}<CircleAlert size={17}/>{/if}
        </span>
        <span class="item">{j.scenario==='project'?'Project tests':j.scenario==='check'?'Machine check':j.scenario==='failure'?'Failure test':'Cancellation test'}<small>{data.worker?(j.worker_name||'This computer')+' · ':''}{j.waiting_id?'Queued here · ':j.queued_job?'GitHub request · ':j.automatic?'Automatic · ':''}{new Date(j.started*1000).toLocaleString(undefined,{month:'short',day:'numeric',hour:'numeric',minute:'2-digit'})}</small></span>
        <span>{j.finished?(results[j.result||'']||j.result):progress[j.stage]||'In progress'}</span>
        <span class="duration">{duration(j)}</span><ChevronDown size={16}/>
      </summary>
      <div class="detail">
        <span>{j.worker_name || "This computer"}</span>
        {#if j.finished}
          <span>Local job time · {j.execution_seconds==null?'Unavailable':elapsed(j.execution_seconds)}</span>
          <span>Computer reserved · {duration(j)} including setup and cleanup</span>
          {#if j.local_wait!=null}<span>Waiting for a computer · {elapsed(j.local_wait)}</span>{/if}
          {#if j.prepare_seconds!=null}<span>Preparing the computer · {elapsed(j.prepare_seconds)}</span>{/if}
          {#if j.github_wait!=null}<span>Waiting on GitHub · {elapsed(j.github_wait)}{j.queued_job?' (includes time preparing the computer)':''}</span>{/if}
          {#if j.cleanup_seconds!=null}<span>Cleaning up · {elapsed(j.cleanup_seconds)}</span>{/if}
        {/if}
        {#if j.automatic}<span>{j.queued_job?'Requested on GitHub':'Automatic check'}</span>{/if}
        <span>Cleanup · {j.no_cleanup?'Not needed':j.cleanup==='clean'?'Verified':j.stage==='reconnect'?'Waiting to reconnect':j.cleanup==='blocked'?'Needs attention':'Pending'}</span>
        {#if j.template}<span>Image · {j.template}</span>{/if}
        {#if j.sha}<span>Commit · {j.sha.slice(0,8)}</span>{/if}
        {#if j.run_id}<a href={runUrl(j)} target="_blank" rel="noreferrer">{j.failed_job?'View failed job':'View GitHub run'} <ArrowUpRight size={14}/></a>{/if}
        {#if j.result==='failure'}<span>{failureHelp(j)}</span>{/if}
        {#if j.detail}<span>{j.detail}</span>{/if}
        {#if j.manager_build||j.worker_build}
          <ServiceBuilds rows={[{manager:j.manager_build,worker:j.worker_build}]}/>
        {/if}
      </div>
    </details>
  {/each}
</section>
{/if}
</div>

<style>
  .plan {font-size:14px;overflow-wrap:anywhere}
  .usage {font-size:14px;color:#374f42;margin:0 0 14px}
  .switch {background:none;color:#1f5845;font-size:14px;font-weight:650;text-align:left;margin:0;padding:12px 0;box-shadow:none;overflow-wrap:anywhere}
  .switch:hover {text-decoration:underline}
  .item {overflow-wrap:anywhere}
  .controls{display:flex;gap:8px;flex-wrap:wrap}
  .watch .quiet{background:#edf2ed;color:#20392f}
  .controls button{width:auto}
  .availability {font-size:14px;margin:0;padding:6px 12px;background:#fff;width:auto;box-shadow:none;border:1px solid #c4ccc5;border-radius:8px}
  .pause-note {font-size:14px;color:#374f42;background:#edf3ea;border-radius:12px;padding:14px}
  .anywhere{background:none;box-shadow:none;color:#215141;padding:6px 0;margin-top:14px;font-size:15px;text-decoration:underline}
  .anywhere:hover{background:none;color:#132d25}
  .content .outcome{font-weight:750;color:#233831;margin-bottom:6px}
  .result-info{display:flex;flex-wrap:wrap;gap:8px 20px;font-size:14px;margin-top:12px;color:#40594d}
  .result-info :is(a,span){display:inline-flex;align-items:center;gap:5px}
  .result-info a{font-weight:750;text-decoration:underline;text-underline-offset:3px}
  .detail span{overflow-wrap:anywhere;min-width:0}
  @media(max-width:660px){.result-info{justify-content:center}}
  .content .preference{font-size:14px;margin-top:4px}
  .watch .either{display:flex;align-items:center;gap:8px;margin-top:10px;cursor:pointer}
  .either input{width:16px;height:16px;accent-color:#183e35}
  .watch select {font:inherit;max-width:100%;border-radius:6px;padding:4px;background:white;color:#25231f}
  .chooser {display:flex;align-items:center;gap:1rem;margin:1rem 0;font-weight:600}
  .chooser select {min-width:0;flex:1;border:1px solid #cbc4bd;border-radius:12px;padding:.65rem;background:white;color:#25231f;font:inherit}
</style>
