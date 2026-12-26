/**
 * Run from the repository root with --live, a release build, a prepared image,
 * GH_TOKEN and one authorized private GITTERUP_PROJECT. Uses two temporary
 * profiles on the same host. Interrupts one machine check and runs another.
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

assert.deepEqual(process.argv.slice(2), ['--live'], 'Pass --live to interrupt a private test run')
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
// use this repository, so only check the two names created by this trial.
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
  for(let page=1; ;page++){
    const {runners}=await github('/actions/runners?per_page=100&page='+page)
    assert.ok(!runners.some(item=>item.name===job.name || item.id===job.runner_id),'Test runner still registered')
    if(runners.length<100)break
  }
}

try{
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
  launch(worker,'agent')
  const peer=await until('paired computer',async()=>{
    const s=await api()
    return s.worker?.online && s.worker.id
  },30)
  await api('projects/computers','POST',{previous:(await api()).allowed,next:{local:false,worker:peer}})
  const first=await api('remote/'+peer+'/check','POST')
  assert.equal(first.worker_id,peer)
  await until('prepared machine',async()=>{
    const job=(await api()).jobs[0]
    assert.ok(['checking','preparing','dispatching'].includes(job.stage),'Missed the dispatch window')
    return job.stage==='dispatching' && job.name===first.name
  },240)
  cut=true
  assert.equal(await readFile(marker,'utf8'),first.name)
  assert.ok(guests().includes(first.name))
  console.log('Traffic stopped after guest preparation')
  const blocked=await until('worker timeout and isolated cleanup',async()=>{
    const s=await api()
    assert.equal(s.jobs.length,1)
    assert.equal(s.occupancy[peer],s.project)
    return s.jobs[0].stage==='reconnect' && s
  },160)
  assert.ok(!blocked.worker.online && !existsSync(marker))
  assert.ok(!guests().includes(first.name))
  assert.equal(blocked.jobs[0].result,'error')
  assert.ok(blocked.jobs[0].run_id)
  console.log('Worker removed its guest while isolated. Manager retained the slot.')
  closeConnections()
  cut=false
  const recovered=await until('verified cleanup',async()=>{
    const s=await api()
    return s.worker.online && !s.occupancy[peer] && s
  },90)
  assert.equal(recovered.worker.id,peer)
  assert.equal(recovered.jobs.length,1)
  const original=recovered.jobs[0]
  assert.equal(original.name,first.name)
  assert.equal(original.cleanup,'clean')
  assert.equal(original.result,'error')
  await verify(original,'cancelled')
  console.log('Reconciled original run',original.run_id)
  const second=await api('remote/'+peer+'/check','POST')
  const done=await until('new machine check',async()=>{
    const s=await api()
    return s.jobs[0].finished && !s.occupancy[peer] && s
  },600)
  assert.equal(done.jobs.length,2)
  const last=done.jobs[0]
  assert.equal(last.name,second.name)
  assert.equal(last.worker_id,peer)
  assert.notEqual(last.run_id,original.run_id)
  assert.equal(last.result,'success')
  assert.equal(last.cleanup,'clean')
  assert.ok(!existsSync(marker) && !guests().includes(last.name))
  await verify(last,'success')
  console.log('Fresh check passed after reconnection',last.run_id)
  passed=true
}finally{
  cut=false
  if(!passed && api){
    // Restore communication and allow cleanup before stopping the test services.
    try{
      await until('safe shutdown',async()=>{
        const s=await api()
        return !Object.keys(s.occupancy).length && !existsSync(marker)
      },180)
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
