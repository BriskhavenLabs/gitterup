/**
 * Run from the repository root with --live, a release build, a prepared image,
 * GH_TOKEN and one authorized private GITTERUP_PROJECT. Uses two temporary
 * profiles on the same host. Interrupts one machine check and runs another.
 * Use --before-preparation to reconnect before creating a single guest instead.
 * Add --during-build for a trusted project with tests lasting at least a minute.
 * This interrupts a running project check and then runs the project again.
 * Use --worker-crash instead to kill only the temporary worker during project
 * tests, then start it from its saved profile and verify cleanup and reuse.
 * Exits nonzero on failure and preserves the private profiles for recovery.
 */
import assert from 'node:assert/strict'
import {spawn, spawnSync} from 'node:child_process'
import {once} from 'node:events'
import {existsSync} from 'node:fs'
import {mkdtemp, readFile, rm} from 'node:fs/promises'
import {createConnection, createServer} from 'node:net'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {setTimeout as sleep} from 'node:timers/promises'

const before=process.argv[3]==='--before-preparation'
const crash=process.argv[3]==='--worker-crash'
const active=crash || process.argv[3]==='--during-build'
assert.ok(process.argv[2]==='--live' && (process.argv.length===3 || (process.argv.length===4 && (before || active))),
  'Pass --live and optionally --before-preparation, --during-build or --worker-crash')
const kind=active?'project':'check'
const {GH_TOKEN,GITTERUP_PROJECT}=process.env
assert.ok(GH_TOKEN && /^[\w.-]+\/[\w.-]+$/.test(GITTERUP_PROJECT || ''), 'Provide one test project and credential')
const bin='target/release/gitterup'
const env=Object.fromEntries(['HOME','PATH','LIMA_HOME','GITTERUP_IMAGE','TMPDIR','USER','LANG']
  .filter(key=>process.env[key]).map(key=>[key,process.env[key]]))
const host='127.0.0.1'
const root=await mkdtemp(join(tmpdir(),'gu-outage-'))
const worker=join(root,'worker')
const manager=join(root,'manager')
const marker=join(worker,'assigned-guest')
const processes=[]
const sockets=new Set()
let cut=false, passed=false, api, managerPort
// Relay opaque bytes only. During the outage both endpoints keep their sockets
// open until their own timers expire. Never replay discarded messages.
const relay=createServer(client=>{
  const upstream=createConnection({host,port:managerPort})
  for(const [source,destination] of [[client,upstream],[upstream,client]]){
    sockets.add(source)
    source.on('data',bytes=>{if(!cut)destination.write(bytes)})
    source.on('error',()=>source.destroy())
    source.on('close',()=>{sockets.delete(source);destination.destroy()})
  }
})
async function listen(server){
  server.listen(0,host)
  await once(server,'listening')
  return server.address().port
}
function closeConnections(){
  for(const socket of sockets)socket.destroy()
}
function run(program,args,input){
  const result=spawnSync(program,args,{input,env,stdio:['pipe','pipe','ignore']})
  assert.equal(result.status,0,'Local command failed: '+program)
  return result.stdout.toString()
}
function launch(dir,...args){
  const child=spawn(bin,['--data',dir,...args],{
    env:dir===manager?{...env,GH_TOKEN,GITTERUP_PROJECT}:env,
    stdio:'ignore'
  })
  processes.push(child)
  return child
}
async function until(label,read,seconds){
  const end=Date.now()+seconds*1000
  do {
    assert.ok(processes.every(p=>p.exitCode===null && !p.signalCode),'Service stopped')
    const value=await read()
    if(value)return value
    await sleep(150)
  }while(Date.now()<end)
  throw Error('Timed out waiting for '+label)
}
function guests(){
  return run('limactl',['list','--format','{{.Name}}']).trim().split(/\s+/)
}
// Cross-check the manager's history against GitHub. Other installations may
// use this repository, so only check the names created by this trial.
async function github(path){
  const response=await fetch('https://api.github.com/repos/'+GITTERUP_PROJECT+path,{
    redirect:'error',signal:AbortSignal.timeout(15000),
    headers:{Authorization:'Bearer '+GH_TOKEN,'User-Agent':'gitterup-live-check'}
  })
  assert.ok(response.ok,'GitHub verification failed: '+response.status)
  return response.json()
}
async function verify(job,expected){
  const run=await until('GitHub result',async()=>{
    const value=await github('/actions/runs/'+job.run_id)
    if(value.status==='completed')return value
    await sleep(2000)
  },90)
  assert.equal(run.display_title,'GitterUp '+job.name)
  assert.equal(run.head_sha,job.sha)
  assert.equal(run.run_attempt,1)
  assert.equal(run.conclusion,expected)
  assert.equal(run.event,'workflow_dispatch')
  const jobs=await github('/actions/runs/'+run.id+'/attempts/1/jobs')
  assert.equal(jobs.total_count,1)
  if(active || expected==='success'){
    assert.equal(jobs.jobs[0].runner_name,job.name)
    assert.equal(jobs.jobs[0].runner_id,job.runner_id)
  }
  if(active)assert.ok(jobs.jobs[0].steps.some(step=>step.name==='Run project tests'&&step.started_at&&step.conclusion!=='skipped'))
  for(let page=1; ;page++){
    const {runners}=await github('/actions/runners?per_page=100&page='+page)
    assert.ok(!runners.some(item=>item.name===job.name || item.id===job.runner_id),'Test runner still registered')
    if(runners.length<100)break
  }
}

