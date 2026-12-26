/**
 * Exercise guided pairing on a private network using two temporary local profiles.
 * Uses real manager, enrollment and worker processes. Simulates the desktop handoff,
 * image check and login service. No GitHub access, guests or permanent services.
 * Pass --occupied to open another manager invitation and verify address guidance.
 * Pass --discover to test broadcast discovery instead of the address fallback.
 * Pass --manager-only to verify that only a paired computer can run checks.
 * Fails on a timeout, missing confirmation, connection error or failed removal.
 */
import {chromium} from 'playwright'
import {spawn,execFileSync} from 'node:child_process'
import {once} from 'node:events'
import {preview} from 'vite'
import {mkdtemp,rm,writeFile} from 'node:fs/promises'
import {join} from 'node:path'
import {tmpdir} from 'node:os'
import assert from 'node:assert/strict'

const root=await mkdtemp(join(tmpdir(),'gu-pairing-'))
const children=[]
const multiple=process.argv.includes('--multi')
const env={...process.env}
for(const name of ['GH_TOKEN','GITHUB_TOKEN','GITTERUP_GH_USER','GITTERUP_PROJECT'])delete env[name]
function launch(role,args){
  const child=spawn('../target/debug/gitterup',['--data',join(root,role),...args],{
    env:role==='manager'||role==='neighbor'?{...env,GH_TOKEN:'offline',GITTERUP_PROJECT:multiple?'example/project,example/second':'example/project'}:env
  })
  children.push(child)
  return child
}
let browser,server
try{
  const dedicated=process.argv.includes('--manager-only')
  const service=launch('manager',['serve','--port','0',...(dedicated?['--manager-only']:[])])
  let url=await Promise.race([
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
    if(action==='worker_connection'){
      const status=await fetch(new URL('/api/status',url),{headers:{'X-GitterUp':new URL(url).hash.slice(1)}})
      return {running:true,assigned:false,connected:!!(await status.json()).worker?.online}
    }
    if(action==='start_worker'){launch('worker',['agent']);return}
    throw Error('Unexpected desktop request')
  })
  await worker.addInitScript(()=>{window.__TAURI_INTERNALS__={
      transformCallback:()=>1,
      invoke:(name,{progress,...args})=>{
        if(progress)window.setupStage=stage=>progress.onmessage(stage)
        return window.desktop(name,args)
      }
    }})
  await worker.goto(server.resolvedUrls.local[0]+'?welcome')
  await button(worker,'Join an existing installation').click()
  await button(worker,'Verify this Mac').click()
  await worker.getByRole('heading',{name:'Connect to your dashboard'}).waitFor()
  await worker.getByLabel('This Mac’s name').fill('Example worker')
  await main.goto(url)
  await button(main,'Add computer').click()
  assert.equal(await main.getByText('Set up an Ubuntu worker',{exact:true}).count(),0)
  const installer=await fetch(new URL('/api/ubuntu-worker',url),{headers:{'X-GitterUp':new URL(url).hash.slice(1)}})
  assert.equal(installer.status,404)
  await main.getByLabel('This Mac’s name').fill('Example manager')
  const occupied=process.argv.includes('--occupied')
  if(occupied){
    const other=launch('neighbor',['serve','--port','0'])
    const [chunk]=await once(other.stdout,'data')
    const address=new URL(String(chunk).trim())
    const headers={'X-GitterUp':address.hash.slice(1),'Content-Type':'application/json'}
    const invite=await fetch(new URL('/api/computers',address),{
      method:'POST',headers,body:JSON.stringify({action:'invite',name:'Other manager',ip:null})
    })
    assert.ok(invite.ok)
    const status=await (await fetch(new URL('/api/status',address),{headers})).json()
    assert.equal(status.pairing.discoverable,true)
  }
  await button(main,'Create code').click()
  const code=(await main.locator('output').innerText()).replace(/\s/g,'')
  assert.ok(/^\d{8}$/.test(code))
  if(occupied){
    await main.getByText(/Automatic discovery is unavailable/).waitFor()
    const address=await main.locator('section[aria-label=Computers] p b').innerText()
    await worker.getByText('Enter the manager address').click()
    await worker.getByLabel('Address shown beside the code').fill(address)
  }else if(!process.argv.includes('--discover')){
    await main.getByText('Can’t find the manager?').click()
    const address=await main.locator('section[aria-label=Computers] details b').innerText()
    await worker.getByText('Enter the manager address').click()
    await worker.getByLabel('Address shown beside the code').fill(address)
  }
  await worker.getByLabel('Pairing code').fill(code)
  await button(worker,'Connect').click()
  await main.getByRole('heading',{name:'Connect Example worker?'}).waitFor()
  await worker.getByRole('heading',{name:'Check your dashboard'}).waitFor()
  await worker.getByText(/In your dashboard, check the name is Example worker/).waitFor()
  assert.ok(await worker.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
  assert.equal(await button(worker,'Start worker at login').count(),0)
  await button(main,'Confirm computer').click()
  await worker.getByText(/Paired with Example manager/).waitFor()
  await button(worker,'Start worker at login').click()
  await worker.getByRole('heading',{name:'Worker connected'}).waitFor()
  await main.getByText('Connected. Allow this computer to read and run code from example/project?').waitFor()
  await main.getByText(/cores · .* GiB free/).waitFor()
  const state=async()=>await (await fetch(new URL('/api/status',url),{headers:{'X-GitterUp':new URL(url).hash.slice(1)}})).json()
  const initial=await state()
  assert.deepEqual(initial.allowed,{local:!dedicated,worker:null})
  if(dedicated)assert.ok(await button(main,'Git it up!').isDisabled())
  const allow=button(main,'Allow for this project')
  await main.route('**/api/projects/computers**',route=>route.fulfill({status:409,body:'Review permissions.'}),{times:1})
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
  if(multiple){
    await button(main,'Add another computer').click()
    await button(main,'Create code').click()
    await main.locator('output').waitFor()
    const {pairing}=await state()
    const second=launch('second',['enroll'])
    const exit=once(second,'exit')
    second.stdin.end(JSON.stringify({name:'Second worker',address:pairing.address,code:pairing.code}))
    await main.getByRole('heading',{name:'Connect Second worker?'}).waitFor()
    await button(main,'Confirm computer').click()
    assert.equal((await exit)[0],0)
    launch('second',['agent'])
    await button(main,'Switch this project').waitFor()
    const paired=await state()
    assert.equal(paired.workers.length,2)
    assert.ok(paired.workers.every(w=>w.online))
    const firstId=initial.worker.id
    const otherId=paired.workers.find(w=>w.id!==firstId).id
    assert.equal(paired.allowed.worker,firstId)
    const api=(path,body)=>fetch(new URL('/api/'+path+'?project=example/second',url),{
      method:body?'POST':'GET',headers:{'X-GitterUp':new URL(url).hash.slice(1),'Content-Type':'application/json'},
      body:body&&JSON.stringify(body)})
    const other=await (await api('status')).json()
    assert.equal(other.allowed.worker,null)
    assert.ok((await api('projects/computers',{previous:other.allowed,next:{local:true,worker:firstId}})).ok)
    await button(main,'Allow one-time checks').click()
    await button(main,'Remove one-time access').waitFor()
    const granted=await state()
    assert.equal(granted.allowed.worker,firstId)
    assert.deepEqual(granted.additional,[otherId])
    assert.deepEqual((await (await api('status')).json()).additional,[])
    assert.equal((await api('remote/'+otherId+'/check',{})).status,409)
    const picker=main.getByLabel('Run on',{exact:true})
    await picker.selectOption(otherId)
    await button(main,'Run check on a free worker').waitFor()
    await main.reload()
    await button(main,'Manage computer').click()
    assert.equal(await picker.inputValue(),otherId)
    await main.getByLabel('Paired computer',{exact:true}).selectOption(otherId)
    await button(main,'Remove one-time access').click()
    await button(main,'Allow one-time checks').waitFor()
    assert.deepEqual((await state()).additional,[])
    await button(main,'Allow one-time checks').click()
    await button(main,'Remove one-time access').waitFor()
    await button(main,'Switch this project').click()
    await main.getByText('Connected. Allowed to run checks for example/project.').waitFor()
    assert.equal((await state()).allowed.worker,otherId)
    assert.deepEqual((await state()).additional,[])
    assert.equal((await (await api('status')).json()).worker.id,firstId)
    await writeFile(join(root,'manager','dashboard.url'),url,{mode:0o600,flag:'wx'})
    const machines=(...args)=>execFileSync('../target/debug/gitterup',['--data',join(root,'manager'),'machines',...args],{env,encoding:'utf8'})
    const listing=machines('list')
    assert.ok(listing.includes(firstId)&&listing.includes(otherId))
    machines('drain',firstId,'--timeout','5')
    assert.deepEqual((await state()).paused,[firstId])
    machines('resume',firstId)
    await main.goto('about:blank')
    const stopped=once(service,'exit')
    service.kill()
    await stopped
    const restarted=launch('manager',['serve','--port','0'])
    url=await Promise.race([
      once(restarted.stdout,'data').then(([chunk])=>String(chunk).trim()),
      once(restarted,'exit').then(()=>{throw Error('Restart failed')})
    ])
    await main.goto(url)
    await button(main,'Manage computer').click()
    await main.getByText('Connected. Allowed to run checks for example/project.').waitFor()
    assert.equal((await state()).worker.id,otherId)
    assert.equal((await state()).workers.length,2)
    await main.getByLabel('Paired computer',{exact:true}).selectOption(firstId)
    await button(main,'Switch this project').waitFor()
    await button(main,'Remove computer').click()
    await button(main,'Confirm removal').click()
    await button(main,'Manage computer').click()
    await main.getByText('Connected. Allowed to run checks for example/project.').waitFor()
    assert.equal((await state()).workers.length,1)
    assert.equal((await (await api('status')).json()).allowed.worker,null)
    assert.equal((await state()).worker.id,otherId)
    console.log('Two workers passed enrollment, permission isolation, maintenance, restart and independent removal.')
  }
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
