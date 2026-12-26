/**
 * Exercise guided pairing on a private network using two temporary local profiles.
 * Uses real manager, enrollment and worker processes. Simulates the desktop handoff,
 * image check and login service. No GitHub access, guests or permanent services.
 * Pass --discover to test broadcast discovery instead of the address fallback.
 * Pass --manager-only to verify that only a paired computer can run checks.
 * Fails on a timeout, missing confirmation, connection error or failed removal.
 */
import {chromium} from 'playwright'
import {spawn} from 'node:child_process'
import {once} from 'node:events'
import {preview} from 'vite'
import {mkdtemp,rm} from 'node:fs/promises'
import {join} from 'node:path'
import {tmpdir} from 'node:os'
import assert from 'node:assert/strict'

const root=await mkdtemp(join(tmpdir(),'gu-pairing-'))
const children=[]
const env={...process.env}
for(const name of ['GH_TOKEN','GITHUB_TOKEN','GITTERUP_GH_USER','GITTERUP_PROJECT'])delete env[name]
function launch(role,args){
  const child=spawn('../target/debug/gitterup',['--data',join(root,role),...args],{
    env:role==='manager'?{...env,GH_TOKEN:'offline',GITTERUP_PROJECT:'example/project'}:env
  })
  children.push(child)
  return child
}
let browser,server
try{
  const dedicated=process.argv.includes('--manager-only')
  const service=launch('manager',['serve','--port','0',...(dedicated?['--manager-only']:[])])
  const url=await Promise.race([
    once(service.stdout,'data').then(([chunk])=>String(chunk).trim()),
    once(service,'exit').then(()=>{throw Error('Manager stopped')})
  ])
  server=await preview({preview:{host:'127.0.0.1',port:0,open:false}})
  browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL||undefined,headless:true,env})
  const main=await browser.newPage({viewport:{width:980,height:800}})
  const worker=await browser.newPage({viewport:{width:390,height:844}})
  for(const page of [main,worker])page.setDefaultTimeout(13000)
  const button=(page,name)=>page.getByRole('button',{name,exact:true})
  let result=null
  await worker.exposeFunction('desktop',async(name,{action,enrollment})=>{
    assert.equal(name,'first_run')
    if(action==='inspect')return {system:'Apple Silicon Mac',cores:8,memory:16,free:40,virtualization:true,lima:true,template:true}
    if(action==='prepare')return {}
    if(action==='enroll'){
      const child=launch('worker',['enroll'])
      let output=''
      child.stdout.on('data',data=>output+=data)
      child.on('close',status=>{result=status===0?JSON.parse(output):false})
      child.stdin.end(JSON.stringify(enrollment))
      return
    }
    if(action==='pair_status'){
      if(result===false)throw Error('Pairing failed')
      return result
    }
    if(action==='start_worker'){launch('worker',['agent']);return}
    throw Error('Unexpected desktop request')
  })
  await worker.addInitScript(()=>{window.__TAURI_INTERNALS__={invoke:window.desktop}})
  await worker.goto(server.resolvedUrls.local[0]+'?welcome')
  await button(worker,'Join an existing installation').click()
  await button(worker,'Verify this Mac').click()
  await worker.getByLabel('This Mac’s name').fill('Example worker')
  await main.goto(url)
  await button(main,'Add computer').click()
  await main.getByLabel('This Mac’s name').fill('Example manager')
  await button(main,'Create code').click()
  const code=(await main.locator('output').innerText()).replace(/\s/g,'')
  assert.ok(/^\d{8}$/.test(code))
  if(!process.argv.includes('--discover')){
    await main.getByText('Can’t find the manager?').click()
    const address=await main.locator('section[aria-label=Computers] details b').innerText()
    await worker.getByText('Enter the manager address').click()
    await worker.getByLabel('Address shown beside the code').fill(address)
  }
  await worker.getByLabel('Pairing code').fill(code)
  await button(worker,'Connect').click()
  await main.getByRole('heading',{name:'Connect Example worker?'}).waitFor()
  assert.ok(await worker.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
  assert.equal(await button(worker,'Start worker at login').count(),0)
  await button(main,'Confirm computer').click()
  await worker.getByText(/Connected to Example manager/).waitFor()
  await button(worker,'Start worker at login').click()
  await main.getByText('Connected. Allow this computer to read and run code from example/project?').waitFor()
  await main.getByText(/cores · .* GiB free/).waitFor()
  const state=async()=>await (await fetch(new URL('/api/status',url),{headers:{'X-GitterUp':new URL(url).hash.slice(1)}})).json()
  const initial=await state()
  assert.deepEqual(initial.allowed,{local:!dedicated,worker:null})
  if(dedicated)assert.ok(await button(main,'Git it up!').isDisabled())
  const allow=button(main,'Allow for this project')
  await main.route('**/api/projects/computers',route=>route.fulfill({status:409,body:'Review permissions.'}),{times:1})
  await allow.click()
  await main.getByRole('alert').filter({hasText:'Review permissions.'}).waitFor()
  assert.deepEqual((await state()).allowed,initial.allowed)
  await allow.click()
  await main.getByText('Connected. Allowed to run checks for example/project.').waitFor()
  const after=await state()
  assert.deepEqual(after.allowed,{local:!dedicated,worker:initial.worker.id})
  assert.ok(!after.jobs.length&&!after.watch&&!after.waiting)
  assert.equal(await allow.count(),0)
  assert.ok(await button(main,'Git it up!').isEnabled())
  if(dedicated)assert.equal(await main.getByLabel('Run on').count(),0)
  else assert.equal(await main.getByLabel('Run on').inputValue(),'paired')
  await button(main,'Remove computer').click()
  await button(main,'Confirm removal').click()
  await button(main,'Add computer').waitFor()
  assert.equal(await main.getByLabel('Run on').count(),0)
  if(dedicated){
    await main.getByText('Add a computer to run your first check').waitFor()
    assert.equal(await button(main,'Git it up!').count(),0)
  }
  console.log('Guided enrollment, confirmation, connection and removal passed.')
}finally{
  for(const child of children)if(child.exitCode===null)child.kill()
  await browser?.close()
  await server?.close()
  await rm(root,{recursive:true,force:true})
}
