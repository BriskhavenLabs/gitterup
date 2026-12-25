<script lang="ts">
  import {ArrowUpRight, Plus, X} from '@lucide/svelte'

  let {projects, desktop, online, connect, choose}:{
    projects:string[]
    desktop:boolean
    online:boolean
    connect:(org:string)=>Promise<{url?:string;opened?:boolean}>
    choose:(project:string)=>void
  }=$props()
  let expanded=$state(false)
  let org=$state('')
  let waiting=$state('')
  let link=$state('')
  let busy=$state(false)
  let error=$state('')
  const added=$derived(waiting ? projects.find(name=>name.split('/')[0].toLowerCase()===waiting.toLowerCase()) : undefined)

  async function start(){
    const name=org.trim()
    if(!/^[a-z0-9](?:[a-z0-9-]{0,37}[a-z0-9])?$/i.test(name)){
      error='Use the organization name only, without a link.'
      return
    }
    busy=true;error='';link=''
    try{
      const result=await connect(name)
      waiting=name
      link=result.url||''
    }catch(e){error=(e as Error).message}finally{busy=false}
  }
</script>

<section aria-label="Organizations">
  {#if !expanded}
    <button class="add" onclick={()=>expanded=true}><Plus size={16}/>Add organization</button>
  {:else}
    <div class="panel">
      <div class="top">
        <b>{added?'Organization connected':'Add a GitHub organization'}</b>
        <button class="close" aria-label="Close organization setup" onclick={()=>expanded=false}><X size={18}/></button>
      </div>
      {#if added}
        <p>Your projects are ready. Automatic checks start off.</p>
        <button onclick={()=>choose(added!)}>View {added}</button>
      {:else}
        <p>Choose trusted private projects to share with this manager. Everyone using this dashboard can run checks for them on the connected computers.</p>
        <form onsubmit={e=>{e.preventDefault();start()}}>
          <label>Organization name<input bind:value={org} disabled={busy} placeholder="example" maxlength="39" autocomplete="off" /></label>
          <button disabled={busy||!online||!org.trim()}>{desktop?'Open default browser':'Prepare private link'}</button>
        </form>
        {#if link}
          <a href={link} target="_blank" rel="noopener noreferrer">Continue setup for {waiting} <ArrowUpRight size={16}/></a>
        {/if}
        {#if error}<p role="alert">{error}</p>
        {:else if waiting}<p>Finish setup on this computer within ten minutes. Your projects will appear here.</p>{/if}
      {/if}
    </div>
  {/if}
</section>
<style>
  section{margin:12px 0;font-size:14px}
  .panel{background:white;border:1px solid #dedfd9;border-radius:16px;padding:18px;overflow-wrap:anywhere}
  .top,form{display:flex;align-items:center;gap:12px;justify-content:space-between}
  form{align-items:end;flex-wrap:wrap;margin:16px 0 0}
  label{flex:1;min-width:min(100%,210px);font-weight:700}
  input{display:block;border:1px solid #bec9c1;border-radius:8px;padding:9px 12px;width:100%;margin-top:6px}
  p,a{margin-top:10px;line-height:1.55}
  button{font-size:14px;padding:10px 14px;margin:0;box-shadow:none;border-radius:10px;overflow-wrap:anywhere}
  .add,.close{background:transparent;color:#365646;width:auto;padding:5px 0;flex:none}
  .add:hover,.close:hover{color:#14241b;text-decoration:underline}
  [role=alert]{color:#a2360b}
</style>
