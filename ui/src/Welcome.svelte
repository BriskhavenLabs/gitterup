<script lang="ts">
  import {onMount} from 'svelte'
  import {Channel,invoke} from '@tauri-apps/api/core'
  import {ArrowUp, ArrowUpRight, Check, LoaderCircle, CircleAlert, Monitor} from '@lucide/svelte'
  import SetupLink from './SetupLink.svelte'
  import Machine from './Machine.svelte'

  const isWindows=typeof navigator!=='undefined'&&/win/i.test(navigator.platform||navigator.userAgent)
  const device=isWindows?'PC':'Mac'

  type Report={
    cleanupPending?:boolean
    system:string
    cores:number
    memory:number
    free:number
    virtualization:boolean
    lima:boolean
    template:boolean
    pwsh?:boolean
    defaultSwitch?:boolean
    credentialReady?:boolean
    issue:string|null
  }
  type Step='update'|'enroll'|'approval'|'worker'|'joined'|'welcome'|'inspect'|'connect'|'waiting'|'start'
  let disconnecting=$state(false)
  const query=new URLSearchParams(location.search)
  let managerOnly=$state(false)
  let joining=$state(query.has('worker')||isWindows)
  let step=$state<Step>(query.has('update')?'update':query.has('worker')?(isWindows?'joined':'worker'):'welcome')
  let name=$state(isWindows?'Windows PC':'Build Mac')
  let code=$state('')
  let address=$state('')
  let manager=$state('')
  let hostName=$state('')
  type DiscoveredManager={name:string;address:string}
  let discovered=$state<DiscoveredManager[]>([])
  let selectedManager=$state('')
  let scanning=$state(false)
  let scannedOnce=$state(false)
  let ghOrgs=$state<string[]>([])
  let loadedOrgs=$state(false)
  type WorkerActivity={
    project:string
    title:string
    stage:string
    started_at:number
  }
  type WorkerStatus={
    connected:boolean
    assigned:boolean
    running:boolean
    manager?:string|null
    address?:string|null
    hostName?:string
    baseReady?:boolean
    activity?:WorkerActivity|null
  }
  let workerStatus=$state<WorkerStatus|null>(null)
  let nowSec=$state(Math.floor(Date.now()/1000))
  function formatElapsed(startedAt:number,now:number):string{
    const secs=Math.max(0,now-startedAt)
    return secs<60?`${secs}s`:`${Math.floor(secs/60)}m ${String(secs%60).padStart(2,'0')}s`
  }
  let workerTitle=$derived(
    !workerStatus?'Checking connection'
    :workerStatus.activity?`${workerStatus.activity.stage} build`
    :workerStatus.assigned?'Working on a build'
    :workerStatus.connected?'Worker connected'
    :workerStatus.running?'Waiting for the manager'
    :isWindows?'Worker stopped':'Checking worker startup'
  )
  async function refreshWorkerStatus(){
    let status:WorkerStatus|null
    try{status=await send<WorkerStatus>('worker_connection')}catch{status=null}
    workerStatus=status
    if(status?.manager && !manager)manager=status.manager
    if(status?.hostName)hostName=status.hostName
  }
  $effect(()=>{
    if(step!=='joined')return
    let closed=false
    let next:number
    async function pollWorker(){
      await refreshWorkerStatus()
      if(closed)return
      next=window.setTimeout(pollWorker,3000)
    }
    pollWorker()
    return ()=>{closed=true;clearTimeout(next);workerStatus=null}
  })
  $effect(()=>{
    if(step!=='joined' || !workerStatus?.activity)return
    nowSec=Math.floor(Date.now()/1000)
    const tick=window.setInterval(()=>{nowSec=Math.floor(Date.now()/1000)},1000)
    return ()=>window.clearInterval(tick)
  })
  let advanced=$state(false)
  let report=$state<Report|null>(null)
  let org=$state('')
  let organization=$state(false)
  type Progress={registered:boolean;owner?:string|null;connected:boolean;running:boolean}
  let registered=$state(false)
  let verified=$state(false)
  let offerRepair=$state(false)
  let owner=$state('')
  function account(result:Progress){
    registered=result.registered
    owner=result.owner||''
  }
  let busy=$state('')
  let error=$state('')
  let timer:number
  let session=0
  let setupLink=$state('')
  const stages=$derived(['This '+device,joining?'Pair':'GitHub','Finish'])
  const index=$derived(['start','worker','joined'].includes(step)?2:['connect','waiting','enroll','approval'].includes(step)?1:0)
  const title=$derived(
    step==='update'?'Update this '+device+'?'
    :step==='enroll'?'Connect to your dashboard'
    :step==='approval'?'Check your dashboard'
    :step==='worker'?'Start this worker'
    :step==='joined'?workerTitle
    :step==='welcome'?'Welcome to GitterUp'
    :step==='inspect'?report?.cleanupPending?'Finish interrupted setup':report?.issue?'One thing to fix':'Prepare this '+device
    :step==='connect'?'Connect GitHub'
    :step==='waiting'?'Choose your project'
    :'Ready to open'
  )
  const send=<T,>(action:string,org:string|null=null)=>invoke<T>('first_run',{action,org})
  function failure(e:unknown){error=String(e);busy=''}
  async function inspect(){
    busy='Checking this '+device;error='';offerRepair=false
    try{report=await send<Report>('inspect');step='inspect';busy=''}catch(e){failure(e)}
  }
  async function cleanupSetup(){
    busy='Removing the temporary setup computer';error=''
    try{
      await send('cleanup_setup')
      await inspect()
    }catch(e){failure(e)}
  }
  async function managerSetup(resume=false){
    busy='Checking your installation';error=''
    try{
      const result=await send<Progress & {managerOnly:boolean}>(resume?'resume_connect':'manage_only')
      managerOnly=resume?result.managerOnly:true;joining=false;account(result)
      step=result.connected?'start':'connect';busy=''
    }catch(e){failure(e)}
  }
  const preparation=new Map([
    ['lima','Downloading and verifying Lima'],
    ['ubuntu','Downloading and starting Ubuntu'],
    ['tools','Installing build tools'],
    ['verify','Starting a temporary computer'],
    ['sample','Running the sample build'],
    ['cleanup','Removing the temporary computer']
  ])
  let elapsed=$state<number|null>(null)
  async function prepare(repair=false){
    busy='Checking this '+device
    error='';offerRepair=false
    const started=performance.now()
    elapsed=0
    const clock=window.setInterval(()=>elapsed=Math.floor((performance.now()-started)/1000),1000)
    let active=true
    try{
      const progress=new Channel<string>(stage=>{
        const text=preparation.get(stage)
        if(active && text)busy=text
      })
      const result=await invoke<Progress & {worker:boolean}>('first_run',{action:repair?'repair_image':'prepare',progress})
      verified=true
      account(result)
      if(result.registered || result.connected)joining=false
      step=result.worker?'worker':result.connected?'start':joining?'enroll':'connect';busy=''
    }catch(e){
      active=false;busy='Checking this '+device
      // Preparation can leave a newly saved image or unfinished cleanup.
      // Only offer a replacement after checking what is actually on disk.
      try{
        report=await send<Report>('inspect')
        offerRepair=!isWindows && report.template && !report.cleanupPending && !report.issue
      }catch{offerRepair=false}
      failure(e)
    }finally{
      active=false
      window.clearInterval(clock)
      elapsed=null
    }
  }
  async function poll(id:number){
    if(id!==session)return
    try{
      const result=await send<Progress>('connected')
      if(id!==session)return
      account(result)
      if(result.connected){setupLink='';step='start';return}
      if(!result.running){setupLink='';step='connect';error=registered?'The link closed. Your registration is saved. Choose a browser to continue.':'The connection closed. Start again to continue.';return}
      timer=window.setTimeout(()=>poll(id),1500)
    }catch(e){if(id===session){setupLink='';step='connect';failure(e)}}
  }
  async function scanManagers(){
    scanning=true;error=''
    try{
      const result=await send<{managers:DiscoveredManager[];hostname?:string}>('discover_managers')
      discovered=result?.managers??[]
      if(result?.hostname && (name==='Build Mac' || name==='Windows PC'))name=result.hostname
      if(discovered.length===1){
        selectedManager=discovered[0].address
      }else if(discovered.length>1 && !discovered.some(m=>m.address===selectedManager)){
        selectedManager=discovered[0].address
      }else if(!discovered.length){
        selectedManager=''
      }
    }catch{
      discovered=[]
    }finally{
      scanning=false
      scannedOnce=true
    }
  }
  async function loadGhOrgs(){
    if(loadedOrgs)return
    loadedOrgs=true
    try{
      const result=await send<{orgs:string[]}>('list_gh_orgs')
      ghOrgs=result?.orgs??[]
    }catch{
      ghOrgs=[]
    }
  }
  $effect(()=>{
    if(step==='enroll' && !scannedOnce && !scanning){
      scanManagers()
    }
  })
  $effect(()=>{
    if(step==='connect' && organization && !registered && !loadedOrgs){
      loadGhOrgs()
    }
  })
  async function enroll(){
    error='';busy='Connecting to the manager'
    const chosenAddress=advanced&&address.trim()?address.trim():(selectedManager||null)
    try{
      await invoke('first_run',{action:'enroll',enrollment:{name:name.trim(),code:code.replace(/\s/g,''),address:chosenAddress}})
      code='';busy='';step='approval';timer=window.setTimeout(pairStatus,600)
    }catch(e){failure(e)}
  }
  async function pairStatus(){
    try{
      const result=await send<{manager:string}|null>('pair_status')
      if(step!=='approval')return
      if(!result){timer=window.setTimeout(pairStatus,800);return}
      manager=result.manager;step='worker'
    }catch(e){step='enroll';advanced=true;failure(e)}
  }
  async function cancelPair(){
    clearTimeout(timer);step='enroll'
    try{await send('cancel_pair')}catch(e){failure(e)}
  }
  async function forgetWorker(){
    busy='Disconnecting';error=''
    try{
      await send('forget_worker')
      step='welcome';joining=isWindows;disconnecting=false;manager='';address='';busy=''
    }catch(e){failure(e)}
  }
  async function startWorker(){
    busy='Starting the worker';error=''
    try{
      await send('start_worker')
      busy=''
      step='joined'
      await refreshWorkerStatus()
    }catch(e){failure(e)}
  }
  async function stopWorker(){
    busy='Stopping the worker';error=''
    try{
      await send('stop_worker')
      busy=''
      await refreshWorkerStatus()
    }catch(e){failure(e)}
  }
  async function retryConnection(){
    session++
    clearTimeout(timer)
    setupLink=''
    busy='Closing the private link';error=''
    try{
      const result=await send<Progress>('cancel_connect')
      account(result)
      step=result.connected?'start':'connect'
      busy=''
    }catch(e){failure(e)}
  }
  async function connect(linkOnly=false){
    if(busy)return
    busy=linkOnly?'Preparing a private link':'Opening your default browser';error=''
    const id=++session
    try{
      const result=await send<{url:string}|null>(linkOnly?'connect_link':'connect',organization&&!registered?org.trim():null)
      setupLink=result?.url||''
      step='waiting';busy='';timer=window.setTimeout(()=>poll(id),1000)
    }catch(e){failure(e)}
  }
  async function open(action:string){
    busy='Opening GitterUp';error=''
    try{await send(action)}catch(e){failure(e)}
  }
  async function update(){
    busy='Updating the background service';error=''
    try{
      const result=await send<{worker:boolean}>('update')
      if(result.worker){step='joined';busy=''}
      else await open('reopen')
    }catch(e){failure(e)}
  }
  async function keep(){
    if(!joining)return open('reopen')
    try{step=await send<boolean>('worker_state')?'joined':'worker';error=''}catch(e){failure(e)}
  }
  onMount(()=>{
    if(step==='worker'){
      send<boolean>('worker_state').then(running=>{if(running)step='joined'}).catch(failure)
    }
    return ()=>clearTimeout(timer)
  })
