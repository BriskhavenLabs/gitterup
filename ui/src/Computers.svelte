<script lang="ts">
  import {diskAdvice} from './activity'
  import { Monitor, Plus, X } from '@lucide/svelte'
  type Invitation={discoverable?:boolean;id?:string;code?:string;address?:string;name?:string;remaining?:number;candidate?:string;failed?:number;message?:string;committing?:boolean}
  type Worker={id:string;name:string;online:boolean;capacity?:{os?:string;supported_os?:string[];arch?:string;cores:number;free_gib:number;busy:boolean}|null}
  let {automaticExtras,waitingExtras,manualAccess,additional=[],ubuntuWorker,project,allowWorker,ready,canWorker,container=false,pairing,worker:current,workers,occupied,busy:currentBusy,token}:{
    automaticExtras?:string[];waitingExtras?:string[]
    manualAccess:(id:string,allow:boolean)=>Promise<void>;additional?:string[]
    ubuntuWorker?:string|null;project:string;allowWorker:(id:string)=>Promise<void>;ready:boolean;canWorker:boolean
    workers?:Worker[];occupied?:Record<string,string>;container?:boolean;pairing:Invitation;worker:Worker|null;busy:boolean;token:string
  }=$props()
  let expanded=$state(false)
  let selection=$state('')
  let before=$state<string[]|null>(null)
  const all=$derived(workers??(current?[current]:[]))
  const worker=$derived(all.find(w=>w.id===selection)??current)
  const busy=$derived(worker?.id===current?.id?currentBusy:!!(worker&&occupied?.[worker.id]))
  const switching=$derived(canWorker&&current?.id!==worker?.id)
  $effect(()=>{
    if(before && !pairing.code){
      const added=all.find(w=>!before?.includes(w.id))
      if(added){selection=added.id;before=null}
    }
  })
  let pending=$state(false)
  let removalId=$state('')
  // The manager can confirm removal before the dashboard receives its next list.
  let removed=$state('')
  const updating=$derived(all.some(w=>w.id===removed))
  const removing=$derived(!!worker && removalId===worker.id)
  let error=$state('')
  let name=$state('Main manager')
  let networks=$state<string[]>([])
  let ip=$state('')
  const headers=$derived({'X-GitterUp':token,'Content-Type':'application/json'})
  async function download(){
    pending=true;error=''
    try{
      const response=await fetch('/api/ubuntu-worker',{headers})
      if(!response.ok)throw Error('Couldn’t download the installer. Reconnect to the manager and try again.')
      const link=document.createElement('a')
      link.href=URL.createObjectURL(await response.blob())
      link.download='gitterup-ubuntu-'+ubuntuWorker+'.tar.gz'
      link.click()
      setTimeout(()=>URL.revokeObjectURL(link.href),30000)
    }catch(e){error=(e as Error).message}
    finally{pending=false}
  }
  async function show(add=false){
    expanded=true;error='';removalId=''
    selection=''
    before=add?all.map(w=>w.id):null
    if((worker&&!add)||pairing.code)return
    try{
      const res=await fetch('/api/computers',{headers})
      if(!res.ok)throw Error('Reconnect to the manager.')
      networks=await res.json()
      ip=networks[0]||''
    }catch(e){error=String(e)}
  }
  async function allow(id:string,manual?:boolean){
    pending=true;error=''
    try{if(manual===undefined)await allowWorker(id);else await manualAccess(id,manual)}
    catch(e){error=(e as Error).message}
    finally{pending=false}
  }
  async function change(action:string){
    pending=true;error=''
    try{
      const res=await fetch('/api/computers',{method:'POST',headers,body:JSON.stringify({
        action, name:action==='confirm'?pairing.candidate:name.trim(),ip:ip||null,id:action==='confirm'?pairing.id:action==='remove'?removalId:worker?.id
      })})
      if(!res.ok)throw Error(await res.text())
      if(action==='remove')removed=removalId
      if(action==='cancel'||action==='remove'){expanded=false;removalId=''}
    }catch(e){error=(e as Error).message}finally{pending=false}
  }
  const remaining=$derived(pairing.remaining||0)
