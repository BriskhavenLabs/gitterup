<script lang="ts">
  let {label,source,rows}:{label:string;source:string;rows:number}=$props()
  let field:HTMLTextAreaElement
  let notice=$state('')
  async function copy(){
    try{
      await navigator.clipboard.writeText(field.value)
      if(field?.isConnected)notice='Copied.'
    }catch{
      if(!field?.isConnected)return
      field.focus()
      field.select()
      notice='Text selected. Choose Copy on your device.'
    }
  }
</script>

<textarea bind:this={field} aria-label={label} readonly {rows} value={source}></textarea>
<button type="button" onclick={copy}>Copy instructions</button>
<span role="status">{notice}</span>

<style>
  textarea{display:block;width:100%;font:13px/1.5 monospace;border:1px solid #ccd9ce;border-radius:12px;padding:10px}
  button{font-weight:600;padding:11px 14px;border-radius:12px;margin:5px 10px 0 0;background:#e3eee7;color:#193d32;cursor:pointer}
</style>
