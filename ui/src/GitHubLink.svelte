<script lang="ts">
  import {tick} from 'svelte'
  import {isTauri} from '@tauri-apps/api/core'
  import {ArrowUpRight, Copy} from '@lucide/svelte'

  let {href,label,primary=false}:{href:string;label:string;primary?:boolean}=$props()
  const desktop=isTauri()
  let copied=$state('')
  let manual=$state('')
  let input=$state<HTMLInputElement>()
  async function copy(){
    const address=href
    try{
      await navigator.clipboard.writeText(address)
      copied=address
      manual=''
    }catch{
      copied=''
      manual=address
      await tick()
      if(input?.isConnected && input.value===address){
        input.focus()
        input.select()
      }
    }
  }
</script>

<div class="links">
  <!-- The desktop intercepts navigation before the dashboard can be replaced. -->
  <a class={{primary}} {href} target={desktop?'_self':'_blank'} rel="noopener noreferrer"
    title={desktop?'Open in your default browser':undefined}>{label} <ArrowUpRight size={15}/></a>
  <button type="button" title="Paste this link in another browser profile" onclick={copy}>
    <Copy size={14}/> {copied===href?'Link copied':'Copy link'}
  </button>
  {#if manual===href}
    <label>Copy the selected link into your browser
      <input aria-label="GitHub link" readonly bind:this={input} value={href} onfocus={event=>event.currentTarget.select()}/>
    </label>
  {/if}
</div>

<style>
  .links{display:inline-flex;gap:5px 12px;flex-wrap:wrap;align-items:center;min-width:0;max-width:100%}
  a,button{display:inline-flex;align-items:center;gap:5px;font-weight:650;text-decoration:underline;text-underline-offset:3px}
  a.primary{padding:11px 14px;border-radius:12px;margin:5px 0;background:#183e35;color:white;text-decoration:none}
  .links button{width:auto;background:none;color:#375245;box-shadow:none;font-size:14px;margin:0;padding:8px 0}
  label{flex-basis:100%;min-width:0;font-size:14px}
  input{display:block;margin-top:5px;background:white;padding:8px;width:100%;min-width:0;border:1px solid #cad4cc;border-radius:8px}
  @media(max-width:660px){.links{justify-content:center}}
</style>
