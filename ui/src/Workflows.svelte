<script lang="ts">
  type Entry={file:string;job:string;state:string;route:string;reasons:string[]}
  type Migration={steps:string[];forward:string;rollback:string;blocked:boolean}
  type Report={migration?:Migration;revision:string;jobs:Entry[];remaining:number}
  let {online,project,inspect}:{online:boolean;project:string;inspect:()=>Promise<Report>}=$props()
  let report=$state<Report|null>(null)
  let pending=$state(false)
  let error=$state('')
  async function review(){
    pending=true
    report=null
    error=''
    try{report=await inspect()}
    catch(e){error=(e as Error).message}
    finally{pending=false}
  }
</script>

<details>
  <summary>Which builds can run here?</summary>
  <p>Read the current build instructions for <b>{project}</b>. Nothing will change or run.</p>
  <button disabled={!online||pending} onclick={review}>{pending?'Reading workflows…':report?'Review again':'Review workflows'}</button>
  {#if error}<p role="alert">{error}</p>{/if}
  {#if report}
    <p role="status">{report.jobs.filter(job=>job.state==='Compatible').length} of {report.jobs.length} jobs match GitterUp’s test files · {report.revision.slice(0,8)}</p>
    {#if report.remaining}<p>Partial review. {report.remaining} more files were skipped.</p>{/if}
    <p>Keep other jobs on their current computers. Review any tools, permissions and linked workflows separately.</p>
    {#if report.migration}
      {@const plan=report.migration}
      <article>
        <b>{plan.blocked?'Manual review needed':plan.forward?'Try GitterUp alongside existing builds':'GitterUp files are up to date'}</b>
        {#each plan.steps as step}<p>{step}</p>{/each}
        {#if plan.blocked}
          <p>No patch was generated. Check the files on GitHub.</p>
        {:else if plan.forward}
          <p>Review these changes with your team before saving anything. Only run code you trust. Project checks use your test script or npm tests.</p>
          <details>
            <summary>Preview changes and rollback</summary>
            <p>Based on commit <code>{report.revision}</code>. Review again if the project changes.</p>
            <label>Proposed changes<textarea readonly rows="8" value={plan.forward}></textarea></label>
            <p>Before rolling back, pause automatic checks and wait for cleanup. Restore the matching manager version for older files.</p>
            <label>Rollback<textarea readonly rows="8" value={plan.rollback}></textarea></label>
          </details>
        {/if}
      </article>
    {/if}
    {#each report.jobs as job}
      <article>
        <strong class={{match:job.state==='Compatible'}}>{job.state}</strong>
        <b>{job.file} / {job.job}</b>
        <p>Runs on · {job.route}</p>
        {#each job.reasons as reason}<p>{reason}</p>{/each}
      </article>
    {/each}
  {/if}
</details>
<style>
  details{margin:14px 0;font-size:14px;overflow-wrap:anywhere}
  summary{display:block;padding:10px 0;cursor:pointer;color:#385449;font-weight:700}
  summary::before{content:"+ ";font-weight:bold}
  details[open] summary::before{content:"− "}
  p{margin:6px 0;color:#4a5c53;line-height:1.5}
  article{margin-top:10px;padding:14px;border-radius:14px;border:1px solid #dae1d9;background:white}
  strong{display:block;color:#8b4916;margin-bottom:5px}
  strong.match{color:#216044}
  textarea{display:block;width:100%;padding:10px;border:1px solid #ccd9ce;border-radius:12px;font:13px/1.5 monospace}
  button{margin:12px 0;background:#183e35;color:white;font-size:15px;padding:10px 16px}
</style>
