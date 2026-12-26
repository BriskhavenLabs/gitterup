/**
 * Exercise an isolated, freshly started Compose manager with a temporary native
 * worker. Requires a disposable Compose project and a built debug binary.
 * Pass --live to dispatch one machine check on an authorized private project.
 * Fails on unexpected state, local execution, lost pairing, or failed cleanup.
 */
import {chromium} from 'playwright'
import {spawn,execFileSync} from 'node:child_process'
import {once} from 'node:events'
import {mkdtemp,rm,access} from 'node:fs/promises'
import {join} from 'node:path'
import {tmpdir} from 'node:os'
import assert from 'node:assert/strict'
import {setTimeout as wait} from 'node:timers/promises'

assert.ok(process.env.COMPOSE_PROJECT_NAME?.startsWith('gu-trial-'),'Use a disposable gu-trial- stack')
const live=process.argv.includes('--live')
const compose=(...args)=>execFileSync('docker',['compose',...args],{encoding:'utf8',stdio:['ignore','pipe','pipe']})
const root=await mkdtemp(join(tmpdir(),'gu-compose-'))
const env={PATH:process.env.PATH,HOME:process.env.HOME,TMPDIR:tmpdir()}
const launch=command=>spawn('../target/debug/gitterup',['--data',root,command],{env})
let browser,agent
const original=process.env.COMPOSE_PROJECT_NAME
let restored=false
async function dashboard(previous){
  for(let i=0;i<40;i++){
    try{
      const url=new URL(compose('exec','-T','manager','cat','/data/dashboard.url'))
      const headers={'X-GitterUp':url.hash.slice(1)}
      const api=(path,method='GET')=>fetch(url.origin+'/api/'+path,{headers,method})
      const state=await (await api('status')).json()
      if(state.container && state.managerOnly && (!previous || previous.url.hash!==url.hash))return {url,api,state}
    }catch{}
    await wait(500)
  }
  throw Error('Manager unavailable')
}
try{
  const first=await dashboard()
  assert.ok(!first.state.worker && !first.state.jobs.length && !first.state.watch)
  assert.equal(first.state.project,process.env.GITTERUP_PROJECT)
  assert.equal((await first.api('jobs','POST')).status,409)
  browser=await chromium.launch({headless:true,channel:process.env.BROWSER_CHANNEL||undefined,env})
  const page=await browser.newPage({viewport:{width:390,height:844}})
  page.setDefaultTimeout(20000)
  const button=name=>page.getByRole('button',{name,exact:true})
  await page.goto(first.url.href)
  await button('Add computer').click()
  assert.equal(await button('Git it up!').count(),0)
  await button('Create code').click()
  await page.locator('output').waitFor()
  const {pairing}=await (await first.api('status')).json()
  assert.equal(pairing.address,'127.0.0.1:5784')
  const enroll=launch('enroll')
  const done=once(enroll,'exit')
  enroll.stdin.end(JSON.stringify({name:'Test Mac',code:pairing.code,address:pairing.address}))
  await button('Confirm computer').click()
  assert.equal((await done)[0],0)
  agent=launch('agent')
  await page.getByText(/Connected. Allow this computer/).waitFor()
  const peer=(await (await first.api('status')).json()).worker.id
  assert.equal((await first.api('remote/'+peer+'/check','POST')).status,409)
  await button('Allow for this project').click()
  await page.getByText('Connected. Allowed to run checks for '+first.state.project+'.').waitFor()
  assert.equal((await first.api('remote/'+crypto.randomUUID()+'/check','POST')).status,409)
  assert.equal(await page.getByLabel('Run on').count(),0)
  assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
  console.log('Native worker connected. Local execution rejected.')
  if(live){
    await button('Git it up!').click()
    await button('Stop check').waitFor()
    await page.getByRole('heading',{name:/Your check passed|The check failed|Check interrupted|Cleanup needs attention/}).waitFor({timeout:500000})
    assert.equal(await page.locator('h1').innerText(),'Your check passed')
  }
  const before=await (await first.api('status')).json()
  if(live){
    const job=before.jobs[0]
    assert.equal(job.worker_id,before.worker.id)
    assert.equal(job.cleanup,'clean')
    assert.equal(job.result,'success')
    console.log('Passed and cleaned up',job.run_id)
  }
  const machines=(...args)=>compose('exec','-T','manager','gitterup','--data','/data','machines',...args)
  const id=before.worker.id
  assert.ok(machines('list').includes(id))
  const submit=on=>compose('exec','-T','manager','gitterup','--data','/data','run','--live','--on',on)
  assert.throws(()=>submit('local'),err=>String(err.stderr).includes('requires a paired computer'))
  assert.throws(()=>submit(crypto.randomUUID()),err=>String(err.stderr).includes('exact ID'))
  const exited=once(agent,'exit')
  agent.kill()
  await exited
  for(let i=0;i<60&&!machines('list').includes('offline');i++)await wait(250)
  assert.ok(machines('list').includes('offline'))
  assert.throws(()=>machines('drain',id,'--timeout','0'),error=>String(error.stderr).includes('Still paused'))
  assert.ok(machines('list').includes('paused'))
  agent=launch('agent')
  assert.ok(machines('drain',id,'--timeout','30').includes('drained and paused'))
  compose('restart','manager')
  const next=await dashboard(first)
  assert.equal((await first.api('status')).status,401)
  assert.equal(next.state.worker.id,before.worker.id)
  assert.deepEqual(next.state.paused,[id])
  for(let i=0;i<120&&!(await (await next.api("status")).json()).worker.online;i++)await wait(250)
  assert.ok((await (await next.api("status")).json()).worker.online)
  assert.throws(()=>submit('paired'),err=>String(err.stderr).includes('Resume this computer'))
  assert.deepEqual((await (await next.api('status')).json()).jobs,before.jobs)
  assert.ok(machines('resume',id).includes('resumed'))
  assert.ok(!machines('list').includes('paused'))
  console.log('Offline drain refused completion, reconnection drained, pause survived restart and resume worked.')
  assert.deepEqual(next.state.allowed,{local:false,worker:before.worker.id})
  assert.deepEqual(next.state.jobs,before.jobs)
  await page.goto(next.url.href)
  await page.reload()
  await button('Manage computer').click()
  await page.getByText('Connected. Allowed to run checks for '+first.state.project+'.').waitFor()
  console.log('Restart, credential rotation, history and reconnection passed.')
  if(process.argv.includes('--restore')){
    // Keep the archive in memory. It contains the private worker identity.
    compose('stop','manager')
    const backup=execFileSync('docker',['compose','run','--rm','-T','--no-deps','--entrypoint','tar','manager','-C','/data','--exclude=dashboard.url','--exclude=manager.lock','-cf','-','.'],{stdio:['ignore','pipe','pipe']})
    const fresh='gu-trial-'+crypto.randomUUID()
    process.env.COMPOSE_PROJECT_NAME=fresh
    restored=true
    compose('build','manager')
    execFileSync('docker',['compose','run','--rm','-T','--no-deps','--entrypoint','sh','manager','-ec','cd /data && test -z "$(ls -A)" && tar -xf -'],{input:backup,stdio:['pipe','ignore','pipe']})
    compose('up','-d','--no-build')
    const recovered=await dashboard(next)
    assert.equal(recovered.state.worker.id,before.worker.id)
    assert.deepEqual(recovered.state.allowed,before.allowed)
    assert.deepEqual(recovered.state.jobs,before.jobs)
    await page.goto(recovered.url.href)
    await page.reload()
    await button('Manage computer').click()
    await page.getByText('Connected. Allowed to run checks for '+first.state.project+'.').waitFor()
    console.log('Restored pairing and history on a fresh volume. Worker reconnected.')
  }
  await button('Remove computer').click()
  await button('Confirm removal').click()
  await button('Add computer').waitFor()
  console.log('Removal passed.')
}finally{
  await browser?.close()
  agent?.kill()
  if(restored){
    compose('down','--volumes','--rmi','local')
    process.env.COMPOSE_PROJECT_NAME=original
  }
  const busy=await access(join(root,'assigned-guest')).then(()=>true,()=>false)
  if(!busy)await rm(root,{recursive:true,force:true})
  else console.error('Keep worker state for cleanup at',root)
}
