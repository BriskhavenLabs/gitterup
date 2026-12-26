<script lang="ts">
  import SetupFile from './SetupFile.svelte'
  import {ArrowUpRight} from '@lucide/svelte'
  type Folder={folder:string;source:string;editor:string}
  let {info,project,retry,choose,online,machine=false}:{
    machine?:boolean
    info:{state:string;source?:string;file?:string;existing?:string;editor?:string;message?:string;options?:Folder[];folders?:string[];selected?:string;revision?:string}
    project:string
    choose?:(choice:{folder:string;revision:string})=>void
    retry:()=>void
    online:boolean
  }=$props()
  let choice=$derived(info.options?.[0])
</script>

<section aria-label="Project setup" aria-live="polite">
  {#if info.state==='loading'}
    <h1>Checking {project}…</h1>
  {:else}
    {#if info.state==='tests_missing'}
      <h1>{choice?'Found tests in ':'Set up tests for '}{project}</h1>
      {#if info.folders && info.folders.length>1 && info.revision && choose}
        <label>Which folder should GitterUp test?
          <select disabled={!online} value={info.selected} onchange={event=>choose?.({folder:event.currentTarget.value,revision:info.revision!})}>
            {#each info.folders as folder}<option value={folder}>{folder}</option>{/each}
          </select>
        </label>
      {/if}
      {#if choice}
        <p>This setup installs dependencies and runs the npm tests in <b>{choice.folder}</b> only. Review the project’s code before running it.</p>
        <p>Save these instructions as <code>.gitterup/check.sh</code> on the default branch. You’ll review the change on GitHub before saving. If the editor is empty, copy the text below.</p>
        {#key info}<SetupFile label="Folder test instructions" source={choice.source} rows={4}/>{/key}
        <a href={choice.editor} rel="noopener noreferrer" target="_blank">Review on GitHub <ArrowUpRight size={16}/></a>
      {:else}
        <p>{#if info.selected}<b>{info.selected}</b> · {/if}{info.message}</p>
      {/if}
      <p>After the change is saved on GitHub, choose Check again. You can still run a machine check without testing project code.</p>
    {:else if info.state==='error'}
      <h1>Couldn’t check the test setup</h1>
      <p>{info.message}</p>
    {:else}
      <h1>{info.state==='missing'?(machine?'Add a machine check to ':'Add tests to ')+project:'Review your test setup'}</h1>
      {#if info.state==='missing'}
        <p>GitHub needs one file to run tests on your computer. Review it on GitHub and save it to the project’s default branch. If it already exists, check your access first.</p>
      {:else}
        <p>The test file in {project} differs from the one this version expects. {info.message??''} Compare it with the preview before making changes. Your file is untouched.</p>
        {#if info.existing}
          <a href={info.existing} rel="noopener noreferrer" target="_blank">View existing file on GitHub <ArrowUpRight size={16}/></a>
        {/if}
      {/if}
      {#if machine}
        <p>This file lets you test the computer without reading your project code. After saving, choose Check again to connect the project.</p>
      {:else}
      <p>Only connect code you trust. The check runs <code>.gitterup/check.sh</code> if present. Otherwise it installs dependencies and runs <code>npm test</code> using your project’s lockfile.</p>
      {/if}
      <details>
        <summary>Preview the test file</summary>
        <p>{#if info.state==='missing'}If GitHub’s editor is empty, copy this into <code>{info.file}</code>.{:else}Expected contents of <code>{info.file}</code>{/if}</p>
        {#key info}<SetupFile label="Test file" source={info.source??''} rows={9}/>{/key}
      </details>
      {#if info.editor}
        <a href={info.editor} rel="noopener noreferrer" target="_blank">Review on GitHub <ArrowUpRight size={16}/></a>
      {/if}
    {/if}
    <button disabled={!online} onclick={retry}>Check again</button>
  {/if}
</section>

<style>
  section{margin:18px 0;padding:clamp(16px,4vw,32px);border:1px solid #ccd9ce;border-radius:22px;background:white;overflow-wrap:anywhere}
  h1{font-size:clamp(22px,4vw,32px);font-weight:650;letter-spacing:-.04em}
  p{margin:10px 0;max-width:64ch;line-height:1.5;color:#42534b}
  select{display:block;margin-top:6px;padding:10px;border:1px solid #ccd9ce;border-radius:10px;max-width:100%;font:inherit;background:white}
  details{margin:16px 0}
  summary{cursor:pointer;font-weight:600}
  a,button{display:inline-flex;align-items:center;gap:6px;font-weight:600;padding:11px 14px;border-radius:12px;margin:5px 10px 0 0}
  a{background:#183e35;color:white}
  button{background:#e3eee7;color:#193d32;cursor:pointer}
</style>
