<script lang="ts">
  import { Settings2, X } from '@lucide/svelte'
  import ProjectSetup from './ProjectSetup.svelte'
  type Choice={name:string;id:string}
  type Candidate=Choice & {source:string}
  type Review=import('svelte').ComponentProps<typeof ProjectSetup>['info']
  let {project,connected,disabled,online,canAdd,verify,warning,setEnabled,list,connect,choose,worker,managerOnly,canLocal,canWorker,saveComputers}:{
    project:string;disabled:boolean;online:boolean;canAdd:boolean
    worker?:{id:string;name:string}|null;managerOnly:boolean;canLocal:boolean;canWorker:boolean
    verify:()=>Promise<void>
    warning?:string
    saveComputers:(previous:{local:boolean;worker:string|null},local:boolean,worker:string|null)=>Promise<void>
    setEnabled:(enable:boolean)=>Promise<void>
    connected:string[]
    list:(source:string)=>Promise<Choice[]>
    connect:(item:Candidate)=>Promise<Review>
    choose:(name:string)=>void
  }=$props()
  let expanded=$state(false)
  let verified=$state('')
  let checking=$state(false)
  let problem=$state('')
  async function checkAccess(){
    if(!online||checking||busy)return
    checking=true;verified='';problem='';busy=true
    const name=project
    try{await verify();verified=name}
    catch(e){problem=(e as Error).message}
    finally{checking=false;busy=false}
  }
  let local=$state(false)
  let paired=$state('')
  let editingId=$state('')
  let previous=$state<{local:boolean;worker:string|null}>({local:false,worker:null})
  let changed=$derived(local!==previous.local || (paired||null)!==previous.worker)
  function open(){
    local=canLocal
    editingId=worker?.id??''
    paired=canWorker?editingId:''
    previous={local,worker:paired||null}
    expanded=true
  }
  let busy=$state(false)
  let error=$state('')
  let projects=$state<Candidate[]|null>(null)
  let selected=$state('')
  let review=$state<Review|null>(null)
  let choice=$derived(projects?.find(p=>p.name===selected))
  let search=$state('')
  let visible=$derived(projects?.filter(item=>item.name.toLowerCase().includes(search.trim().toLowerCase())))
  function close(){
    verified='';problem='';expanded=false;projects=null;review=null;selected='';error=''
  }
  async function run(task:()=>Promise<void>){
    if(!online||busy)return
    busy=true;error=''
    try{await task()}catch(e){error=(e as Error).message}finally{busy=false}
  }
  function discover(){
    review=null;selected='';projects=null
    search=''
    return run(async()=>{
      // Each account needs one connected project to identify its GitHub installation.
      const accounts=new Map<string,string>()
      for(const source of [project,...connected]){
        const owner=source.split('/')[0].toLowerCase()
        if(!accounts.has(owner))accounts.set(owner,source)
      }
      const pending=accounts.entries()
      const found:Candidate[]=[]
      const unavailable:string[]=[]
      async function loadAccounts(){
        for(const [owner,source] of pending){
          try{
            const items=await list(source)
            if(!items.every(item=>item.name.toLowerCase().startsWith(owner+'/') &&
              typeof item.id==='string' && /^\d+$/.test(item.id)))throw Error('Unexpected project list')
            for(const {name,id} of items)found.push({name,id,source})
          }catch{
            unavailable.push(owner)
          }
        }
      }
      await Promise.all(Array.from({length:Math.min(3,accounts.size)},loadAccounts))
      if(unavailable.length)error='Could not load '+unavailable.sort().join(', ')+'. Check GitHub access and refresh projects.'
      projects=found.sort((a,b)=>a.name.localeCompare(b.name,'en',{sensitivity:'base'}))
    })
  }
  function add(){
    const item=choice
    if(!item)return
    return run(async()=>{
      const result=await connect(item)
      if(result.state==='ready')choose(item.name)
      else review=result
    })
  }
</script>