// A second dispatch can have a new run ID even when the original has one
// attempt. Count all matching tickets on each revision after recovery.
async function verifyDispatches(jobs){
  for(const sha of new Set(jobs.map(j=>j.sha))){
    const runs=[]
    for(let page=1; ;page++){
      const response=await github('/actions/runs?event=workflow_dispatch&head_sha='+encodeURIComponent(sha)+'&per_page=100&page='+page)
      assert.ok(response.total_count<=1000,'Too many runs to verify every ticket on this revision')
      runs.push(...response.workflow_runs)
      if(runs.length>=response.total_count){
        assert.equal(new Set(runs.map(r=>r.id)).size,response.total_count)
        break
      }
      assert.equal(response.workflow_runs.length,100,'Incomplete GitHub run list')
    }
    for(const job of jobs.filter(j=>j.sha===sha)){
      assert.deepEqual(runs.filter(r=>r.display_title==='GitterUp '+job.name).map(r=>r.id),[job.run_id])
    }
  }
}

// Drop the original session while access is being checked. The worker retries
// after three seconds, so the manager must keep the same reservation alive.
async function reconnectBeforePreparation(first,peer){
  assert.equal(first.stage,'checking')
  closeConnections()
  await until('offline before preparation',async()=>{
    const s=await api()
    assert.equal(s.jobs.length,1)
    assert.equal(s.jobs[0].name,first.name)
    assert.equal(s.jobs[0].stage,'checking')
    assert.equal(s.occupancy[peer],s.project)
    assert.ok(!s.jobs[0].run_id && !existsSync(marker))
    return !s.worker.online
  },5)
  console.log('Worker disconnected before preparation. Reservation retained.')
  const done=await until('one check after reconnection',async()=>{
    const s=await api()
    assert.equal(s.jobs.length,1)
    assert.equal(s.jobs[0].name,first.name)
    return s.jobs[0].finished && !s.occupancy[peer] && s
  },600)
  const job=done.jobs[0]
  assert.ok(done.worker.online && done.worker.id===peer && job.worker_id===peer)
  assert.equal(job.result,'success')
  assert.equal(job.cleanup,'clean')
  assert.ok(!existsSync(marker) && !guests().includes(job.name))
  await verify(job,'success')
  await verifyDispatches([job])
  console.log('One successful dispatch after reconnection. Cleanup verified.',job.run_id)
}