</script>

<div class="wrap welcome">
  <header class="flex items-center justify-between">
    <div class="flex items-center gap-2 brand"><span class="mark"><ArrowUp strokeWidth={3.4} size={21}/></span>GitterUp</div>
    <span class="connection flex items-center gap-2"><Monitor size={16}/>{step==='update'?`${device} update`:step==='joined'?`${device} worker`:`${device} setup`}</span>
  </header>
  <section class="hero">
    <div class="content">
      {#if step!=='welcome' && step!=='update'}
        <ol class="trail" aria-label="Setup progress">
          {#each stages as stageName,i}
            <li class={{done:i<index}} aria-current={i===index?'step':undefined}>{stageName}</li>
          {/each}
        </ol>
      {/if}
      <h1>{title}</h1>
      {#if verified && !isWindows && (step==='connect'||step==='enroll'||step==='worker'||step==='start')}
        <p class="hint">Sample build passed. Temporary computer removed.</p>
      {/if}
      {#if error}<p class="alert" role="alert"><CircleAlert size={18}/>{error}</p>{/if}
      {#if step==='update'}
        <p>The app you opened contains a different {joining?'worker':'manager'}. Update to use the version in this app. Your projects, history and paired computer stay in place.</p>
        <p class="hint">This restarts the background service only when checks and cleanup are finished. If the new service fails to start, GitterUp will try to restore the previous version.</p>
        <button disabled={!!busy} onclick={update}>Update this {device}</button>
        <button class="quiet" disabled={!!busy} onclick={keep}>Keep current version</button>
      {:else if step==='welcome'}
        {#if isWindows}
          <p>Pair this Windows PC with your GitterUp manager to run GitHub Actions Windows x64 jobs in disposable Hyper-V virtual machines.</p>
          <button disabled={!!busy} onclick={()=>{joining=true;inspect()}}>Set up Windows worker <ArrowUp size={19}/></button>
          <p class="hint">Closing this window hides GitterUp to the System Tray so the worker keeps running in the background.</p>
        {:else}
          {#if query.has('resume')}
            <p>Your GitHub setup is saved on this Mac. Continue where you left off.</p>
            <button disabled={!!busy} onclick={()=>managerSetup(true)}>Continue setup</button>
          {:else}
            <p>Start here to run checks and see results on this Mac. The app includes the dashboard. You don’t need Docker.</p>
          {/if}
          <button class={{quiet:query.has('resume')}} disabled={!!busy} onclick={()=>{joining=false;inspect()}}>Get started <ArrowUp size={19}/></button>
          {#if !query.has('resume')}
            <p class="hint">Already have a dashboard on another Mac or in Docker? Join it to run checks here.</p>
            <button class="quiet" disabled={!!busy} onclick={()=>{joining=true;inspect()}}>Join an existing installation</button>
            <button class="quiet" disabled={!!busy} onclick={()=>open('reopen')}>Already set up? Reconnect</button>
          {/if}
          <details>
            <summary>Advanced setup</summary>
            <p class="hint">Keep the dashboard here and run checks on another computer. This skips the Linux download. You’ll need to pair a computer after setup.</p>
            <button class="quiet" disabled={!!busy} onclick={()=>managerSetup()}>Manage other computers only</button>
          </details>
        {/if}
      {:else if step==='inspect' && elapsed!==null}
        <p class="waiting" role="status"><LoaderCircle class="motion-safe:animate-spin" size={18}/>{busy}…</p>
        <p class="hint">Time elapsed · {Math.floor(elapsed/60)}:{String(elapsed%60).padStart(2,'0')}</p>
        <p>Keep this window open. Setup can take several minutes. You won’t need a GitHub account for this test.</p>
      {:else if step==='inspect' && report}
        <p class="hint">{isWindows?'Verify Hyper-V, PowerShell 7, and your sealed Windows base image before pairing with your manager.':joining?'Join your existing dashboard. This Mac will run checks without a GitHub sign-in.':'Set up the dashboard and run checks on this Mac.'}</p>
        <div class="specs">
          <div><b>{report.system}</b> · {report.cores} cores</div>
          <div>{report.memory} GiB memory · {report.free} GiB free</div>
          {#if isWindows}
            <div>Hyper-V {report.virtualization?'ready':'missing'} · PowerShell 7 {report.pwsh?'ready':'missing'}</div>
            <div>Default Switch {report.defaultSwitch?'ready':'missing'} · Base VHDX &amp; credential {report.template?'ready':'missing'}</div>
          {:else}
            <div>Virtualization {report.virtualization?'available':'unavailable'}</div>
          {/if}
        </div>
        {#if report.cleanupPending}
          <p>Setup stopped before it could finish cleanup. Remove the temporary setup computer and check free space again? Your saved images stay in place. This won’t start a download.</p>
          {#if report.lima}
            <button disabled={!!busy} onclick={cleanupSetup}>Finish cleanup</button>
          {:else}
            <p>Restore Lima so GitterUp can remove the temporary computer.</p>
            <button disabled={!!busy} onclick={inspect}>Check again</button>
          {/if}
        {:else if report.issue}
          <p>{report.issue}</p>
          <button disabled={!!busy} onclick={inspect}>Check again</button>
          {#if !joining && !isWindows}
            <p class="hint">Have another computer for checks? You can keep just the dashboard here.</p>
            <button class="quiet" disabled={!!busy} onclick={()=>managerSetup()}>Manage other computers only</button>
          {/if}
        {:else}
          {#if isWindows}
            <p>This Windows PC passed all Hyper-V and base image checks and is ready to join your GitterUp manager.</p>
            <button disabled={!!busy} onclick={()=>prepare()}>Continue to pairing</button>
          {:else if offerRepair}
            <button disabled={!!busy} onclick={()=>prepare()}>Try again</button>
            <p>Still failing? Download a fresh copy of Linux. We’ll keep your saved image and switch only if the new copy passes.</p>
            {#if report.free>=24}
              <button class="quiet" disabled={!!busy} onclick={()=>prepare(true)}>Build a fresh image</button>
            {:else}
              <p class="hint">Free {24-report.free} more GiB to build a replacement.</p>
              <button class="quiet" disabled={!!busy} onclick={inspect}>Check again</button>
            {/if}
          {:else}
            <p>{report.template?'We’ll use a temporary copy of your saved Linux image.':(report.lima?'':'We’ll download and verify a private copy of Lima (50 MB) for GitterUp. ')+'We’ll download Ubuntu and the tools for GitHub checks. Allow 24 GiB of free space and several minutes.'}</p>
            <p class="hint">We’ll run a small sample program and remove the temporary computer. It uses 3 cores and 5 GiB of memory. Your personal folders stay outside.</p>
            <button disabled={!!busy} onclick={()=>prepare()}>{report.template?'Verify this Mac':'Prepare this Mac'}</button>
          {/if}
        {/if}
        {#if !report.cleanupPending}
          <button class="quiet" disabled={!!busy} onclick={()=>{joining=isWindows;error='';step='welcome'}}>Back to setup options</button>
        {/if}
      {:else if step==='enroll'}
        <p>In your GitterUp dashboard, choose <b>Add computer</b>, then <b>Create code</b>.</p>
        <div class="managers">
          <div class="managers-head">
            <b>Managers on your network</b>
            <button type="button" class="quiet" disabled={scanning||!!busy} onclick={scanManagers}>{scanning?'Scanning…':'Rescan'}</button>
          </div>
          {#if scanning && !discovered.length}
            <p class="hint">Scanning local network…</p>
          {:else if discovered.length}
            <div class="manager-list" role="radiogroup" aria-label="Select a manager">
              {#each discovered as item (item.address)}
                <label class={['manager-option',{selected:selectedManager===item.address&&!advanced}]}>
                  <input type="radio" name="manager" value={item.address} checked={selectedManager===item.address}
                    onchange={()=>{selectedManager=item.address;advanced=false}} />
                  <span><b>{item.name}</b><small>{item.address}</small></span>
                </label>
              {/each}
            </div>
          {:else}
            <p class="hint">No managers found yet. Open <b>Add computer → Create code</b> on your manager, then choose <b>Rescan</b>.</p>
          {/if}
        </div>
        <label>This {device}’s name<input bind:value={name} maxlength="48"/></label>
        <label>Pairing code<input inputmode="numeric" autocomplete="off" placeholder="0000 0000" maxlength="9" bind:value={code}/></label>
        <details bind:open={advanced}>
          <summary>Enter manager address manually</summary>
          <label>Address shown beside the code<input bind:value={address} autocomplete="off" placeholder="192.168.1.10:5784"/></label>
        </details>
        <button disabled={!!busy||!name.trim()||!/^\d{8}$/.test(code.replace(/\s/g,''))} onclick={enroll}>Connect</button>
      {:else if step==='approval'}
        <p>In your dashboard, check the name is <b>{name}</b>, then choose <b>Confirm computer</b>.</p>
        <button class="quiet" onclick={cancelPair}>Cancel pairing</button>
      {:else if step==='worker'}
        <p>{manager?'Paired with '+manager+'. ':''}This {device} can run checks for the paired manager in isolated {isWindows?'Windows Hyper-V':'Linux'} virtual machines. It doesn’t need a GitHub sign-in.</p>
        <button disabled={!!busy} onclick={startWorker}>{isWindows?'Start Windows worker':'Start worker at login'}</button>
      {:else if step==='joined'}
        <div role="status">
          {#if workerStatus?.activity}
            <div class="activity-card" aria-label="Current build">
              <div class="activity-head">
                <span class="activity-eyebrow">Current build</span>
                <span class="stage-pill">{workerStatus.activity.stage}</span>
              </div>
              <div class="activity-repo">{workerStatus.activity.project}</div>
              <div class="activity-title">{workerStatus.activity.title}</div>
              <div class="activity-time">Elapsed · {formatElapsed(workerStatus.activity.started_at, nowSec)}</div>
            </div>
          {/if}
          {#if isWindows}
            <div class="specs">
              <div><b>{hostName||name}</b> · Windows · X64</div>
              <div>Paired manager · <b>{workerStatus?.manager||manager||'Configured manager'}</b>{#if workerStatus?.address && workerStatus.address!==workerStatus.manager} ({workerStatus.address}){/if}</div>
              <div>Status · {workerStatus?.activity?`${workerStatus.activity.stage} (${formatElapsed(workerStatus.activity.started_at, nowSec)})`:workerStatus?.assigned?'Working on a build':workerStatus?.connected?'Connected (Idle)':workerStatus?.running?'Connecting…':'Stopped'}</div>
              <div>Base VHDX &amp; credential · {workerStatus?.baseReady===false?'Check C:\\GitterUp':'Ready'}</div>
            </div>
            {#if workerStatus?.running}
              <button class="quiet" disabled={!!busy||!!workerStatus?.assigned} onclick={stopWorker}>Stop worker</button>
            {:else}
              <button disabled={!!busy} onclick={startWorker}>Start worker</button>
            {/if}
            <p class="hint">Closing this window hides GitterUp to the System Tray so builds keep running in the background.</p>
          {:else if workerStatus?.connected}
            <p>This Mac is connected to {manager||'your manager'}. You can close this window.</p>
            {#if !workerStatus.assigned}
              <p class="hint">To run a check, allow this Mac for a trusted project in your dashboard and select it under <b>Run on</b>.</p>
            {/if}
          {:else if workerStatus?.running}
            <p>Check that the manager is running and reachable. This Mac will keep trying.</p>
            <p class="hint">Using an older worker? Check the connection in your dashboard.</p>
          {:else}
            <p>Checking this Mac again shortly. If it stays here, check Login Items in System Settings.</p>
          {/if}
          {#if workerStatus?.assigned}
            <p class="hint">A check or cleanup is in progress. Wait for it to finish before stopping or disconnecting.</p>
          {/if}
        </div>
      {:else if step==='connect'}
        <p>{registered?(owner?'Continue with the private GitHub App for '+owner+'.':'Continue with the private GitHub App you created.'):'Connect a personal account or an organization. You’ll choose which private projects to share in your browser.'}</p>
        {#if !registered}
          <div class="mode" role="group" aria-label="GitHub account">
            <button aria-pressed={!organization} onclick={()=>organization=false}>Personal</button>
            <button aria-pressed={organization} onclick={()=>organization=true}>Organization</button>
          </div>
          {#if organization}
            {#if ghOrgs.length}
              <label>Choose from your GitHub organizations
                <select value={ghOrgs.find(s=>s.toLowerCase()===org.trim().toLowerCase())||''}
                  onchange={e=>{if(e.currentTarget.value){org=e.currentTarget.value;error=''}}}>
                  <option value="">Select an organization…</option>
                  {#each ghOrgs as item}<option value={item}>{item}</option>{/each}
                </select>
              </label>
            {/if}
            <label>Organization name
              <input bind:value={org} list={ghOrgs.length?'welcome-gh-orgs':undefined}
                oninput={()=>error=''} placeholder="example" maxlength="39" autocomplete="off" />
            </label>
            {#if ghOrgs.length}
              <datalist id="welcome-gh-orgs">
                {#each ghOrgs as item}<option value={item}></option>{/each}
              </datalist>
            {/if}
          {/if}
        {/if}
        <p class="hint">GitHub groups temporary computer registration under repository administration. Choose only a trusted test project. The private key stays in Keychain.</p>
        <button disabled={!!busy||!registered&&organization&&!org.trim()} onclick={()=>connect()}>Open default browser <ArrowUpRight size={18}/></button>
        <button class="quiet" disabled={!!busy||!registered&&organization&&!org.trim()} onclick={()=>connect(true)}>Use another browser</button>
      {:else if step==='waiting'}
        {#if setupLink}<SetupLink url={setupLink}/>{/if}
        {#if registered && owner}<p>GitHub App saved for {owner}.</p>{/if}
        <p>Finish connecting GitHub in your browser. Return here after you’ve chosen a private project.</p>
        <p class="hint">The link expires in ten minutes. If your organization needs approval, you can finish later.</p>
        <button class="quiet" disabled={!!busy} onclick={retryConnection}>Try again</button>
      {:else if step==='start'}
        <p>GitterUp will start at login and keep checks running when you close the window. The dashboard stays on this Mac.</p>
        {#if managerOnly}
          <p class="hint">This Mac won’t run checks. Choose Add computer on the dashboard to connect a worker.</p>
        {:else}
          <p class="hint">Automatic checks start off. You choose when to run the first check.</p>
        {/if}
        <button disabled={!!busy} onclick={()=>open('start')}><Check size={20}/>Start at login and open</button>
      {/if}
      {#if step==='worker'||step==='joined'}
        {#if disconnecting}
          <p class="hint">First remove this computer on the manager. Disconnecting stops the worker and deletes this pairing. The {isWindows?'Windows base VHDX':'Linux image'} stays here.</p>
          <button class="quiet" disabled={!!busy||!!workerStatus?.assigned} onclick={forgetWorker}>Confirm disconnection</button>
          <button class="quiet" onclick={()=>disconnecting=false}>Stay connected</button>
        {:else}
          <button class="quiet" disabled={!!busy||!!workerStatus?.assigned} onclick={()=>disconnecting=true}>Disconnect this {device}</button>
        {/if}
      {/if}
      {#if busy && elapsed===null}<p class="waiting" role="status"><LoaderCircle class="motion-safe:animate-spin" size={18}/>{busy}…</p>{/if}
    </div>
    <div class="art"><Machine running={!!busy||step==='waiting'||step==='approval'||!!workerStatus?.assigned} passed={step==='start'||(step==='joined'&&!!workerStatus?.connected)}/></div>
  </section>
</div>

<style>
  .welcome .hero{min-height:530px}
  .hint{font-size:14px;margin-top:15px}
  .specs{padding:14px 18px;background:#edeee8;border-radius:14px;margin:18px 0;font-size:15px;line-height:1.8}
  .activity-card{padding:14px 18px;background:#fff6f2;border:1px solid #f4b79f;border-radius:14px;margin:16px 0}
  .activity-head{display:flex;align-items:center;justify-content:space-between;gap:10px;margin-bottom:6px}
  .activity-eyebrow{font-size:12px;font-weight:700;text-transform:uppercase;letter-spacing:.05em;color:#b24722}
  .stage-pill{font-size:12px;font-weight:700;padding:3px 9px;border-radius:999px;background:#fa5927;color:white}
  .activity-repo{font-size:14px;color:#4f5a53}
  .activity-title{font-size:17px;font-weight:700;color:#17211b;margin-top:2px}
  .activity-time{font-size:13px;color:#5c6862;margin-top:6px}
  .quiet{background:none;color:#375245;font-size:14px;padding:6px 0;box-shadow:none;text-decoration:underline}
  .waiting,.alert{display:flex;align-items:center;gap:9px;margin-top:16px;font-size:14px}
  summary{display:block;text-decoration:underline;padding:4px 0}
  label{display:block;margin:15px 0;font-size:14px;font-weight:700}
  input,select{display:block;padding:11px;border-radius:10px;border:1px solid #c8d3cb;width:100%;background:white;margin-top:4px;font-size:16px}
  .managers{margin:14px 0;padding:12px 14px;background:#edeee8;border-radius:12px}
  .managers-head{display:flex;align-items:center;justify-content:space-between;font-size:14px}
  .managers-head button{margin:0}
  .manager-list{display:grid;gap:8px;margin-top:10px}
  .manager-option{display:flex;align-items:center;gap:10px;margin:0;padding:10px 12px;border-radius:10px;border:1px solid #c8d3cb;background:white;cursor:pointer;font-weight:500}
  .manager-option.selected{border-color:#fa5927;background:#fff6f2}
  .manager-option input{width:auto;margin:0}
  .manager-option small{display:block;color:#5c6862;font-size:12px}
  @media(max-width:660px){.welcome .hero{min-height:0}.waiting,.alert{justify-content:center}}
</style>
