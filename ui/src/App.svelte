<script lang="ts">
  import {onMount} from 'svelte'
  import GitHubLink from './GitHubLink.svelte'
  import {ArrowUp, Check, ChevronDown, Clock3, CircleAlert, CircleStop, LoaderCircle, Monitor, ShieldCheck} from '@lucide/svelte'
  import ServiceBuilds, {type Build} from './ServiceBuilds.svelte'
  import {type Summary, type Computers as Hosts} from './activity'
  import Organizations from './Organizations.svelte'
  import Computers from './Computers.svelte'
  import BuildImage from './BuildImage.svelte'
  import ProjectAccess from './ProjectAccess.svelte'
  import Workflows from './Workflows.svelte'
  import Splash from './Splash.svelte'
  import AboutModal from './AboutModal.svelte'
  import briskhavenLogo from './assets/briskhaven-logo.png'

  type Job = {
    manager_build?:Build
    worker_build?:Build
    local_wait?:number|null
    github_wait?:number|null
    prepare_seconds?:number|null
    cleanup_seconds?:number|null
    execution_seconds?:number|null
    no_cleanup?:boolean
    cleanup_help?:string|null
    template?:string|null
    failed_job?:number|null
    waiting_id?:string|null
    queued_job?:number|null
    queued_label?:string|null
    workflow_name?:string|null
    job_name?:string|null
    worker_id:string|null
    automatic:boolean
    worker_name:string|null
    step_name:string|null
    name:string
    project:string
    scenario:string
    stage:string
    started:number
    finished:number|null
    run_id:number|null
    result:string|null
    cleanup:string
    detail:string|null
    sha:string
  }
  type Snapshot={
    hostName?:string
    allJobs?:Job[]
    additional?:string[]
    reserved?:string[]
    ubuntuWorker?:string|null
    workers?:import('svelte').ComponentProps<typeof Computers>['workers']
    allowed?:{local:boolean;worker:string|null}
    overview?:Summary[]
    localCapacity?:Hosts['localCapacity']
    image?:import('svelte').ComponentProps<typeof BuildImage>['image']|null
    macosImage?:{qualified:boolean;ready:boolean;reason?:string|null;task?:{busy:boolean;stage?:string|null;error?:string|null}}|null
    waiting?:{extras?:string[];id:string;worker:string|null;local:boolean;sha:string;scenario:string}|null
    revision?:number
    checksDisabled?:boolean
    managerOnly?:boolean
    container?:boolean
    recovering?:string[]
    addProject?:boolean
    addOrganization?:boolean
    desktop?:boolean
    paused?:string[]
    projects?:string[]
    occupancy?:Record<string,string>
    pairing?:import('svelte').ComponentProps<typeof Computers>['pairing']
    lastScan?:number|null
    watch:{first_pending?:boolean;extras?:string[];review_run?:number;either?:boolean;worker?:string|null;queue?:boolean;branch:string;computer:string;warning:string|null}|null
    worker:import('svelte').ComponentProps<typeof Computers>['worker']
    project:string
    platform:string
    jobs:Job[]
  }

  const token=location.hash.slice(1)||sessionStorage.getItem('session')||''
  if(location.hash){sessionStorage.removeItem('project');sessionStorage.setItem('session',token);history.replaceState(null,'',location.pathname)}

  let data=$state<Snapshot|null>(null)
  let error=$state('')
  let online=$state(false)
  let pending=$state(false)
  let repoFilter=$state('')
  let repoSearch=$state('')
  let reviewingRepo=$state<string|null>(null)
  let manageRepo=$state<string|null>(null)
  let confirmPause=$state<{id:string;name:string;resume:boolean}|null>(null)
  let aboutOpen=$state(false)

  const phaseNames=['Prepare', 'Connect', 'Run', 'Clean up']
  const phaseIndex:Record<string,number>={checking:0,preparing:0,dispatching:1,connecting:1,queued:1,running:2,confirming:2,cleaning:3,releasing:3}
  const progress:Record<string,string>={saving:'Saving',checking:'Checking access',preparing:'Preparing',dispatching:'Sending',connecting:'Connecting',queued:'Waiting',running:'Running',confirming:'Confirming',cleaning:'Cleaning up',releasing:'Waiting for GitHub',cancelling:'Stopping'}
  const results:Record<string,string>={success:'Passed',failure:'Failed',cancelled:'Stopped',interrupted:'Interrupted',error:'Could not run'}

  let localHostName=$derived(data?.hostName || 'This computer')
  let allJobs=$derived(data?.allJobs ?? data?.jobs ?? [])
  let activeJobs=$derived(allJobs.filter(j=>!j.finished || j.cleanup==='blocked'))
  let waitingProjects=$derived((data?.overview??[]).filter(p=>p.waiting))
  let enabledCount=$derived((data?.overview??[]).filter(p=>!p.disabled).length)
  let owners=$derived([...new Set((data?.projects||[]).map(name=>name.split('/')[0]))])
  let filteredJobs=$derived(repoFilter ? allJobs.filter(j=>j.project===repoFilter) : allJobs)
  let filteredRepos=$derived.by(()=>{
    const q=repoSearch.trim().toLowerCase()
    const list=data?.overview??[]
    return q ? list.filter(p=>p.name.toLowerCase().includes(q)) : list
  })
  let managedProject=$derived(manageRepo ?? data?.project ?? '')

  function jobTitle(job:Job):string{
    const wf=job.workflow_name?.trim()
    const jn=job.job_name?.trim()
    if(wf && jn)return wf.toLowerCase()===jn.toLowerCase()?jn:`${wf} · ${jn}`
    if(jn)return jn
    if(wf)return wf
    if(job.scenario==='project')return 'Project check'
    if(job.scenario==='check')return 'Machine check'
    if(job.scenario==='failure')return 'Failure test'
    return 'Cancellation test'
  }
  function hostLabel(job:Job):string{
    return job.worker_name || localHostName
  }
  function platformLabel(cap?:{os?:string;supported_os?:string[];arch?:string}|null):string{
    if(!cap?.os && !cap?.arch && !cap?.supported_os?.length)return ''
    const oses=cap.supported_os?.length?cap.supported_os:[cap.os||'Linux']
    return [oses.join(' + '), cap.arch].filter(Boolean).join(' · ')
  }
  function runUrl(job:Job):string{
    const run='https://github.com/'+job.project+'/actions/runs/'+job.run_id
    return job.result==='failure' && job.failed_job ? run+'/job/'+job.failed_job : run
  }
  function elapsed(seconds:number):string{
    return seconds<60?seconds+'s':Math.floor(seconds/60)+'m '+seconds%60+'s'
  }
  function duration(job:Job):string{
    if(!job.finished)return 'In progress'
    return elapsed(Math.max(0, job.finished-job.started))
  }
  function queryFor(projectName?:string):string{
    const chosen=projectName ?? data?.project
    return chosen ? '?project='+encodeURIComponent(chosen) : ''
  }
  async function api(path:string,method='GET',body?:object,projectName?:string){
    const headers:Record<string,string>={'X-GitterUp':token}
    if(body)headers['Content-Type']='application/json'
    const query=projectName!==undefined ? (projectName ? '?project='+encodeURIComponent(projectName) : '') : queryFor()
    const res=await fetch('/api/'+path+query,{method,headers,body:body?JSON.stringify(body):undefined})
    if(res.status===401)throw Error('Open the dashboard from GitterUp to reconnect.')
    if(!res.ok)throw Error(await res.text()||'Could not reach the manager.')
    return res
  }
  function update(next:Snapshot){
    if((next.revision??0)>=(data?.revision??0))data=next
  }
  async function refresh(){
    update(await (await api('status')).json())
  }
  async function enableLocalMacos(){
    if(pending||!online)return
    pending=true;error=''
    try{
      await api('macos-image/prepare','POST',undefined,'')
      await refresh()
    }catch(e){error=(e as Error).message}finally{pending=false}
  }
  async function toggleHostPause(){
    if(pending||!online||!confirmPause)return
    pending=true;error=''
    try{
      await api('computers/'+confirmPause.id+'/'+(confirmPause.resume?'resume':'pause'),'POST')
      confirmPause=null
      await refresh()
    }catch(e){error=(e as Error).message}finally{pending=false}
  }
  async function toggleRepo(repo:string,enable:boolean){
    if(pending||!online)return
    pending=true;error=''
    try{
      await api('projects/checks/'+(enable?'enable':'disable'),'POST',undefined,repo)
      await refresh()
    }catch(e){error=(e as Error).message}finally{pending=false}
  }
  async function jobAction(job:Job){
    if(pending||!online)return
    pending=true;error=''
    try{
      const kind=job.cleanup==='blocked'?'cleanup':'cancel'
      await api('jobs/'+job.name+'/'+kind,'POST',undefined,job.project)
      await refresh()
    }catch(e){error=(e as Error).message}finally{pending=false}
  }
  async function allowWorker(id:string){
    if(!online||pending||!data?.allowed)throw Error('Check the connection and try again.')
    pending=true
    try{
      await api('projects/computers','POST',{previous:data.allowed,next:{local:!data.managerOnly&&data.allowed.local,worker:id}})
      await refresh()
    }finally{pending=false}
  }
  async function manualAccess(worker:string,allow:boolean){
    if(!online||pending||!data?.allowed?.worker)throw Error('Review the project connection and try again.')
    pending=true
    try{
      await api('projects/manual','POST',{primary:data.allowed.worker,worker,allow})
      await refresh()
    }finally{pending=false}
  }
  async function saveComputers(previous:{local:boolean;worker:string|null},local:boolean,worker:string|null){
    await api('projects/computers','POST',{previous,next:{local,worker}},managedProject)
    await refresh()
  }

  onMount(()=>{
    let stopped=false,ws:WebSocket|undefined,timer:number
    async function connect(){
      try{
        const res=await fetch('/api/status',{headers:{'X-GitterUp':token}})
        if(res.status===401)throw Error('Open the dashboard from GitterUp to reconnect.')
        if(!res.ok)throw Error(await res.text()||'Could not reach the manager.')
        const next:Snapshot=await res.json()
        if(stopped)return
        data=next
        const qs=next.project?'?project='+encodeURIComponent(next.project):''
        ws=new WebSocket('ws://'+location.host+'/api/events'+qs,token)
        ws.onopen=()=>{online=true;error=''}
        ws.onmessage=e=>update(JSON.parse(e.data))
        ws.onclose=()=>{online=false;if(!stopped)timer=window.setTimeout(connect,2000)}
      }catch(e){online=false;error=(e as Error).message;if(!stopped)timer=window.setTimeout(connect,5000)}
    }
    connect()
    return ()=>{stopped=true;clearTimeout(timer);ws?.close()}
  })