async function trial(){
  const project=await github('')
  assert.ok(project.private && !project.fork && !project.archived,'Choose an active private test project')

  const probe=createServer()
  managerPort=await listen(probe)
  await new Promise(resolve=>probe.close(resolve))
  const relayPort=await listen(relay)
  const identity=JSON.parse(run(bin,['--data',manager,'invite','--listen',host+':'+managerPort,'--name','Lab worker']))
  identity.address=host+':'+relayPort
  run(bin,['--data',worker,'join'],JSON.stringify(identity))
  launch(manager,'serve','--desktop','--manager-only','--port','0')
  const address=join(manager,'dashboard.url')
  await until('local dashboard',()=>existsSync(address),10)
  const url=new URL(await readFile(address,'utf8'))
  api=async (path='status',method='GET',body)=>{
    const response=await fetch(url.origin+'/api/'+path,{
      method,body:JSON.stringify(body),headers:{'X-GitterUp':url.hash.slice(1),'Content-Type':'application/json'},signal:AbortSignal.timeout(5000)
    })
    assert.ok(response.ok,'Dashboard request failed: '+response.status)
    return response.status===204?null:response.json()
  }
  const agent=launch(worker,'agent')
  const peer=await until('paired computer',async()=>{
    const s=await api()
    return s.worker?.online && s.worker.id
  },30)
  await api('projects/computers','POST',{previous:(await api()).allowed,next:{local:false,worker:peer}})
  const first=await api('remote/'+peer+'/'+kind,'POST')
  assert.equal(first.worker_id,peer)
  if(before)return reconnectBeforePreparation(first,peer)
  const started=await until(active?'project tests running':'prepared machine',async()=>{
    const job=(await api()).jobs[0]
    assert.equal(job.name,first.name)
    if(active){
      assert.ok(!job.finished,'Check ended before the project test step was observed')
      return job.stage==='running' && job.step_name==='Run project tests' && job
    }
    assert.ok(['checking','preparing','dispatching'].includes(job.stage),'Missed the dispatch window')
    return job.stage==='dispatching' && job
  },300)
  cut=!crash
  assert.equal(await readFile(marker,'utf8'),first.name)
  assert.ok(guests().includes(first.name))
  if(active)assert.ok(started.run_id && started.runner_id)
  if(crash){
    // Kill only this trial's child. The agent cannot run shutdown handlers.
    const exited=once(agent,'exit')
    assert.ok(agent.kill('SIGKILL'))
    assert.deepEqual(await exited,[null,'SIGKILL'])
    processes.splice(processes.indexOf(agent),1)
    try{
      await until('lost worker with a reserved slot',async()=>{
        const s=await api()
        assert.equal(s.jobs.length,1)
        assert.equal(s.jobs[0].run_id,started.run_id)
        assert.equal(s.occupancy[peer],s.project)
        return !s.worker.online
      },15)
      assert.equal(await readFile(marker,'utf8'),first.name)
      assert.ok(guests().includes(first.name))
      console.log('Temporary worker stopped during project tests. Guest and reservation still present.')
    }finally{
      launch(worker,'agent')
    }
    await until('restart with the original pairing',async()=>{
      const s=await api()
      assert.equal(s.worker.id,peer)
      assert.equal(s.jobs.length,1)
      assert.equal(s.jobs[0].run_id,started.run_id)
      if(!s.worker.online){
        assert.equal(s.occupancy[peer],s.project)
        return false
      }
      assert.ok(!existsSync(marker) && !guests().includes(first.name))
      return true
    },120)
    console.log('Restarted worker removed its guest before reporting ready.')
  }else{
    console.log(active?'Traffic stopped during project tests':'Traffic stopped after guest preparation')
    const blocked=await until('worker timeout and isolated cleanup',async()=>{
      const s=await api()
      assert.equal(s.jobs.length,1)
      assert.equal(s.occupancy[peer],s.project)
      assert.equal(s.jobs[0].name,first.name)
      if(active)assert.equal(s.jobs[0].run_id,started.run_id)
      assert.notEqual(s.jobs[0].stage,'attention','Runner cleanup needs review')
      return s.jobs[0].stage==='reconnect' && !existsSync(marker) && s
    },active?540:160)
    assert.ok(!blocked.worker.online && !existsSync(marker))
    assert.ok(!guests().includes(first.name))
    assert.equal(blocked.jobs[0].result,'error')
    assert.ok(blocked.jobs[0].run_id)
    console.log('Worker removed its guest while isolated. Manager retained the slot.')
    closeConnections()
    cut=false
  }
  const recovered=await until('verified cleanup',async()=>{
    const s=await api()
    return s.worker.online && !s.occupancy[peer] && s
  },crash?540:90)
  assert.equal(recovered.worker.id,peer)
  assert.equal(recovered.jobs.length,1)
  const original=recovered.jobs[0]
  assert.equal(original.name,first.name)
  assert.equal(original.cleanup,'clean')
  assert.equal(original.result,'error')
  await verify(original,'cancelled')
  console.log('Reconciled original run',original.run_id)
  const second=await api('remote/'+peer+'/'+kind,'POST')
  const done=await until('new '+kind+' check',async()=>{
    const s=await api()
    return s.jobs[0].finished && !s.occupancy[peer] && s
  },active?1200:600)
  assert.equal(done.jobs.length,2)
  const last=done.jobs[0]
  assert.equal(last.name,second.name)
  assert.equal(last.worker_id,peer)
  assert.notEqual(last.run_id,original.run_id)
  assert.equal(last.result,'success')
  assert.equal(last.cleanup,'clean')
  assert.ok(!existsSync(marker) && !guests().includes(last.name))
  await verify(last,'success')
  await verifyDispatches([original,last])
  assert.deepEqual((await api()).jobs.map(j=>j.name),[last.name,original.name])
  console.log('Fresh check passed after reconnection',last.run_id)
}

try{
  await trial()
  passed=true
}finally{
  cut=false
  if(!passed && api){
    // Discard broken relay connections so a new session can confirm cleanup.
    closeConnections()
    try{
      await until('safe shutdown',async()=>{
        const s=await api()
        return !Object.keys(s.occupancy).length && !existsSync(marker)
      },540)
    }catch{console.error('Review cleanup before using this worker again.')}
  }
  for(const child of processes.reverse()){
    if(child.exitCode===null && !child.signalCode){
      const exited=once(child,'exit')
      child.kill()
      await exited
    }
  }
  closeConnections()
  relay.close()
  if(passed)await rm(root,{recursive:true})
  else console.error('Private test profiles retained at',root)
}
