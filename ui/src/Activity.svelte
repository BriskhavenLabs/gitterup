<script lang="ts">
  import {ChevronDown,ChevronRight,CircleAlert,Activity} from '@lucide/svelte'
  import {attention, waitReason, type Summary, type Computers} from './activity'
  let {items,data,choose,pending}:{items:Summary[];data:Computers;choose:(item:Summary)=>void;pending:boolean}=$props()
  let expanded=$state(false)
  let filter=$state('All')
  let search=$state('')
  const stages:Record<string,string>={running:'Running',preparing:'Preparing',cleaning:'Cleaning up',releasing:'Machine removed. Waiting for GitHub to release the runner',blocked:'Cleanup needs attention',reconnect:'Waiting to reconnect',saving:'Cannot save the result yet',github:'Waiting for GitHub',stopping:'Stopping',confirming:'Confirming result'}
  const results={passed:'Passed',failed:'Failed',interrupted:'Interrupted',stopped:'Stopped'}
  const active=(p:Summary)=>p.work.some(w=>!['blocked','reconnect','saving'].includes(w.stage))
  const counts=$derived({
    'All':items.length,
    'Needs attention':items.filter(attention).length,
    'Active':items.filter(active).length,
    'Waiting':items.filter(p=>p.waiting).length,
  })
  const showing=$derived(items.filter(p=>p.name.toLowerCase().includes(search.trim().toLowerCase()) &&
    (filter==='All'||(filter==='Needs attention'&&attention(p))||(filter==='Active'&&active(p))||(filter==='Waiting'&&p.waiting))))
  function computer(id:string|null){
    if(!id)return 'This computer'
    return data.workers?.find(w=>w.id===id)?.name??(id===data.worker?.id?data.worker.name:'Previous computer')
  }
</script>

<section aria-label="Project overview">
  <div class="toggle">
    <Activity size={17}/>
    <strong>{items.length} projects</strong>
    {#if counts['Needs attention']}
      <button class="issue" onclick={()=>{search='';filter='Needs attention';expanded=true}}>{counts['Needs attention']} need{counts['Needs attention']===1?'s':''} attention</button>
    {/if}
    {#if counts.Active}<span>{counts.Active} active</span>{/if}
    {#if counts.Waiting}<span>{counts.Waiting} waiting</span>{/if}
    <button class="end" aria-expanded={expanded} onclick={()=>{expanded=!expanded;if(expanded){filter='All';search=''}}}>{expanded?'Hide':'View all'}<ChevronDown size={16}/></button>
  </div>
  {#if expanded}
    <div class="controls">
      <input type="search" bind:value={search} placeholder="Find a project or organization" aria-label="Find a project or organization"/>
      <select aria-label="Show projects" bind:value={filter}>
        {#each Object.entries(counts) as [name,count]}<option value={name}>{name} ({count})</option>{/each}
      </select>
    </div>
    <div class="rows">
      {#each showing as p (p.name)}
        <button class="row" disabled={pending} onclick={()=>{expanded=false;choose(p)}}>
          <span class="name">{#if attention(p)}<CircleAlert size={16} class="issue"/>{/if}{p.name}</span>
          <span class="status">
            {#each p.work as work}
              <span>{stages[work.stage]||'In progress'} · {computer(work.worker)}</span>
            {/each}
            {#if p.waiting}<span>Waiting · {waitReason(p.waiting,data)}</span>{/if}
            {#if p.accessWarning}<span class="issue">GitHub access check failed</span>{/if}
            {#if p.automaticIssue}<span class="issue">Automatic checks · {p.automaticIssue}</span>
            {:else if p.warning}<span class="issue">Review automatic checks</span>{/if}
            {#if p.disabled}<span>Checks off</span>{/if}
            {#if p.last}
              <span class={{issue:['failed','interrupted'].includes(p.last.result)}}>Last project test · {results[p.last.result]}</span>
            {:else if !p.work.length&&!p.waiting&&!p.disabled&&!p.warning&&!p.automaticIssue}
              <span>No project tests yet</span>
            {/if}
          </span>
          <ChevronRight size={16}/>
        </button>
      {:else}
        <p>No projects match this view.</p>
      {/each}
    </div>
  {/if}
</section>

<style>
  section{margin:0 0 14px;border:1px solid #d5ded7;border-radius:13px;background:#fffefa;overflow:hidden}
  button{margin:0;width:100%;border-radius:0;background:transparent;color:#263b32;box-shadow:none;font-size:14px;line-height:1.4;font-weight:550;text-align:left;letter-spacing:normal}
  button:hover{background:#edf2ed}
  .toggle,.controls{display:flex;flex-wrap:wrap;gap:6px 14px;padding:12px 16px;align-items:center;justify-content:flex-start}
  .end,.name{display:flex;align-items:center;gap:6px;font-weight:750}
  .toggle{font-size:14px;padding-block:6px}
  .toggle button{width:auto;padding:8px 4px;border-radius:6px}
  .toggle button.issue{text-decoration:underline;text-underline-offset:3px}
  .end{margin-left:auto}
  .issue{color:#a03416;font-weight:700}
  .controls{padding-top:4px}
  input,select{background:white;border:1px solid #ccd4cf;border-radius:9px;padding:9px;font-size:14px;min-width:0;flex:1}
  input{flex:2}
  .rows{max-height:min(50vh,390px);overflow:auto}
  .row{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1.25fr) auto;padding:13px 16px;gap:12px;border-top:1px solid #e3e8e2;overflow-wrap:anywhere}
  .status{display:grid;gap:3px;font-size:13px;color:#43584c}
  p{font-size:14px;margin:10px 16px 18px}
  @media(max-width:660px){
    .controls{display:grid;grid-template-columns:minmax(0,1fr)}
    .row{grid-template-columns:minmax(0,1fr) auto;gap:4px}
    .status{grid-row:2}
    .toggle{font-size:13px;gap:6px 10px}
  }
</style>