{#if !expanded}
  <button class="link" onclick={open}><Settings2 size={16}/>Manage projects</button>
{:else}
  <section aria-label="Manage projects">
    <div class="top">
      <b>{project}</b>
      <button class="link" aria-label="Close project settings" disabled={busy} onclick={close}><X size={18}/></button>
    </div>
    <b>GitHub access</b>
    <p>Check whether GitterUp can read this project and its runner list. This starts no builds and changes no permissions.</p>
    <button disabled={busy||checking||!online} onclick={checkAccess}>{checking?'Checking access…':'Check GitHub access'}</button>
    {#if !checking}
      {#if problem||warning}<p role="alert">{problem||warning}</p>
      {:else if verified===project}<p role="status">GitterUp can read this project and its runner list.</p>{/if}
    {/if}
    <hr/>
    <p>{disabled?'Allow new checks on the selected computers. Automatic checks will stay off.':'Turning checks off stops new requests and automatic checks for this project on every computer. Waiting requests are cancelled. Running checks can finish. Your history and GitHub permissions stay the same.'}</p>
    <button disabled={!online||busy} onclick={()=>run(async()=>{await setEnabled(disabled);close()})}>{disabled?'Allow checks':'Turn off project checks'}</button>
    <hr/>
    <fieldset>
      <legend>Allowed computers</legend>
      <p>These computers can read and run code from {project}.</p>
      {#if (worker?.id??'')!==editingId || previous.local!==canLocal || !!previous.worker!==canWorker}
        <p role="alert">Computer settings changed. Reopen settings to review it.</p>
      {:else}
        {#if !managerOnly}<label><input type="checkbox" bind:checked={local} disabled={busy}/> This computer</label>{/if}
        {#if worker}
          <label><input type="checkbox" checked={!!paired} disabled={busy}
            onchange={event=>paired=event.currentTarget.checked?editingId:''}/> {worker.name}</label>
        {:else}
          <p>Pair another computer to allow it here.</p>
        {/if}
        {#if changed}
          {#if !local&&!paired}<p>No new checks can run until you allow a computer.</p>{/if}
          {#if (!local&&canLocal)||(!paired&&canWorker)}
            <p>Removing a computer cancels queued requests and turns off automatic checks that use it. Removing the primary worker also clears access for extra workers.</p>
          {/if}
          <button disabled={!online||busy} onclick={()=>run(async()=>{await saveComputers(previous,local,paired||null);close()})}>Save computers</button>
        {/if}
      {/if}
    </fieldset>
    {#if canAdd}
      <hr/>
      <b>Add a project</b>
      <p>Find private projects across connected GitHub accounts. Only the project you choose will be added.</p>
      <button disabled={!online||busy} onclick={discover}>{projects?'Refresh projects':'Find projects'}</button>
      {#if projects?.length}
        <label>Search by account or project
          <input type="search" bind:value={search} disabled={busy} oninput={()=>{selected='';review=null}}/>
        </label>
        {#if visible?.length}
        <label>New project
          <select disabled={busy} bind:value={selected} onchange={()=>review=null}>
            <option value="">Choose a project</option>
            {#each visible as item}<option value={item.name}>{item.name}</option>{/each}
          </select>
        </label>
        {:else}
          <p>No matching projects. Try a shorter name.</p>
        {/if}
        {#if choice}
          <p>Everyone using this dashboard can run checks for <b>{choice.name}</b>. Only add code you trust. Automatic checks start off.</p>
          {#if review}
            <ProjectSetup info={review} project={choice.name} retry={add} online={online&&!busy} machine/>
          {:else}
            <button disabled={busy||!online} onclick={add}>Connect project</button>
          {/if}
        {/if}
      {:else if projects&&!error}
        <p>No more private projects found. To add one, share it with your GitHub App and refresh this list.</p>
      {/if}
    {/if}
    {#if busy&&!checking}<p role="status">Working…</p>{/if}
    {#if error}<p role="alert">{error}</p>{/if}
  </section>
{/if}
<style>
  fieldset{min-width:0;border:0;padding:0;margin:0}
  legend{font-weight:700}
  fieldset label{padding:5px 0;cursor:pointer}
  section{margin:14px 0;padding:18px;border:1px solid #d6e2db;border-radius:16px;background:white;overflow-wrap:anywhere;font-size:14px}
  .top{display:flex;justify-content:space-between;align-items:center;gap:8px}
  button{display:inline-flex;align-items:center;gap:6px;font-size:14px;padding:10px 14px;margin:0;border-radius:10px;box-shadow:none}
  .link{background:transparent;color:#365646;padding:5px 0}
  .link:hover{background:transparent;color:#14241b;text-decoration:underline}
  p{margin:9px 0;max-width:65ch;line-height:1.55}
  hr{margin:16px 0;border-color:#d6e2db}
  label,select{display:block;margin-top:10px}
  input[type=search],select{box-sizing:border-box;width:100%;max-width:100%;padding:10px;border:1px solid #bec9c1;border-radius:9px}
  [role=alert]{color:#a2360b}
</style>