</script>
{#if !expanded}
  <button class="subtle" disabled={updating} onclick={()=>show()}>
    {#if worker}<Monitor size={16}/>Manage computer{:else}<Plus size={16}/>{pairing.code?'Show pairing code':'Add computer'}{/if}
  </button>
{:else}
  <section aria-label="Computers">
    <button class="close subtle" aria-label="Close computer settings" onclick={()=>expanded=false}><X size={18}/></button>
    {#if error}<p role="alert">{error}</p>{/if}
    {#if worker && !pairing.code && !before}
      {#if all.length>1}
        <label>Paired computer
          <select aria-label="Paired computer" value={worker.id} disabled={pending} onchange={event=>{selection=event.currentTarget.value;removalId='';error=''}}>
            {#each all as entry}<option value={entry.id}>{entry.name} · {entry.id.slice(0,8)}{entry.online?'':' · Offline'}</option>{/each}
          </select>
        </label>
      {/if}
      <h2>{worker.name}</h2>
      {#if switching && !removing}
        {#if additional.includes(worker.id)}
          {#if automaticExtras?.includes(worker.id)}
            <p>Allowed for one-time and automatic checks of <b>{project}</b>. Removing access turns off this project’s automatic checks.</p>
          {:else}
            <p>Allowed for one-time checks of <b>{project}</b>. Automatic checks keep their original computers.</p>
          {/if}
          {#if waitingExtras?.includes(worker.id)}<p>Removing access will cancel this project’s waiting check.</p>{/if}
          <button disabled={busy||pending||!ready} onclick={()=>allow(worker!.id,false)}>{automaticExtras?.includes(worker.id)?'Remove project access':'Remove one-time access'}</button>
        {:else if worker.online}
          <p>Let {worker.name} read and run code from <b>{project}</b> when you start or queue a one-time check. Keep {current?.name} for automatic checks.</p>
          <button disabled={!ready||pending} onclick={()=>allow(worker!.id,true)}>Allow one-time checks</button>
        {/if}
      {/if}
      {#if !worker.online}
        <p>Offline. Open GitterUp on this computer to reconnect.</p>
      {:else if canWorker && !switching}
        <p role="status">Connected. Allowed to run checks for <b>{project}</b>.</p>
      {:else if !removing}
        <p>Connected. Allow this computer to read and run code from <b>{project}</b>?</p>
        {#if switching}
          <p>Switching replaces {current?.name} for this project and clears extra worker permissions. Pending requests and automatic checks that need the previous computer will stop.</p>
        {:else}
          <p>This won’t start a check or change access for other projects.</p>
        {/if}
        <button disabled={!ready||pending} onclick={()=>allow(worker!.id)}>{switching?'Switch this project':'Allow for this project'}</button>
      {/if}
      {#if worker.online && worker.capacity}
        <p>{worker.capacity.cores} cores · {worker.capacity.free_gib} GiB free · {worker.capacity.busy?'In use':worker.capacity.free_gib<15?'Needs more disk space':worker.capacity.cores<4?'Needs four cores':'One check at a time'}</p>
        {#if diskAdvice(worker.capacity.free_gib)}<p>{diskAdvice(worker.capacity.free_gib)}</p>{/if}
      {/if}
      {#if removing}
        <p>This removes access for {worker.name} across all projects. To connect it again you’ll need to pair it again. Its local files stay on that computer.</p>
        <button disabled={busy||pending} onclick={()=>change('remove')}>Confirm removal</button>
        <button class="subtle" onclick={()=>removalId=''}>Keep computer</button>
      {:else}
        {#if container && all.length >= 4}
          <p>All four spaces are in use. Remove a computer to pair another.</p>
        {:else}
          <button class="subtle" disabled={pending} onclick={()=>show(true)}>Add another computer</button>
        {/if}
        <button class="subtle" disabled={busy||pending} onclick={()=>removalId=worker!.id}>Remove computer</button>
      {/if}
    {:else if pairing.code}
      {#if pairing.candidate}
        <h2>Connect {pairing.candidate}?</h2>
        <p>Confirm only if you entered the code on this computer. Choose which projects it can run after pairing.</p>
        <button disabled={pending||pairing.committing} onclick={()=>change('confirm')}>Confirm computer</button>
      {:else}
        <h2>Join {pairing.name}</h2>
        <p>Enter this code in the Mac app or the Linux installer. Keep it private.</p>
        <output>{pairing.code.slice(0,4)} {pairing.code.slice(4)}</output>
        <p>Expires in {Math.floor(remaining/60)}:{String(remaining%60).padStart(2,'0')}</p>
        {#if pairing.failed}<p>Unsuccessful attempts · {pairing.failed} of 5</p>{/if}
        {#if container || pairing.discoverable===false}
          {#if !container}<p role="status">Automatic discovery is unavailable. Use this address so the worker reaches the right manager.</p>{/if}
          <p>Choose Enter the manager address and enter <b>{pairing.address}</b> with the code.</p>
        {:else}
        <details><summary>Can’t find the manager?</summary><p>Enter <b>{pairing.address}</b> as the manager address on the worker. Both computers need access to the same network.</p></details>
        {/if}
      {/if}
      <button class="subtle" disabled={pending||pairing.committing} onclick={()=>change('cancel')}>Cancel pairing</button>
    {:else}
      <h2>Add a computer</h2>
      {#if pairing.message}<p role="alert">{pairing.message}</p>{/if}
      {#if container}
      <p>Prepare the worker using the Mac app or Linux installer. The next screen gives you an address and a five-minute code.</p>
      {:else}
      <p>On the worker, choose Join an existing installation on Mac or run the Linux installer. Finish preparation first. Give this Mac a name you’ll recognize. We’ll make it discoverable on your private network for five minutes.</p>
      {/if}
      <label>{container?"Manager name":"This Mac’s name"}<input maxlength="48" bind:value={name}/></label>
      {#if networks.length>1}
        <details><summary>Choose a different network</summary>
          <select aria-label="Private network" bind:value={ip}>{#each networks as address}<option value={address}>{address}</option>{/each}</select>
        </details>
      {/if}
      <button disabled={pending||!name.trim()} onclick={()=>change('invite')}>Create code</button>
    {/if}
    {#if ubuntuWorker && !pairing.code && !removing}
      <details>
        <summary>Set up an Ubuntu worker</summary>
        {#if ubuntuWorker==='universal'}
          <p>One installer for Ubuntu 24.04. It detects ARM64 or x64 automatically. Support for x64 is experimental.</p>
          <button class="subtle" disabled={pending} onclick={download}>Download Ubuntu installer</button>
        {:else}
          <p>For Ubuntu 24.04 on {ubuntuWorker} only. On the worker, run <code>uname -m</code> to check. It should say <code>{ubuntuWorker==='ARM64'?'aarch64':'x86_64'}</code>.</p>
          <button class="subtle" disabled={pending} onclick={download}>Download Ubuntu installer · {ubuntuWorker}</button>
        {/if}
        <p>Copy the archive to the worker, extract it and open a terminal in <code>gitterup-worker</code>. Run <code>./install-worker.sh --check</code> to check the computer without making changes. To install, run <code>./install-worker.sh</code> as your regular user. For an existing worker, pause it first and use <code>./install-worker.sh --update</code>.</p>
        <p>For a new worker, wait for “Build computer verified” before creating a code here.</p>
      </details>
    {/if}
  </section>
{/if}
<style>
  section{margin-top:14px;background:#fff;border:1px solid #dae1d9;border-radius:18px;padding:22px;overflow-wrap:anywhere}
  .subtle{box-shadow:none;background:none;padding:5px 0;font-size:14px;color:#385449;margin:12px 0 0 auto;width:fit-content}
  .close{float:right;margin:0;padding:4px}
  section button{font-size:15px;margin:15px 0 0}
  p,label,details{display:block;font-size:15px;margin:12px 0;color:#4a5c53}
  input,select{display:block;padding:9px;border:1px solid #b5bfb8;border-radius:9px;width:min(100%,320px);margin-top:6px}
  output{font-size:clamp(24px,6vw,38px);font-weight:800;letter-spacing:.11em;font-variant-numeric:tabular-nums}
  summary{display:block;padding:3px 0;text-decoration:underline}
</style>
