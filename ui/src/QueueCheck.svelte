<script lang="ts">
  import type {RequestTarget} from './activity'

  let {worker, extras, poolOnly, remote, both, project, disabled, submit}: {
    worker:{id:string;name:string}|null
    extras:{id:string;name:string}[]
    poolOnly:boolean
    remote:boolean
    both:boolean
    project:boolean
    disabled:boolean
    submit:(choice:RequestTarget)=>Promise<void>
  }=$props()

  // The parent resets this one-time choice when the project, computer,
  // permissions or check type changes, even if the names stay the same.
  let flexible=$state(false)
  let pool=$state(false)
  let pooled=$derived(poolOnly||pool)
  let either=$derived(both && flexible)
  let destination=$derived(pooled?[worker?.name,...extras.map(w=>w.name)].join(' or '):either?worker?.name+' or this computer':remote?worker?.name:'this computer')
</script>

<section class="watch" aria-label="Queue a check">
  <div>
    <b>Run once when free</b>
    <p>Wait for <strong>{destination}</strong>. If the project changes, the check will stop.</p>
    {#if extras.length && !poolOnly}
      <label>
        <input type="checkbox" bind:checked={pool} onchange={()=>flexible=false} {disabled}/>
        Use the first free paired worker
      </label>
    {/if}
    {#if pooled}
      <p>Only these workers can run this request. Removing access cancels it.</p>
    {/if}
    {#if both && !pooled}
      <label>
        <input type="checkbox" bind:checked={flexible} {disabled}/>
        Allow either computer for this check
      </label>
    {/if}
  </div>
  <button {disabled} onclick={()=>submit(pooled?{
    local:false,worker:worker!.id,extras:extras.map(w=>w.id).sort()
  }:{
    local:!remote || either,
    worker:remote || either ? worker!.id : null
  })}>{poolOnly?'Queue on first free worker':project?'Queue project tests':'Queue machine check'}</button>
</section>

<style>
  label{display:flex;align-items:center;gap:8px;margin-top:10px;cursor:pointer}
  input{flex:none;width:18px;height:18px;accent-color:#20392f}
</style>
