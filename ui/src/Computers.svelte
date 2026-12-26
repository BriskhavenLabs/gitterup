<script lang="ts">
  import { Monitor, Plus, X } from '@lucide/svelte'
  type Invitation={id?:string;code?:string;address?:string;name?:string;remaining?:number;candidate?:string;failed?:number;message?:string;committing?:boolean}
  type Worker={id:string;name:string;online:boolean;capacity?:{cores:number;free_gib:number;busy:boolean}|null}
  let {project,allowWorker,ready,canWorker,container=false,pairing,worker,busy,token}:{
    project:string;allowWorker:(id:string)=>Promise<void>;ready:boolean;canWorker:boolean
    container?:boolean;pairing:Invitation;worker:Worker|null;busy:boolean;token:string
  }=$props()
  let expanded=$state(false)
  let pending=$state(false)
  let removing=$state(false)
  let error=$state('')
  let name=$state('Main manager')
  let networks=$state<string[]>([])
  let ip=$state('')
  const headers=$derived({'X-GitterUp':token,'Content-Type':'application/json'})
  async function show(){
    expanded=true;error='';removing=false
    if(worker||pairing.code)return
    try{
      const res=await fetch('/api/computers',{headers})
      if(!res.ok)throw Error('Reconnect to the manager.')
      networks=await res.json()
      ip=networks[0]||''
    }catch(e){error=String(e)}
  }
  async function allow(id:string){
    pending=true;error=''
    try{await allowWorker(id)}
    catch(e){error=(e as Error).message}
    finally{pending=false}
  }
  async function change(action:string){
    pending=true;error=''
    try{
      const res=await fetch('/api/computers',{method:'POST',headers,body:JSON.stringify({
        action, name:action==='confirm'?pairing.candidate:name.trim(),ip:ip||null,id:action==='confirm'?pairing.id:worker?.id
      })})
      if(!res.ok)throw Error(await res.text())
      if(action==='cancel'||action==='remove'){expanded=false;removing=false}
    }catch(e){error=(e as Error).message}finally{pending=false}
  }
  const remaining=$derived(pairing.remaining||0)
</script>
{#if !expanded}
  <button class="subtle" onclick={show}>
    {#if worker}<Monitor size={16}/>Manage computer{:else}<Plus size={16}/>{pairing.code?'Show pairing code':'Add computer'}{/if}
  </button>
{:else}
  <section aria-label="Computers">
    <button class="close subtle" aria-label="Close computer settings" onclick={()=>expanded=false}><X size={18}/></button>
    {#if error}<p role="alert">{error}</p>{/if}
    {#if worker}
      <h2>{worker.name}</h2>
      {#if !worker.online}
        <p>Offline. Open GitterUp on this computer to reconnect.</p>
      {:else if canWorker}
        <p role="status">Connected. Allowed to run checks for <b>{project}</b>.</p>
      {:else if !removing}
        <p>Connected. Allow this computer to read and run code from <b>{project}</b>?</p>
        <p>This won’t start a check or change access for other projects.</p>
        <button disabled={!ready||pending} onclick={()=>allow(worker!.id)}>Allow for this project</button>
      {/if}
      {#if worker.online && worker.capacity}
        <p>{worker.capacity.cores} cores · {worker.capacity.free_gib} GiB free · {worker.capacity.busy?'In use':worker.capacity.free_gib<15?'Needs more disk space':'One check at a time'}</p>
      {/if}
      {#if removing}
        <p>This removes access for {worker.name}. To connect it again you’ll need to pair it again. Its local files stay on that computer.</p>
        <button disabled={busy||pending} onclick={()=>change('remove')}>Confirm removal</button>
        <button class="subtle" onclick={()=>removing=false}>Keep computer</button>
      {:else}
        <button class="subtle" disabled={busy||pending} onclick={()=>removing=true}>Remove computer</button>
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
        {#if container}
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
