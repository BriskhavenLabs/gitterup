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
      if(action==='prepare'||action==='manage_only')return {connected:false,registered:false}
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
    for(const fallback of [false,true]){
      calls.length=0
      await page.goto(server.resolvedUrls.local[0]+'?welcome&trial='+Number(fallback))
      if(fallback)await button('Get started').click()
      else await page.getByText('Advanced setup').click()
      await verify('Manage other computers only')
      await button('Manage other computers only').click()
      await button('Organization').click()
      await page.getByLabel('Organization name').fill('example')
      await button('Open default browser').click()
      await page.getByText(/This Mac won’t run checks/).waitFor()
      await button('Start at login and open').click()
      await page.getByRole('status').waitFor()
      assert.deepEqual(calls,[...(fallback?['inspect']:[]),'manage_only','connect','connected','start'])
    }
    await page.close()
    for(const worker of [false,true]){
      const update=await browser.newPage({viewport:{width,height:780}})
      update.setDefaultTimeout(5000)
      const actions=[]
      await update.exposeFunction('desktop',async (name,{action})=>{
        actions.push(action)
        if(action==='update'&&actions.length===1)throw Error('Finish cleanup before updating.')
        if(action==='worker_state')return true
        return {worker}
      })
      await update.addInitScript(()=>{window.__TAURI_INTERNALS__={invoke:window.desktop}})
      const url=server.resolvedUrls.local[0]+'?welcome&update'+(worker?'&worker':'')
      await update.goto(url)
      const click=name=>update.getByRole('button',{name,exact:true}).click()
      await update.getByRole('heading',{name:'Update this Mac?'}).waitFor()
      assert.deepEqual(actions,[])
      assert.ok(await update.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
      await click('Update this Mac')
      await update.getByRole('alert').waitFor()
      await click('Update this Mac')
      if(worker)await update.getByRole('heading',{name:'Worker started'}).waitFor()
      else await update.getByText('Opening GitterUp').waitFor()
      assert.deepEqual(actions,worker?['update','update']:['update','update','reopen'])
      await update.goto(url)
      await click('Keep current version')
      if(worker)await update.getByRole('heading',{name:'Worker started'}).waitFor()
      else await update.getByText('Opening GitterUp').waitFor()
      assert.equal(actions.at(-1),worker?'worker_state':'reopen')
      await update.close()
    }
  }
  console.log('Welcome, prerequisite retry, account choice and startup consent passed.')
}finally{
  await browser?.close()
  await server.close()
}
