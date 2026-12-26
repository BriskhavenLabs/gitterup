<script lang="ts">
  import {diskAdvice} from './activity'
  import {Layers,LoaderCircle} from '@lucide/svelte'
  type Info={pending:boolean;changing:boolean;current:string;previous:string|null;verified:number|null;previousVerified:number|null}
  type Review={action:'update'|'rollback'|'cleanup';info:Info}
  let {image,online,change,free}:{
    free?:number
    image:{info?:Info;task?:{busy:boolean;error:string|null};error?:string}
    online:boolean
    change:(review:Review)=>Promise<void>
  }=$props()
  let open=$state(false)
  let review=$state<Review|null>(null)
  let pending=$state(false)
  let message=$state('')
  function label(time:number|null){
    return time?'Verified '+new Date(time*1000).toLocaleString():'Original installation'
  }
  let changing=$derived(image.task?.busy || image.info?.changing)
  function short(action:Review['action']){
    return action!=='cleanup' && free!==undefined && free<(action==='update'?24:15)
  }
  async function apply(){
    if(!review||pending||!online||changing||short(review.action))return
    message='';pending=true
    try{await change(review);review=null}
    catch(e){message=(e as Error).message}
    finally{pending=false}
  }
</script>

<button class="link" aria-expanded={open} onclick={()=>{open=!open;review=null;message=''}}>
  <Layers size={16}/>Build image on this Mac
  {#if changing}<LoaderCircle class="motion-safe:animate-spin" size={15}/>{/if}
</button>
{#if open}
  <section aria-label="Build image">
    <b>Temporary computers for every project on this Mac</b>
    {#if image.info}
      <p>The build image is the starting point for each check. Running checks keep their own copy.</p>
      <p role="status">{label(image.info.verified)}</p>
      {#if free!==undefined&&!changing&&!image.info.pending}
        <p role="status">{free} GiB free. {diskAdvice(free)}</p>
      {/if}
      {#if changing}
        <p role="status">Checking temporary files and machines. This can take several minutes. You can close this window.</p>
      {:else if image.info.pending}
        <p>An image change was interrupted. Remove its temporary files and machines? Your saved images will stay available.</p>
        <button disabled={!online||pending} onclick={()=>{review={action:'cleanup',info:image.info!};void apply()}}>Finish cleanup</button>
      {:else if review}
        {#if review.action==='update'}
          <p>Download and test a fresh Ubuntu image? This needs 24 GiB of free space. Older images stay on disk.</p>
        {:else}
          <p>Test and switch back to the previous image? The current image will stay available.</p>
          <p>{label(review.info.previousVerified)}</p>
        {/if}
        <p>Waiting and future checks will use the selected image once it passes.</p>
        <div>
          <button disabled={!online||pending||short(review.action)} onclick={apply}>{review.action==='update'?'Download and test':'Test and switch back'}</button>
          <button class="quiet" disabled={pending} onclick={()=>review=null}>Cancel</button>
        </div>
      {:else}
        <div>
          <button disabled={!online||short('update')} onclick={()=>review={action:'update',info:image.info!}}>Refresh image</button>
          {#if image.info.previous}
            <button class="quiet" disabled={!online||short('rollback')} onclick={()=>review={action:'rollback',info:image.info!}}>Use previous image</button>
          {/if}
        </div>
      {/if}
    {/if}
    {#if message||image.error||image.task?.error}
      <p role="alert">{message||image.error||image.task?.error}</p>
    {/if}
  </section>
{/if}
<style>
  section{margin:10px 0;padding:18px;border:1px solid #d6e2db;border-radius:16px;background:white;overflow-wrap:anywhere;font-size:14px}
  div{display:flex;gap:8px;flex-wrap:wrap}
  button{display:inline-flex;align-items:center;gap:6px;font-size:14px;padding:10px 14px;margin:0;border-radius:10px;box-shadow:none}
  .link{background:transparent;color:#365646;padding:5px 0;display:flex;margin:8px 0;width:auto}
  .link:hover{color:#14241b;text-decoration:underline}
  .quiet{background:#edf2ed}
  .quiet:hover{background:#dce9de}
  p{margin:10px 0;max-width:65ch}
  [role=alert]{color:#a2360b}
</style>
