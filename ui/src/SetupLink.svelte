<script lang="ts">
  let {url}:{url:string}=$props()
  let copied=$state(false)
  let manual=$state(false)
  async function copy(){
    try{
      await navigator.clipboard.writeText(url)
      copied=true
      manual=false
    }catch{
      copied=false
      manual=true
    }
  }
</script>

<div class="handoff">
  <p>Paste this private link into the browser profile signed in to the right GitHub account on this Mac. Don’t share it.</p>
  <button type="button" onclick={copy}>{copied?'Link copied':'Copy setup link'}</button>
  {#if manual}
    <label>Select and copy this link
      <input aria-label="Private setup link" readonly value={url} onfocus={e=>e.currentTarget.select()}/>
    </label>
  {/if}
</div>

<style>
  .handoff{margin:12px 0;padding:14px;border:1px solid #cddcd2;border-radius:12px}
  p,label{display:block;font-size:14px;line-height:1.5;margin:0;overflow-wrap:anywhere}
  button{font-size:14px;margin:10px 0;padding:10px 14px}
  input{display:block;margin-top:6px;padding:9px;width:100%;min-width:0;border:1px solid #cad4cc;border-radius:8px;font:inherit}
</style>