</script>

<Splash />
<AboutModal open={aboutOpen} onclose={()=>{aboutOpen=false}} />

<div class="wrap">
<header class="flex items-center justify-between gap-2">
  <div class="brand-group">
    <div class="flex items-center gap-2 brand"><span class="mark"><ArrowUp strokeWidth={3.4} size={21}/></span>GitterUp</div>
    <button type="button" class="by-pill" onclick={()=>{aboutOpen=true}} title="About GitterUp and Briskhaven Labs" data-about-trigger>
      <img src={briskhavenLogo} alt="" width="15" height="15" />
      <span><span class="by-prefix">by </span>Briskhaven Labs</span>
    </button>
  </div>
  <div class="flex items-center gap-2 connection"><span class={['dot',{online}]}></span>{online?'Manager connected':'Connecting…'}</div>
</header>

{#if error}<p class="alert" role="alert">{error}</p>{/if}

{#if data}
  <!-- 1. Fleet Computers -->
  <section class="panel" aria-label="Computers">
    <div class="section-head">
      <h2>Computers</h2>
      <span class="meta">Disposable VM per job</span>
    </div>
    <div class="computer-grid">
      {#if !data.managerOnly}
        <div class="computer-card">
          <div class="card-top">
            <span class="host-name"><Monitor size={16}/>{localHostName}</span>
            <span class={['pill', data.paused?.includes('local')?'paused':data.occupancy?.['local']?'running':'idle']}>
              {data.paused?.includes('local')?'Paused':data.occupancy?.['local']?'Running':'Idle'}
            </span>
          </div>
          <p class="card-meta">
            {#if platformLabel(data.localCapacity)}<span>{platformLabel(data.localCapacity)}</span> · {/if}
            {#if data.occupancy?.['local']}Running {data.occupancy['local']}
            {:else if data.localCapacity}{data.localCapacity.cores} cores · {data.localCapacity.free_gib} GiB free
            {:else}Ready{/if}
          </p>
          <div class="card-actions">
            <button class="chip-btn" disabled={pending||!online}
              onclick={()=>confirmPause={id:'local',name:localHostName,resume:!!data?.paused?.includes('local')}}>
              {data.paused?.includes('local')?'Resume':'Pause'}
            </button>
            {#if data.macosImage && !data.macosImage.ready}
              {#if data.macosImage.task?.busy}
                <span class="meta">{data.macosImage.task.stage||'Setting up macOS builds…'}</span>
              {:else if data.macosImage.qualified}
                <button class="chip-btn" disabled={pending||!online} onclick={enableLocalMacos}>Enable macOS builds</button>
              {/if}
            {/if}
          </div>
          {#if data.macosImage?.task?.error}
            <p class="card-meta">{data.macosImage.task.error}</p>
          {/if}
        </div>
      {/if}
      {#each data.workers??[] as w (w.id)}
        <div class="computer-card">
          <div class="card-top">
            <span class="host-name"><Monitor size={16}/>{w.name}</span>
            <span class={['pill', !w.online?'offline':data.paused?.includes(w.id)?'paused':data.occupancy?.[w.id]?'running':'idle']}>
              {!w.online?'Offline':data.paused?.includes(w.id)?'Paused':data.occupancy?.[w.id]?'Running':'Idle'}
            </span>
          </div>
          <p class="card-meta">
            {#if !w.online}Waiting to reconnect
            {:else}
              {#if platformLabel(w.capacity)}<span>{platformLabel(w.capacity)}</span> · {/if}
              {#if data.occupancy?.[w.id]}Running {data.occupancy[w.id]}
              {:else if w.capacity}{w.capacity.cores} cores · {w.capacity.free_gib} GiB free
              {:else}Connected{/if}
            {/if}
          </p>
          <button class="chip-btn" disabled={pending||!online}
            onclick={()=>confirmPause={id:w.id,name:w.name,resume:!!data?.paused?.includes(w.id)}}>
            {data.paused?.includes(w.id)?'Resume':'Pause'}
          </button>
        </div>
      {/each}
    </div>

    {#if confirmPause}
      <div class="confirm-bar">
        <span>{confirmPause.resume?'Resume':'Pause'} <b>{confirmPause.name}</b> for all repositories?</span>
        <div class="controls">
          <button class="primary-sm" disabled={pending||!online} onclick={toggleHostPause}>{confirmPause.resume?'Confirm resume':'Confirm pause'}</button>
          <button class="chip-btn" disabled={pending} onclick={()=>confirmPause=null}>Cancel</button>
        </div>
      </div>
    {/if}

    {#if data.pairing}
      <Computers automaticExtras={data.watch?.extras} waitingExtras={data.waiting?.extras} {manualAccess}
        additional={data.additional} ubuntuWorker={data.ubuntuWorker} project={data.project}
        {allowWorker} ready={online&&!pending} canWorker={true} container={!!data.container}
        pairing={data.pairing} worker={data.worker} workers={data.workers}
        occupied={data.occupancy} busy={!!(data.worker && data.occupancy?.[data.worker.id])} {token}/>
    {/if}
    {#if data.image}
      <BuildImage free={data.localCapacity?.free_gib} image={data.image} {online} change={async ({action,info})=>{
        await api('image/'+action,'POST',{current:info.current,previous:info.previous})
        await refresh()
      }}/>
    {/if}
  </section>

  <!-- 2. Live Active & Queued Jobs (FIFO across all repos) -->
  <section class="panel" aria-label="Active and queued builds">
    <div class="section-head">
      <h2>Active & queued builds</h2>
      <span class="meta">Shared FIFO pool · {enabledCount} enabled {enabledCount===1?'repo':'repos'}</span>
    </div>
    {#if activeJobs.length || waitingProjects.length}
      <div class="active-list">
        {#each activeJobs as job (job.name)}
          <div class="active-card">
            <div class="active-top">
              <div>
                <div class="repo-eyebrow">{job.project}</div>
                <strong class="active-title">{jobTitle(job)}</strong>
                <span class="active-sub">{hostLabel(job)} · {progress[job.stage]||job.stage}{#if job.step_name} · {job.step_name}{/if}</span>
              </div>
              <button class="chip-btn" disabled={pending||!online||job.stage==='cleaning'||job.stage==='cancelling'} onclick={()=>jobAction(job)}>
                {job.cleanup==='blocked'?'Retry cleanup':'Stop'}
              </button>
            </div>
            {#if job.cleanup!=='blocked' && phaseIndex[job.stage]!==undefined}
              <ol class="trail" aria-label="Progress">
                {#each phaseNames as phase,index}
                  <li class={{done:index<phaseIndex[job.stage]}} aria-current={index===phaseIndex[job.stage]?'step':undefined}>{phase}</li>
                {/each}
              </ol>
            {/if}
          </div>
        {/each}
        {#each waitingProjects as item (item.name)}
          <div class="active-card">
            <div class="active-top">
              <div>
                <div class="repo-eyebrow">{item.name}</div>
                <strong class="active-title">Queued build waiting for a free computer</strong>
              </div>
            </div>
          </div>
        {/each}
      </div>
    {:else}
      <p class="idle-banner"><ShieldCheck size={17}/>All computers idle. Automatically watching {enabledCount} enabled {enabledCount===1?'repository':'repositories'} for queued GitHub Actions jobs.</p>
    {/if}
  </section>

  <!-- 3. Unified Recent Builds Feed -->
  <section class="panel" aria-label="Recent builds">
    <div class="section-head">
      <h2>Recent builds</h2>
      {#if data.projects && data.projects.length>1}
        <select class="filter-select" aria-label="Filter recent builds by repository" bind:value={repoFilter}>
          <option value="">All repositories ({allJobs.length})</option>
          {#each owners as owner}
            <optgroup label={owner}>
              {#each data.projects.filter(name=>name.startsWith(owner+'/')) as name}
                <option value={name}>{name}</option>
              {/each}
            </optgroup>
          {/each}
        </select>
      {/if}
    </div>
    {#if !filteredJobs.length}
      <div class="empty"><Clock3 size={18}/>Recent GitHub Actions builds will appear here.</div>
    {:else}
      {#each filteredJobs as j (j.name)}
        <details>
          <summary>
            <span class={['icon',{bad:!!j.result&&!['success','cancelled'].includes(j.result),neutral:!j.finished||j.result==='cancelled'}]}>
              {#if !j.finished}<LoaderCircle class="motion-safe:animate-spin" size={16}/>{:else if j.result==='success'}<Check size={17}/>{:else if j.result==='cancelled'}<CircleStop size={16}/>{:else}<CircleAlert size={17}/>{/if}
            </span>
            <span class="item">
              {jobTitle(j)}
              <small><b>{j.project}</b> · {hostLabel(j)}{j.queued_label?' · '+j.queued_label:''} · {new Date(j.started*1000).toLocaleString(undefined,{month:'short',day:'numeric',hour:'numeric',minute:'2-digit'})}</small>
            </span>
            <span>{j.finished?(results[j.result||'']||j.result):progress[j.stage]||'In progress'}</span>
            <span class="duration">{duration(j)}</span>
            <ChevronDown size={16}/>
          </summary>
          <div class="detail">
            <span>Host · {hostLabel(j)}</span>
            {#if j.finished}
              <span>Job time · {j.execution_seconds==null?'Unavailable':elapsed(j.execution_seconds)}</span>
              <span>Total · {duration(j)}</span>
              {#if j.prepare_seconds!=null}<span>Prepare · {elapsed(j.prepare_seconds)}</span>{/if}
              {#if j.cleanup_seconds!=null}<span>Cleanup · {elapsed(j.cleanup_seconds)}</span>{/if}
            {/if}
            <span>Cleanup · {j.no_cleanup?'Not needed':j.cleanup==='clean'?'Verified':j.stage==='reconnect'?'Waiting to reconnect':j.cleanup==='blocked'?'Needs attention':'Pending'}</span>
            {#if j.sha}<span>Commit · {j.sha.slice(0,8)}</span>{/if}
            {#if j.run_id}<GitHubLink href={runUrl(j)} label={j.failed_job?'View failed job':'View GitHub run'}/>{/if}
            {#if j.detail}<span>{j.detail}</span>{/if}
            {#if j.manager_build||j.worker_build}
              <ServiceBuilds rows={[{manager:j.manager_build,worker:j.worker_build}]}/>
            {/if}
          </div>
        </details>
      {/each}
    {/if}
  </section>

  <!-- 4. Connected Repositories -->
  <section class="panel" aria-label="Connected repositories">
    <div class="section-head">
      <h2>Connected repositories ({data.overview?.length ?? 0})</h2>
      <input class="search-input" type="search" bind:value={repoSearch} placeholder="Filter repositories…" aria-label="Filter connected repositories"/>
    </div>
    <div class="repo-list">
      {#each filteredRepos as repo (repo.name)}
        <div class="repo-row">
          <div class="repo-info">
            <strong class="repo-name">{repo.name}</strong>
            <span class="repo-meta">
              {#if repo.disabled}Disabled
              {:else if repo.watching}Auto FIFO
              {:else}Ready{/if}
              {#if repo.last} · Last: {repo.last.result}{/if}
              {#if repo.accessWarning} · Access warning{/if}
            </span>
          </div>
          <div class="repo-actions">
            <button class="chip-btn" disabled={pending||!online}
              onclick={()=>reviewingRepo=reviewingRepo===repo.name?null:repo.name}>
              {reviewingRepo===repo.name?'Hide runs-on':'Review runs-on'}
            </button>
            <button class={['chip-btn',{off:!repo.disabled}]} disabled={pending||!online}
              onclick={()=>toggleRepo(repo.name,repo.disabled)}>
              {repo.disabled?'Enable':'Disable'}
            </button>
          </div>
        </div>
        {#if reviewingRepo===repo.name}
          <div class="workflow-drawer">
            {#key repo.name}
              <Workflows project={repo.name} {online} inspect={async()=>(await api('workflows','GET',undefined,repo.name)).json()}/>
            {/key}
          </div>
        {/if}
      {:else}
        <p class="meta">No connected repositories match your filter.</p>
      {/each}
    </div>

    <div class="org-tools">
      {#if data.addOrganization || (data.container && data.addProject)}
        <Organizations compose={!!data.container} projects={data.projects||[]} desktop={!!data.desktop} {online}
          suggest={async()=>(await (await api('organizations/suggestions','GET',undefined,'')).json()).orgs??[]}
          connect={async (name,linkOnly)=>(await api('organizations/'+encodeURIComponent(name)+(linkOnly?'/link':''),'POST')).json()}
          choose={name=>{repoFilter=name}}/>
      {/if}
      <ProjectAccess project={managedProject} worker={data.worker} managerOnly={!!data.managerOnly}
        warning={data.overview?.find(item=>item.name===managedProject)?.accessWarning}
        verify={async()=>{await api('projects/verify','POST',undefined,managedProject)}}
        canLocal={!data.managerOnly&&(data.allowed?.local??true)}
        canWorker={!!data.worker&&(!data.allowed||data.allowed.worker===data.worker.id)}
        {saveComputers} disabled={!!data.overview?.find(item=>item.name===managedProject)?.disabled}
        {online} canAdd={!!(data.addProject??data.addOrganization)}
        setEnabled={async enabled=>{await toggleRepo(managedProject,enabled)}}
        connected={data.projects??[]}
        list={async source=>(await api('projects/available','GET',undefined,source)).json()}
        connect={async ({source,name,id})=>(await api('projects/connect','POST',{name,id},source)).json()}
        choose={name=>{manageRepo=name;repoFilter=name}}/>
    </div>
  </section>
{/if}

<footer class="studio-footer">
  <button type="button" class="footer-about" onclick={()=>{aboutOpen=true}}>
    <img src={briskhavenLogo} alt="" width="16" height="16" />
    <span>Maintained by <b>Briskhaven Labs</b> · About</span>
  </button>
</footer>
</div>

<style>
  .brand-group{display:flex;align-items:center;gap:10px;min-width:0}
  .by-pill{display:inline-flex;align-items:center;gap:6px;margin:0;width:auto;padding:4px 10px 4px 7px;border-radius:999px;background:#ffffff;border:1px solid #d5dcd4;color:#2e443b;font-size:12px;font-weight:700;box-shadow:none;white-space:nowrap}
  .by-pill:hover{background:#eff3ef;border-color:#19865e;color:#142720}
  .by-pill img{width:15px;height:15px;object-fit:contain;flex:none}
  .studio-footer{display:flex;justify-content:center;margin-top:28px;padding-top:16px;border-top:1px solid #dfe2da}
  .footer-about{display:inline-flex;align-items:center;gap:7px;margin:0;width:auto;padding:6px 12px;border-radius:999px;background:transparent;color:#4f5e57;font-size:13px;font-weight:600;box-shadow:none}
  .footer-about:hover{background:#edeee8;color:#1d2824}
  .footer-about img{width:16px;height:16px;object-fit:contain;flex:none}
  .footer-about b{color:#1d2824;font-weight:750}
  @media(max-width:660px){.by-prefix{display:none}.by-pill{font-size:11px;padding:3px 8px 3px 6px}}
  .panel{margin-top:24px;background:white;border:1px solid #dfe2da;border-radius:16px;padding:20px}
  .section-head{display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap;margin-bottom:14px}
  .section-head h2{margin:0}
  .meta{font-size:13px;color:#5a6860}
  .computer-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(240px,1fr));gap:12px}
  .computer-card{background:#f7f8f4;border:1px solid #dfe2da;border-radius:12px;padding:14px;display:grid;gap:8px}
  .card-top{display:flex;align-items:center;justify-content:space-between;gap:8px}
  .card-actions{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
  .host-name{display:inline-flex;align-items:center;gap:6px;font-weight:750;font-size:15px}
  .card-meta{font-size:13px;color:#55635b;margin:0}
  .pill{font-size:12px;font-weight:750;padding:3px 9px;border-radius:99px}
  .pill.idle{background:#dfefe7;color:#10794e}
  .pill.running{background:#ffe9dc;color:#a6360b}
  .pill.paused,.pill.offline{background:#e7eae6;color:#525e57}
  .chip-btn{margin:0;width:fit-content;padding:6px 12px;font-size:13px;font-weight:700;border-radius:8px;background:white;color:#1d2f27;border:1px solid #c6cfc8;box-shadow:none}
  .chip-btn:hover{background:#eff2ee}
  .primary-sm{margin:0;width:auto;padding:7px 14px;font-size:13px;font-weight:750;border-radius:8px;background:#183e35;color:white;box-shadow:none}
  .confirm-bar{display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap;margin-top:12px;padding:12px 14px;background:#fff6f2;border:1px solid #f0cbbd;border-radius:10px;font-size:14px}
  .controls{display:flex;gap:8px}
  .active-list{display:grid;gap:12px}
  .active-card{background:#f8f9f5;border:1px solid #dce2dc;border-radius:12px;padding:14px}
  .active-top{display:flex;align-items:flex-start;justify-content:space-between;gap:12px}
  .repo-eyebrow{font-size:12px;font-weight:700;color:#53635b}
  .active-title{display:block;font-size:16px;margin-top:2px}
  .active-sub{display:block;font-size:13px;color:#5a6860;margin-top:2px}
  .idle-banner{display:flex;align-items:center;gap:8px;margin:0;padding:12px 14px;background:#f4f7f4;border-radius:10px;font-size:14px;color:#2e4a3d}
  .filter-select,.search-input{border:1px solid #c6cfc8;border-radius:9px;padding:7px 11px;font:inherit;font-size:14px;background:white;color:#1d2824}
  .repo-list{display:grid}
  .repo-row{display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap;padding:11px 0;border-top:1px solid #e6e9e3}
  .repo-info{min-width:0}
  .repo-name{display:block;font-size:14px;overflow-wrap:anywhere}
  .repo-meta{display:block;font-size:12px;color:#5e6c64}
  .repo-actions{display:flex;gap:8px;flex-wrap:wrap}
  .workflow-drawer{padding:6px 14px 14px;background:#f8f9f5;border-radius:10px;margin-bottom:8px}
  .org-tools{margin-top:14px;border-top:1px solid #e6e9e3;padding-top:10px}
  .item{overflow-wrap:anywhere}
  .detail span{overflow-wrap:anywhere;min-width:0}
</style>
