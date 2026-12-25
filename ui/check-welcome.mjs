/**
 * Walk the first-run screens at two widths using simulated desktop responses.
 * No installation, browser handoff, credential or project is required.
 * Fail if the sequence, retry path, consent steps or layout change unexpectedly.
 */
import { chromium } from 'playwright'
import { preview } from 'vite'
import assert from 'node:assert/strict'
const server=await preview({preview:{host:'127.0.0.1',port:0,open:false}})
let browser
try{
  browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL||undefined,headless:true})
  for(const width of [390,940]){
    const page=await browser.newPage({viewport:{width,height:780}})
    page.setDefaultTimeout(6000)
    const calls=[]
    await page.exposeFunction('desktop',async (name,{action,org})=>{
      assert.equal(name,'first_run')
      calls.push(action)
      if(action==='inspect')return {system:'Apple Silicon Mac',cores:8,memory:16,free:calls.length===1?9:80,virtualization:true,template:false,lima:false,brew:true,issue:calls.length===1?'Free more space':null}
      if(action==='prepare')return {connected:false,registered:false}
      if(action==='connect')assert.equal(org,'example')
      if(action==='connected')return {connected:true,running:false}
      return null
    })
    await page.addInitScript(()=>{window.__TAURI_INTERNALS__={invoke:window.desktop}})
    await page.goto(server.resolvedUrls.local[0]+'?welcome')
    const button=name=>page.getByRole('button',{name,exact:true})
    async function verify(label){
      await button(label).waitFor()
      assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
      if(process.env.CAPTURE_DIR)await page.screenshot({path:process.env.CAPTURE_DIR+'/'+width+'-'+label.replaceAll(' ','-')+'.png',fullPage:true})
    }
    await verify('Get started')
    assert.deepEqual(calls,[])
    await button('Get started').click()
    await button('Check again').click()
    await verify('Prepare this Mac')
    assert.deepEqual(calls,['inspect','inspect'])
    await button('Prepare this Mac').click()
    await button('Organization').click()
    assert.ok(await button('Open default browser').isDisabled())
    await page.getByLabel('Organization name').fill('example')
    await verify('Open default browser')
    await button('Open default browser').click()
    await verify('Start at login and open')
    assert.equal(calls.at(-1),'connected')
    await button('Start at login and open').click()
    await page.getByRole('status').waitFor()
    assert.deepEqual(calls,['inspect','inspect','prepare','connect','connected','start'])
    await page.close()
  }
  console.log('Welcome, prerequisite retry, account choice and startup consent passed.')
}finally{
  await browser?.close()
  await server.close()
}
