<script lang="ts">
  import {onMount} from 'svelte'
  import {invoke} from '@tauri-apps/api/core'
  import {ArrowUp, CircleAlert} from '@lucide/svelte'

  type Mode={worker:boolean;resume:boolean;snapshot?:string;archive?:string}
  let mode=$state<Mode|null>(null)
  let undo=$state(false)
  let archived=$state('')
  let backup=$state(true)
  let busy=$state(false)
  let error=$state('')
  async function send(action:string){
    if(busy)return
    busy=true
    error=''
    try{
      const result=await invoke<Mode>('manage_login',{action,worker:!!mode?.worker,reviewed:action==='archive'?mode?.snapshot:null})
      if(action==='inspect')mode=result
      if(action==='archive'&&result.archive)archived=result.archive
    }catch(e){error=String(e)}
    finally{busy=false}
  }
  onMount(()=>{send('inspect')})
</script>

<div class="wrap">
  <header class="flex items-center justify-between">
    <div class="flex items-center gap-2 brand"><span class="mark"><ArrowUp strokeWidth={3.4} size={21}/></span>GitterUp</div>
    <span class="connection">Start at Login</span>
  </header>
  <main>
    {#if archived}
      <h1>Setup archived</h1>
      <p>Open GitterUp again to start fresh. To remove the app, quit and move it to the Trash.</p>
      <p>Keep this folder private. It contains your previous setup and connection details.</p>
      <small>~/Library/Application Support/{archived}/profile</small>
    {:else if undo}
      <h1>Undo setup on this Mac?</h1>
      {#if mode?.worker}
        <p>Remove this computer from your manager first. To join again you’ll need a new pairing code.</p>
      {:else}
        <p>This dashboard, its projects, history and schedules will be archived. Other computers will need to pair with a new manager.</p>
        <p>GitHub access and workflow files stay in place. Review the GitHub App installation separately before revoking access.</p>
      {/if}
      <p>We’ll move your stopped setup to a private folder. Your build images and Keychain entries stay on this Mac. Next time you open GitterUp, setup starts from the beginning.</p>
    {:else if mode?.resume}
      <h1>Start GitterUp again?</h1>
      <p>{mode.worker?'This Mac will reconnect to its manager and can receive checks again.':'Your dashboard will reopen with the same projects and history. Queued and automatic checks can start again.'}</p>
      <p>The background service will start now and each time you sign in.</p>
    {:else if mode}
      <h1>Stop this {mode.worker?'worker':'manager'}?</h1>
      <p>{mode.worker?'This Mac will stop accepting checks. Your manager and other computers will keep running.':'This is your only manager. The dashboard will close and all connected computers will stop receiving new checks.'}</p>
      <p>GitterUp will quit and stop starting at login. Your settings, pairing and build images stay on this Mac. Reopen the app to start again or undo setup.</p>
      {#if !mode.worker}
        <label><input type="checkbox" bind:checked={backup} disabled={busy}/>Back up check history and scheduling settings</label>
        {#if backup}<small>Saved privately in a new history folder under ~/Library/Application Support/gitterup.</small>{/if}
      {/if}
    {/if}
    {#if error}<p class="alert" role="alert"><CircleAlert size={17}/>{error}</p>{/if}
    {#if busy}<p role="status">{mode?'Updating login settings…':'Checking this Mac…'}</p>{/if}
    <div class="actions">
      {#if archived}
        <button disabled={busy} onclick={()=>send('quit')}>Quit</button>
      {:else if undo}
        <button class="cancel" disabled={busy} onclick={()=>{undo=false;error=''}}>Go back</button>
        <button disabled={busy} onclick={()=>send('archive')}>Archive setup</button>
      {:else}
      {#if mode?.resume && mode.snapshot}
        <button class="cancel" disabled={busy} onclick={()=>{undo=true;error=''}}>Undo setup on this Mac…</button>
      {/if}
      <button class="cancel" disabled={busy} onclick={()=>send('cancel')}>{mode?.resume?'Stay stopped':mode?'Cancel':'Close'}</button>
      {#if mode}
        <button disabled={busy} onclick={()=>send(mode?.resume?'resume':backup&&!mode?.worker?'backup_stop':'stop')}>
          {mode.resume?'Start at login':backup&&!mode.worker?'Back up and stop':'Stop and quit'}
        </button>
      {/if}
      {/if}
    </div>
  </main>
</div>
<style>
  header{height:72px}
  main{padding:22px 0 30px}
  h1{font-size:clamp(28px,6vw,36px);letter-spacing:-.04em}
  p,label{margin-top:14px;font-size:16px;line-height:1.45}
  label,.alert{display:flex;gap:10px;align-items:center;font-weight:650}
  small{display:block;margin:5px 0 0 23px;overflow-wrap:anywhere;color:#53645b}
  .actions{display:flex;gap:14px;justify-content:flex-end;margin-top:22px;flex-wrap:wrap}
  button{font-size:16px;margin:0;padding:13px 20px}
  .cancel{background:#e4e9e4;box-shadow:none}
</style>
