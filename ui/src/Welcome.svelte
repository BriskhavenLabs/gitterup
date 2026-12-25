<script lang="ts">
  import {onMount} from 'svelte'
  import {invoke} from '@tauri-apps/api/core'
  import {ArrowUp, ArrowUpRight, Check, LoaderCircle, CircleAlert, Monitor} from '@lucide/svelte'
  import Machine from './Machine.svelte'

  type Report={system:string;cores:number;memory:number;free:number;virtualization:boolean;lima:boolean;template:boolean;issue:string|null}
  type Step='welcome'|'inspect'|'connect'|'waiting'|'start'
  let step=$state<Step>('welcome')
  let report=$state<Report|null>(null)
  let org=$state('')
  let organization=$state(false)
  let registered=$state(false)
  let busy=$state('')
  let error=$state('')
  let timer:number
  const stages=['This Mac','GitHub','Finish']
  const index=$derived(step==='start'?2:step==='connect'||step==='waiting'?1:0)
  const title=$derived(step==='welcome'?'Welcome to GitterUp':step==='inspect'?report?.issue?'One thing to fix':'Prepare this Mac':step==='connect'?'Connect GitHub':step==='waiting'?'Choose your project':'Ready to open')
  const send=<T,>(action:string,org:string|null=null)=>invoke<T>('first_run',{action,org})
  function failure(e:unknown){error=String(e);busy=''}
  async function inspect(){
    busy='Checking this Mac';error=''
    try{report=await send<Report>('inspect');step='inspect';busy=''}catch(e){failure(e)}
  }
  async function prepare(){
    busy=report?.template?'Testing a temporary computer':'Downloading and testing Linux';error=''
    try{
      const result=await send<{connected:boolean;registered:boolean}>('prepare')
      registered=result.registered
      step=result.connected?'start':'connect';busy=''
    }catch(e){failure(e)}
  }
  async function poll(){
    try{
      const result=await send<{connected:boolean;running:boolean}>('connected')
      if(result.connected){step='start';return}
      if(!result.running){step='connect';error='The connection closed. Start again to continue.';return}
      timer=window.setTimeout(poll,1500)
    }catch(e){step='connect';failure(e)}
  }
  async function connect(){
    busy='Opening your default browser';error=''
    try{
      await send('connect',organization&&!registered?org.trim():null)
      step='waiting';busy='';timer=window.setTimeout(poll,1000)
    }catch(e){failure(e)}
  }
  async function open(action:string){
    busy='Opening GitterUp';error=''
    try{await send(action)}catch(e){failure(e)}
  }
  onMount(()=>()=>clearTimeout(timer))
</script>

<div class="wrap welcome">
  <header class="flex items-center justify-between">
    <div class="flex items-center gap-2 brand"><span class="mark"><ArrowUp strokeWidth={3.4} size={21}/></span>GitterUp</div>
    <span class="connection flex items-center gap-2"><Monitor size={16}/>Mac setup</span>
  </header>
  <section class="hero">
    <div class="content">
      {#if step!=='welcome'}
        <ol class="trail" aria-label="Setup progress">
          {#each stages as name,i}
            <li class={{done:i<index}} aria-current={i===index?'step':undefined}>{name}</li>
          {/each}
        </ol>
      {/if}
      <h1>{title}</h1>
      {#if error}<p class="alert" role="alert"><CircleAlert size={18}/>{error}</p>{/if}
      {#if step==='welcome'}
        <p>Run checks on your own Mac. Each check gets a clean Linux computer that disappears when the work is done.</p>
        <button disabled={!!busy} onclick={inspect}>Get started <ArrowUp size={19}/></button>
        <p class="hint">First we’ll check your Mac. Nothing downloads yet.</p>
        <button class="quiet" disabled={!!busy} onclick={()=>open('reopen')}>Already set up? Reconnect</button>
      {:else if step==='inspect' && report}
        <div class="specs">
          <div><b>{report.system}</b> · {report.cores} cores</div>
          <div>{report.memory} GiB memory · {report.free} GiB free</div>
          <div>Virtualization {report.virtualization?'available':'unavailable'}</div>
        </div>
        {#if report.issue}
          <p>{report.issue}</p>
          <button disabled={!!busy} onclick={inspect}>Check again</button>
        {:else}
          <p>{report.template?'We’ll test your existing Linux image and remove the temporary copy.':(report.lima?'':'We’ll install Lima using Homebrew. ')+'We’ll download Ubuntu and the tools for GitHub checks. Allow 24 GiB of free space and several minutes.'}</p>
          <p class="hint">Each check can use 3 cores and 5 GiB of memory. Your personal folders stay outside the temporary computer.</p>
          <button disabled={!!busy} onclick={prepare}>{report.template?'Verify this Mac':'Prepare this Mac'}</button>
        {/if}
      {:else if step==='connect'}
        <p>{registered?'Continue with the private GitHub App you created.':'Connect a personal account or an organization. You’ll choose which private projects to share in your browser.'}</p>
        {#if !registered}
          <div class="mode" role="group" aria-label="GitHub account">
            <button aria-pressed={!organization} onclick={()=>organization=false}>Personal</button>
            <button aria-pressed={organization} onclick={()=>organization=true}>Organization</button>
          </div>
          {#if organization}
            <label>Organization name<input bind:value={org} placeholder="example" maxlength="39" /></label>
          {/if}
        {/if}
        <p class="hint">GitHub groups temporary computer registration under repository administration. Choose only a trusted test project. The private key stays in Keychain.</p>
        <button disabled={!!busy||organization&&!org.trim()} onclick={connect}>Open default browser <ArrowUpRight size={18}/></button>
      {:else if step==='waiting'}
        <p>Finish connecting GitHub in your browser. Return here after you’ve chosen a private project.</p>
        <p class="hint">The link expires in ten minutes. If your organization needs approval, you can finish later.</p>
        <button class="quiet" onclick={()=>{clearTimeout(timer);step='connect'}}>Try again</button>
      {:else if step==='start'}
        <p>GitterUp will start at login and keep checks running when you close the window. The dashboard stays on this Mac.</p>
        <p class="hint">Automatic checks start off. You choose when to run the first check.</p>
        <button disabled={!!busy} onclick={()=>open('start')}><Check size={20}/>Start at login and open</button>
      {/if}
      {#if busy}<p class="waiting" role="status"><LoaderCircle class="motion-safe:animate-spin" size={18}/>{busy}…</p>{/if}
    </div>
    <div class="art"><Machine running={!!busy||step==='waiting'} passed={step==='start'}/></div>
  </section>
</div>

<style>
  .welcome .hero{min-height:530px}
  .hint{font-size:14px;margin-top:15px}
  .specs{padding:14px 18px;background:#edeee8;border-radius:14px;margin:18px 0;font-size:15px;line-height:1.8}
  .quiet{background:none;color:#375245;font-size:14px;padding:6px 0;box-shadow:none;text-decoration:underline}
  .waiting,.alert{display:flex;align-items:center;gap:9px;margin-top:16px;font-size:14px}
  label{display:block;margin:15px 0;font-size:14px;font-weight:700}
  input{display:block;padding:11px;border-radius:10px;border:1px solid #c8d3cb;width:100%;background:white;margin-top:4px;font-size:16px}
  @media(max-width:660px){.welcome .hero{min-height:0}.waiting,.alert{justify-content:center}}
</style>
