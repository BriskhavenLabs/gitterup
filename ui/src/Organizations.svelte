<script lang="ts">
  import SetupLink from './SetupLink.svelte'
  import {ArrowUpRight, Plus, X} from '@lucide/svelte'

  let {projects, desktop, online, connect, choose, compose, suggest}:{
    compose:boolean
    projects:string[]
    desktop:boolean
    online:boolean
    connect:(org:string,linkOnly:boolean)=>Promise<{url?:string;opened?:boolean}>
    choose:(project:string)=>void
    suggest?:()=>Promise<string[]>
  }=$props()
  let expanded=$state(false)
  let org=$state('')
  let waiting=$state('')
  let link=$state('')
  let busy=$state(false)
  let copied=$state(false)
  let suggestions=$state<string[]>([])
  let loadedSuggestions=$state(false)
  const connectedOwners=$derived(new Set(projects.map(p=>p.split('/')[0].toLowerCase())))
  const availableSuggestions=$derived(suggestions.filter(name=>!connectedOwners.has(name.toLowerCase())))
  const command=$derived('sh compose-app.sh '+waiting)
  async function loadSuggestions(){
    if(loadedSuggestions || !suggest || compose)return
    loadedSuggestions=true
    try{suggestions=await suggest()}catch{suggestions=[]}
  }
  async function copyCommand(){
    try{
      await navigator.clipboard.writeText(command)
      copied=true
      error=''
    }catch{
      error='Select the command above and copy it manually.'
    }
  }
  let error=$state('')
  const added=$derived(waiting ? projects.find(name=>name.split('/')[0].toLowerCase()===waiting.toLowerCase()) : undefined)

  async function start(linkOnly=false){
    const name=org.trim()
    if(!/^[a-z0-9](?:[a-z0-9-]{0,37}[a-z0-9])?$/i.test(name)){
      error='Use the organization name only, without a link.'
      return
    }
    if(compose){
      error=''
      copied=false
      if(projects.some(project=>project.split('/')[0].toLowerCase()===name.toLowerCase())){
        error='Already connected. Use Find projects under Manage projects.'
        return
      }
      waiting=name
      return
    }
    busy=true;error='';link=''
    try{
      const result=await connect(name,linkOnly)
      waiting=name
      link=result.url||''
    }catch(e){error=(e as Error).message}finally{busy=false}
  }
</script>

<section aria-label="Organizations">
  {#if !expanded}
    <button class="add" onclick={()=>{expanded=true;loadSuggestions()}}><Plus size={16}/>Add organization</button>
  {:else}
    <div class="panel">
      <div class="top">
        <b>{added?'Organization connected':'Add a GitHub organization'}</b>
        <button class="close" aria-label="Close organization setup" onclick={()=>expanded=false}><X size={18}/></button>
      </div>
      {#if added}
        <p>Your projects are ready and added to the automatic queue.{#if compose} Choose a project and allow a computer before running checks.{/if}</p>
        <button onclick={()=>choose(added!)}>View {added}</button>
      {:else}
        <p>Choose trusted private projects to share with this manager. Everyone using this dashboard can manage access and run checks.</p>
        {#if availableSuggestions.length}
          <label class="picker">Choose from your GitHub organizations
            <select value={availableSuggestions.find(s=>s.toLowerCase()===org.trim().toLowerCase())||''} disabled={busy}
              onchange={e=>{if(e.currentTarget.value){org=e.currentTarget.value;waiting='';error='';copied=false;link=''}}}>
              <option value="">Select an organization…</option>
              {#each availableSuggestions as name}<option value={name}>{name}</option>{/each}
            </select>
          </label>
        {/if}
        <form onsubmit={e=>{e.preventDefault();start()}}>
          <label>Organization name
            <input bind:value={org} list={availableSuggestions.length?'org-suggestions':undefined}
              oninput={()=>{waiting='';error='';copied=false;link=''}} disabled={busy} placeholder="example" maxlength="39" autocomplete="off" />
          </label>
          {#if availableSuggestions.length}
            <datalist id="org-suggestions">
              {#each availableSuggestions as name}<option value={name}></option>{/each}
            </datalist>
          {/if}
          <button disabled={busy||!online||!org.trim()}>{compose?'Show setup command':desktop?'Open default browser':'Prepare private link'}</button>
          {#if desktop&&!compose}
            <button type="button" disabled={busy||!online||!org.trim()} onclick={()=>start(true)}>Use another browser</button>
          {/if}
        </form>
        {#if compose && waiting}
          <p>On the computer running Docker, open a terminal in your GitterUp folder. Run this command and open the private link it prints within ten minutes. Current builds can continue.</p>
          <code>{command}</code>
          <button onclick={copyCommand}>{copied?'Copied':'Copy command'}</button>
          <p>After setup, your projects will appear here.</p>
        {:else if link && desktop}
          {#key link}<SetupLink url={link}/>{/key}
        {:else if link}
          <a href={link} target="_blank" rel="noopener noreferrer">Continue setup for {waiting} <ArrowUpRight size={16}/></a>
        {/if}
        {#if error}<p role="alert">{error}</p>
        {:else if waiting && !compose}<p>Finish setup on this computer within ten minutes. Your projects will appear here.</p>{/if}
      {/if}
    </div>
  {/if}
</section>
<style>
  section{margin:12px 0;font-size:14px}
  .panel{background:white;border:1px solid #dedfd9;border-radius:16px;padding:18px;overflow-wrap:anywhere}
  .top,form{display:flex;align-items:center;gap:12px;justify-content:space-between}
  form{align-items:end;flex-wrap:wrap;margin:12px 0 0}
  label{flex:1;min-width:min(100%,210px);font-weight:700}
  .picker{display:block;margin-top:14px}
  input,select{display:block;border:1px solid #bec9c1;border-radius:8px;padding:9px 12px;width:100%;margin-top:6px;background:white}
  p,a{margin-top:10px;line-height:1.55}
  button{font-size:14px;padding:10px 14px;margin:0;box-shadow:none;border-radius:10px;overflow-wrap:anywhere}
  .add,.close{background:transparent;color:#365646;width:auto;padding:5px 0;flex:none}
  .add:hover,.close:hover{color:#14241b;text-decoration:underline}
  code{display:block;background:#f2f5f1;padding:12px;border-radius:8px;user-select:all;margin:10px 0}
  [role=alert]{color:#a2360b}
</style>
