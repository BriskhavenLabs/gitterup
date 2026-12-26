<script lang="ts">
  import {ChartColumn} from '@lucide/svelte'
  import ServiceBuilds, {type BuildRow} from './ServiceBuilds.svelte'
  type Timing={seconds:number;samples:number}
  type Group={
    builds?:BuildRow[]
    kind:string;computer:string;id:string|null;arch:string;attempts:number;passed:number
    failed:number;stopped:number;interrupted:number;active:number;blocked:number;automatic:number
    execution:Timing;local_wait:Timing;github_wait:Timing;preparation:Timing;cleanup:Timing
  }
  type Report={project:string;days:number;through:number;groups:Group[]}
  let {project,api,elapsed}:{project:string;api:(path:string)=>Promise<Response>;elapsed:(seconds:number)=>string}=$props()
  let opened=$state(false)
  let pending=$state(false)
  let days=$state(30)
  let error=$state(false)
  let report=$state<Report|null>(null)

  async function load(period:number){
    if(pending)return
    report=null
    days=period
    error=false
    pending=true
    try{
      const result:Report=await (await api('report/'+period)).json()
      if(result.project!==project || result.days!==period || !Array.isArray(result.groups))throw Error()
      report=result
    }catch{error=true}
    finally{pending=false}
  }
  function timings(g:Group):[string,Timing][]{
    return [['Local wait',g.local_wait],['Preparation',g.preparation],['GitHub wait',g.github_wait],['Cleanup',g.cleanup]]
  }
  function toggle(){
    opened=!opened
    if(opened)load(days)
  }
</script>

<div class="report">
  <button class="toggle" aria-expanded={opened} onclick={toggle}>
    <ChartColumn size={17}/>{opened?'Close report':'View check report'}
  </button>
  {#if opened}
    <section aria-label="Check report">
      <div class="controls">
        <select aria-label="Report period" value={days} disabled={pending} onchange={e=>load(Number(e.currentTarget.value))}>
          <option value={7}>Last 7 days</option>
          <option value={30}>Last 30 days</option>
          <option value={0}>All history</option>
        </select>
        <button disabled={pending} onclick={()=>load(days)}>Refresh report</button>
      </div>
      {#if pending}
        <p role="status">Reading saved checks…</p>
      {:else if error}
        <p role="alert">Couldn’t load the report. Reconnect to the manager and refresh.</p>
      {:else if report}
        <p>Checks started for <b>{project}</b> through {new Date(report.through*1000).toLocaleString()}</p>
        {#each report.groups as g}
          <article>
            <h3>{g.kind} · {g.computer}</h3>
            <small>{g.arch}{g.id?' · '+g.id.slice(0,8):''} · {g.attempts} started · {g.automatic} automatic</small>
            <div class="counts">
              <strong>{g.passed} passed</strong>
              {#if g.failed}<strong class="bad">{g.failed} failed</strong>{/if}
              {#if g.interrupted}<strong class="bad">{g.interrupted} interrupted</strong>{/if}
              {#if g.stopped}<span>{g.stopped} stopped</span>{/if}
              {#if g.active}<span>{g.active} active</span>{/if}
              {#if g.blocked}<strong class="bad">Cleanup needed · {g.blocked}</strong>{/if}
            </div>
            {#if g.execution.samples}
              <p>Job time · {elapsed(g.execution.seconds)} across {g.execution.samples} of {g.attempts-g.active} finished checks</p>
            {/if}
            {#if timings(g).some(([,t])=>t.samples)}
              <dl>
                {#each timings(g) as [label,t]}
                  {#if t.samples}
                    <dt>{label}</dt><dd>{elapsed(Math.round(t.seconds/t.samples))} avg · {t.samples} measured</dd>
                  {/if}
                {/each}
              </dl>
            {/if}
            {#if g.builds?.length}<ServiceBuilds rows={g.builds}/>{/if}
          </article>
        {:else}
          <p>No checks started in this period.</p>
        {/each}
        {#if report.groups.length}
          <small>Times include only recorded measurements. Some stages overlap. Cleanup is tracked separately from pass or fail.</small>
        {/if}
      {/if}
    </section>
  {/if}
</div>
<style>
  .report{margin:10px 0 16px;overflow-wrap:anywhere}
  button,select{font:inherit;font-size:14px;font-weight:650;border-radius:10px;color:#175540;background:#e5f0e8;padding:9px 12px;box-shadow:none;width:auto;margin:0}
  button:hover{background:#d7e8dc}
  button.toggle{display:flex;gap:7px;align-items:center}
  .controls,.counts{display:flex;align-items:center;flex-wrap:wrap;gap:8px 12px}
  .controls{justify-content:space-between}
  select{background:white;border:1px solid #bccfc1}
  section{background:#fff;padding:16px;border-radius:16px;border:1px solid #dbe5de;margin-top:12px}
  h3{font-size:16px;margin:0}
  article{border-top:1px solid #dbe5de;padding:13px 0}
  p,small,dl,.counts{font-size:14px;line-height:1.5;color:#465d51;margin:8px 0}
  small{font-size:13px}
  strong{color:#186046}
  .bad{color:#923e22}
  dl{display:grid;grid-template-columns:auto 1fr;gap:4px 10px;font-size:13px}
  dd{margin:0;text-align:right;font-variant-numeric:tabular-nums}
</style>
