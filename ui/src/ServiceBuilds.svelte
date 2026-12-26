<script module lang="ts">
  export type Build={version:string;os:string;arch:string;sha256:string}
  export type BuildRow={
    manager?:Build|null;worker?:Build|null;attempts?:number;passed?:number
    failed?:number;stopped?:number;interrupted?:number;active?:number
  }
</script>
<script lang="ts">
  import {ChevronDown} from '@lucide/svelte'
  let {rows}:{rows:BuildRow[]}=$props()
  let expanded=$state(false)
  function label(build?:Build|null){
    if(!build)return 'Not recorded'
    const os=build.os==='macos'?'macOS':build.os==='linux'?'Linux':build.os
    const arch=build.arch==='aarch64'?'ARM64':build.arch==='x86_64'?'x64':build.arch
    return [build.version,os+' '+arch,build.sha256.slice(0,12)].join(' · ')
  }
</script>

<div class="versions">
  <button aria-expanded={expanded} onclick={()=>expanded=!expanded}>
    GitterUp versions <ChevronDown size={14}/>
  </button>
  {#if expanded}
    {#each rows as row}
      <div class="build">
        {#if row.manager && row.worker && row.manager.sha256===row.worker.sha256}
          <p>Manager and worker · {label(row.manager)}</p>
        {:else}
          <p>Manager · {label(row.manager)}</p>
          <p>Worker · {label(row.worker)}</p>
        {/if}
        {#if row.attempts}
          <p class="results">{row.attempts} started · {row.passed} passed{row.failed?' · '+row.failed+' failed':''}{row.interrupted?' · '+row.interrupted+' interrupted':''}{row.stopped?' · '+row.stopped+' stopped':''}{row.active?' · '+row.active+' active':''}</p>
        {/if}
      </div>
    {/each}
  {/if}
</div>

<style>
  .versions{width:100%;min-width:0;overflow-wrap:anywhere}
  button{display:inline-flex;align-items:center;gap:5px;margin:0;padding:5px 0;width:auto;background:none;color:#155f49;box-shadow:none;font-size:14px;font-weight:650}
  button:hover{text-decoration:underline}
  button[aria-expanded=true] :global(svg){transform:rotate(180deg)}
  .build{border-left:3px solid #a4c4b6;padding-left:10px;margin:8px 0}
  p{font-size:13px;line-height:1.55;color:#475c51;margin:0}
  .results{font-weight:650}
</style>
