/**
 * Run two real project builds on an idle, installed manager. Requires the path
 * to its private dashboard.url in GITTERUP_DASHBOARD and one authorized private
 * development project in GITTERUP_PROJECT. With --cancel-local, stop only the
 * new local build after both are running. With --either, ask the manager to
 * place both one-time checks. With --queue, also cancel a waiting request,
 * then queue and run a third build. Fail on a mismatch or timeout.
 */
import {chromium} from 'playwright'
import {readFile} from 'node:fs/promises'
import {setTimeout as delay} from 'node:timers/promises'
import assert from 'node:assert/strict'

const project=process.env.GITTERUP_PROJECT
const cancel=process.argv[2]==='--cancel-local'
const queue=process.argv[2]==='--queue'
const either=queue||process.argv[2]==='--either'
assert.ok(process.argv.length===2||(process.argv.length===3&&(cancel||either)))
assert.ok(project && !project.includes(',') && process.env.GITTERUP_DASHBOARD)
const url=new URL((await readFile(process.env.GITTERUP_DASHBOARD,'utf8')).trim())
assert.ok(url.protocol==='http:' && url.hostname==='127.0.0.1' && /^[a-f0-9]{32}$/.test(url.hash.slice(1)))
const status=async()=>{
  const res=await fetch(url.origin+'/api/status',{headers:{'X-GitterUp':url.hash.slice(1)},redirect:'error'})
  assert.ok(res.ok)
  const data=await res.json()
  assert.equal(data.project,project)
  return data
}
const initial=await status()
assert.deepEqual(initial.projects,[project])
assert.ok(initial.worker?.online && !initial.watch && !initial.paused.length)
assert.deepEqual(initial.allowed,{local:true,worker:initial.worker.id},'Allow both computers under Manage projects before testing.')
assert.deepEqual(initial.occupancy,{})
assert.ok(!initial.waiting && !initial.managerOnly && !initial.checksDisabled)
const env={...process.env}
for(const key of ['GH_TOKEN','GITHUB_TOKEN','GITTERUP_DASHBOARD'])delete env[key]
const browser=await chromium.launch({channel:env.BROWSER_CHANNEL||undefined,headless:true,env})
try{
  const button=(page,name)=>page.getByRole('button',{name,exact:true})
  const setup=async target=>{
    const page=await browser.newPage({viewport:{width:390,height:844}})
    page.setDefaultTimeout(12000)
    await page.goto(url.href)
    await page.getByText('Manager connected').waitFor()
    await page.getByLabel('Run on').selectOption(target)
    await button(page,'Project code').click()
    return page
  }
  const start=async(page,path)=>{
    await page.bringToFront()
    const remote=path.includes('/remote/')
    if(either)path='/api/either/'+initial.worker.id+'/project'
    assert.equal(await page.getByLabel('Run on').inputValue(),!either&&remote?'paired':'local')
    console.log('Starting',remote?'paired':'local')
    const result=page.waitForResponse(res=>new URL(res.url()).pathname===path && res.request().method()==='POST')
    if(either)await button(page,'Test project on either computer').click()
    else await page.getByRole('button',{name:/^(Test project|Run again)$/}).click()
    const response=await result
    assert.equal(response.status(),200)
    await button(page,'Stop check').waitFor()
    const fresh=await status()
    assert.equal(fresh.watch,null)
    const job=fresh.jobs.find(j=>!initial.jobs.some(old=>old.name===j.name) && (j.worker_id||null)===(remote?initial.worker.id:null))
    assert.ok(job,'Expected a new reservation for this computer')
    console.log('Confirmed',remote?'paired':'local')
    assert.equal(job.automatic,false)
    assert.equal(job.scenario,'project')
    assert.equal(job.project,project)
    return job
  }
  const local=await setup(either?'local':'paired'),paired=await setup(either?'local':'paired')
  const b=await start(paired,'/api/remote/'+initial.worker.id+'/project')
  if(!either){
    await local.bringToFront()
    await button(local,'Switch to this computer').click()
    assert.equal(await local.getByLabel('Run on').inputValue(),'local')
    const switched=await status()
    assert.deepEqual(switched.allowed,initial.allowed)
    assert.deepEqual(switched.jobs.filter(j=>!initial.jobs.some(old=>old.name===j.name)).map(j=>j.name),[b.name])
    assert.equal(switched.waiting,null)
    console.log('Switched away from a busy computer without changing permissions or starting work')
  }
  const a=await start(local,'/api/project-check')
  assert.equal(a.worker_id,null)
  assert.equal(b.worker_id,initial.worker.id)
  assert.notEqual(a.name,b.name)
  for(const [page,target] of [[local,'local'],[paired,'paired']]){
    await page.bringToFront()
    await page.reload()
    await button(page,'Stop check').waitFor()
    assert.equal(await page.getByLabel('Run on').inputValue(),target)
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
  }
  let request,cancelled
  if(queue){
    const add=async()=>{
      await paired.getByLabel('Allow either computer for this check').check()
      await button(paired,'Queue project tests').click()
      await button(paired,'Cancel request').waitFor()
      const data=await status()
      assert.ok(data.waiting?.local && data.waiting.worker===initial.worker.id)
      assert.equal(Object.keys(data.occupancy).length,2)
      return data.waiting
    }
    cancelled=await add()
    await paired.reload()
    await button(paired,'Cancel request').click()
    await button(paired,'Queue project tests').waitFor()
    assert.equal((await status()).waiting,null)
    request=await add()
    assert.notEqual(request.id,cancelled.id)
    console.log('Waiting request survived reload, cancelled and replaced')
  }
  let overlap=false
  const end=Date.now()+1100000
  while(Date.now()<end){
    const data=await status()
    const [x,y]=[a,b].map(job=>data.jobs.find(j=>j.name===job.name))
    assert.ok(x && y)
    if(!overlap && x.stage==='running' && y.stage==='running'){
      assert.ok(x.runner_id && y.runner_id && x.run_id && y.run_id)
      assert.notEqual(x.runner_id,y.runner_id)
      assert.notEqual(x.run_id,y.run_id)
      assert.equal(Object.keys(data.occupancy).length,2)
      overlap=true
      console.log('Both builds running',x.run_id,y.run_id)
      if(cancel){
        await local.bringToFront()
        const stop=local.waitForResponse(res=>new URL(res.url()).pathname==='/api/jobs/'+a.name+'/cancel')
        await button(local,'Stop check').click()
        assert.equal((await stop).status(),202)
      }
    }
    if(!overlap && (x.finished || y.finished))throw Error('One check ended before both were running')
    if(x.finished && y.finished){
      assert.ok(overlap)
      assert.equal(x.result,cancel?'cancelled':'success')
      assert.equal(y.result,'success')
      assert.ok(x.cleanup==='clean' && y.cleanup==='clean')
      if(queue){
        assert.equal(data.watch,null)
        assert.ok(!data.jobs.some(j=>j.waiting_id===cancelled.id))
        const promoted=data.jobs.filter(j=>j.waiting_id===request.id)
        assert.ok(promoted.length<=1)
        const third=promoted[0]
        if(!third?.finished){await delay(1200);continue}
        assert.equal(data.waiting,null)
        assert.equal(third.sha,request.sha)
        assert.equal(third.automatic,false)
        assert.equal(third.result,'success')
        assert.equal(third.cleanup,'clean')
        assert.ok(third.started>=(third.worker_id?y:x).finished)
        console.log('Third build passed after cleanup',third.run_id)
      }
      assert.deepEqual(data.occupancy,{})
      console.log('Both computers released',x.result,y.result)
      break
    }
    await delay(1200)
  }
  assert.ok(Date.now()<end,'Build timeout')
}finally{await browser.close()}
