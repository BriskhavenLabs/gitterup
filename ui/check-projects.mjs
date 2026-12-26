/**
 * Verify two saved organizations with two real dashboard tabs at phone
 * width. Uses a temporary database and fictional registrations. No GitHub calls.
 * Pass --profile on macOS to verify private links from a desktop manager.
 * Exit nonzero on a scope, authorization, status stream or layout mismatch.
 */
import assert from 'node:assert/strict'
import {spawn,execFileSync,spawnSync} from 'node:child_process'
import {once} from 'node:events'
import {mkdir,mkdtemp,readFile,writeFile,rm} from 'node:fs/promises'
import {join} from 'node:path'
import {tmpdir} from 'node:os'
import {setTimeout as delay} from 'node:timers/promises'
import {chromium} from 'playwright'

const root=await mkdtemp(join(tmpdir(),'gu-projects-'))
const env={...process.env}
for(const key of ['GH_TOKEN','GITHUB_TOKEN','GITTERUP_GH_USER','GITTERUP_PROJECT'])delete env[key]
const a='example/Alpha',b='example/beta'
const saved={app:{id:1,slug:'sample',owner:{login:'example'}},installation:1,project:b,additional:[a],ids:{[a]:11,[b]:22}}
await writeFile(join(root,'project.json'),JSON.stringify(saved))
const extra=join(root,'organizations','another')
await mkdir(extra,{recursive:true})
const third='another/Alpha'
await writeFile(join(extra,'project.json'),JSON.stringify({app:{id:2,slug:'other',owner:{login:'another'}},installation:2,project:third,ids:{[third]:33}}))
const desktop=process.argv.includes('--profile')
const service=spawn('../target/debug/gitterup',['--data',root,'serve','--port','0',...(desktop?['--desktop']:[])],{env})
let browser
try {
  async function dashboard(){
    if(!desktop)return once(service.stdout,'data').then(([chunk])=>String(chunk).trim())
    for(let i=0;i<100&&service.exitCode===null;i++){
      try{return await readFile(join(root,'dashboard.url'),'utf8')}
      catch(e){if(e.code!=='ENOENT')throw e}
      await delay(100)
    }
    throw Error('No desktop dashboard')
  }
  const url=await Promise.race([
    dashboard(),
    once(service,'exit').then(()=>{throw Error('Manager stopped')})
  ])
  const {origin,hash}=new URL(url)
  const request=(path,method='GET')=>fetch(origin+'/api/'+path,{method,headers:{'X-GitterUp':hash.slice(1)}})
  assert.equal((await request('jobs','POST')).status,400)
  assert.equal((await request('watch/off?project=example/other','POST')).status,403)
  assert.equal((await request('status?project='+a+'&project='+b)).status,400)
  assert.deepEqual((await (await request('status')).json()).projects,[third,a,b])
  browser=await chromium.launch({channel:env.BROWSER_CHANNEL||undefined,headless:true,env})
  const context=await browser.newContext({viewport:{width:390,height:844}})
  const first=await context.newPage(),second=await context.newPage()
  for(const page of [first,second]){
    page.setDefaultTimeout(7000)
    await page.goto(url)
    await page.getByText('Manager connected').waitFor()
  }
  await first.getByRole('combobox',{name:'Project'}).selectOption(a)
  await first.locator('.eyebrow').filter({hasText:'example'}).waitFor()
  await second.getByRole('combobox',{name:'Project'}).selectOption(b)
  await second.locator('.eyebrow b').getByText('beta').waitFor()
  await second.getByText('Manager connected').waitFor()
  const button=(page,name)=>page.getByRole('button',{name,exact:true})
  let scans=0
  await first.route('**/api/workflows*',route=>{
    assert.equal(new URL(route.request().url()).searchParams.get('project'),a)
    assert.equal(route.request().method(),'GET')
    scans++
    if(scans===1)return route.fulfill({status:409,body:'Check project access.'})
    return route.fulfill({json:{revision:'abcd1234',remaining:scans===2?1:0,
      migration:scans===2?{steps:[],blocked:true,forward:'',rollback:''}:
        {steps:['Add a separate workflow.'],blocked:false,forward:'new file',rollback:'remove file'},jobs:[
      {file:'build.yml',job:'verify',route:'ubuntu-latest',state:'Needs changes',reasons:['Review tools.']},
      {file:'other.yml',job:'deploy',route:'windows-latest',state:'Unsupported',reasons:['Keep this route.']}
    ]}})
  })
  await first.getByText('Which builds can run here?').click()
  assert.equal(scans,0)
  await button(first,'Review workflows').click()
  await first.getByText('Check project access.').waitFor()
  await button(first,'Review workflows').click()
  await first.getByText('Keep this route.').waitFor()
  await first.getByText(/Partial review/).waitFor()
  await first.getByText('Manual review needed').waitFor()
  assert.equal(await first.getByText('Preview changes and rollback').count(),0)
  await button(first,'Review again').click()
  await first.getByText('Preview changes and rollback').click()
  assert.equal(await first.getByLabel('Proposed changes').inputValue(),'new file')
  assert.equal(await first.getByLabel('Rollback',{exact:true}).inputValue(),'remove file')
  assert.equal(scans,3)
  assert.ok(await first.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
  await first.getByText('Which builds can run here?').click()
  const stale=await context.newPage()
  stale.setDefaultTimeout(5000)
  await stale.goto(url)
  await stale.getByText('Manager connected').waitFor()
  await stale.getByRole('combobox',{name:'Project'}).selectOption(a)
  await stale.locator('.eyebrow b').getByText('Alpha').waitFor()
  await stale.getByText('Manager connected').waitFor()
  await button(first,'Manage projects').click()
  await button(first,'Turn off project checks').click()
  await first.getByText(/Checks are off for example/).waitFor()
  await stale.getByText(/Checks are off for example/).waitFor()
  assert.ok(await button(stale,'Git it up!').isDisabled())
  assert.equal((await request('jobs?project='+a,'POST')).status,409)
  assert.equal((await request('watch/queue-local?project='+a,'POST')).status,409)
  assert.ok(await button(second,'Git it up!').isEnabled())
  await first.reload()
  await first.getByText('Manager connected').waitFor()
  await button(first,'Manage projects').click()
  await button(first,'Allow checks').click()
  await stale.getByText(/Checks are off for example/).waitFor({state:'detached'})
  assert.ok(await button(stale,'Git it up!').isEnabled())
  await button(stale,'Manage projects').click()
  await button(first,'Manage projects').click()
  await first.getByRole('checkbox',{name:'This computer'}).uncheck()
  await button(first,'Save computers').click()
  await stale.getByText(/Computer settings changed/).waitFor()
  await first.getByRole('heading',{name:'Computer not allowed'}).waitFor()
  assert.ok(await button(first,'Git it up!').isDisabled())
  assert.equal((await request('jobs?project='+a,'POST')).status,409)
  assert.equal((await request('watch/local?project='+a,'POST')).status,409)
  assert.ok(await button(second,'Git it up!').isEnabled())
  await button(first,'Manage projects').click()
  await first.getByRole('checkbox',{name:'This computer'}).check()
  await button(first,'Save computers').click()
  await button(first,'Manage projects').waitFor()
  await stale.close()
  // A pause and resume can land between two status stream updates.
  const before=(await (await request('status?project='+b)).json()).revision
  await second.reload()
  await second.getByText('Manager connected').waitFor()
  await button(second,'Pause').click()
  await second.getByText('Pause this computer for all projects?').waitFor()
  await button(second,'Cancel').click()
  assert.deepEqual((await (await request('status?project='+b)).json()).paused,[])
  await button(second,'Pause').click()
  await button(second,'Confirm pause').click()
  await button(first,'Resume').waitFor()
  await first.reload()
  await first.getByText('Manager connected').waitFor()
  await button(first,'Resume').waitFor()
  assert.ok(await button(first,'Git it up!').isDisabled())
  assert.equal((await request('jobs?project='+a,'POST')).status,409)
  assert.equal((await request('computers/missing/resume?project='+b,'POST')).status,409)
  await first.getByText(/Idle. No check cleanup pending/).waitFor()
  await button(second,'Resume').click()
  await button(second,'Confirm resume').waitFor()
  await button(first,'Resume').click()
  await button(first,'Confirm resume').click()
  await button(first,'Pause').waitFor()
  const resumed=await (await request('status?project='+b)).json()
  assert.deepEqual(resumed.paused,[])
  assert.ok(resumed.revision>=before+2)
  await button(second,'Pause').waitFor()
  assert.equal(await button(second,'Confirm resume').count(),0)
  assert.ok(await button(second,'Git it up!').isEnabled())
  const job={name:'demo',project:b,scenario:'check',stage:'finished',started:1,finished:2,sha:'',result:'success',cleanup:'clean'}
  execFileSync('sqlite3',[join(root,'jobs.sqlite'),"INSERT INTO jobs VALUES ('demo','app:1:1:22:example/beta','"+JSON.stringify(job)+"')"])
  await second.locator('summary').filter({hasText:'Machine check'}).waitFor()
  assert.equal(await first.locator('.eyebrow b').innerText(),'Alpha')
  assert.equal(await first.locator('summary').filter({hasText:'Machine check'}).count(),0)
  assert.equal(await second.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true)
  assert.equal((await (await request('status?project='+a)).json()).jobs.length,0)
  assert.equal((await (await request('status?project='+third)).json()).jobs.length,0)
  // A machine diagnostic must not mask a failure of the project's tests.
  // Keep the local machine paused while the synthetic request is in the queue.
  const snapshot=async()=>await (await request('status?project='+a)).json()
  const db=sql=>execFileSync('sqlite3',['-cmd','.timeout 4000',join(root,'jobs.sqlite'),sql])
  const failed={...job,name:'failed-code',scenario:'project',result:'failure',detail:'private-project-detail'}
  db(`BEGIN;
      INSERT INTO jobs VALUES('failed-code','app:1:1:22:example/beta','${JSON.stringify(failed)}');
      INSERT INTO jobs VALUES('later-machine','app:1:1:22:example/beta','${JSON.stringify({...job,name:'later-machine'})}');
      INSERT INTO jobs VALUES('previous','app:1:9:22:example/beta','${JSON.stringify({...failed,name:'previous',result:'success'})}');
      INSERT INTO paused VALUES ('local');
      INSERT INTO waiting VALUES ('app:2:2:33:another/Alpha','${JSON.stringify({id:'00000000-0000-4000-8000-000000000099',scenario:'check',worker:null,local:true,branch:'main',sha:'private-revision',repo:33,requested:1})}');
      COMMIT;`)
  const overview=first.getByRole('region',{name:'Project overview'})
  await overview.getByText('2 need attention').waitFor()
  // A pause stops polling, so the dashboard must see this before any scan.
  const schedule={queue:false,either:false,version:'00000000-0000-4000-8000-000000000123',repo:11,branch:'main',worker:null,computer:'This computer',sha:'private-revision',warning:null}
  db(`INSERT INTO watches VALUES('app:1:1:11:example/Alpha','${JSON.stringify(schedule)}')`)
  const stalled='Automatic checks · Waiting for a paused computer to resume'
  await first.locator('p[role=status]').filter({hasText:stalled}).waitFor()
  await overview.getByRole('button',{name:'3 need attention'}).click()
  await overview.getByText(stalled).waitFor()
  assert.equal(await first.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true)
  await overview.getByRole('button',{name:'Hide'}).click()
  const alerts=()=>spawnSync('../target/debug/gitterup',['--data',root,'--selected',a,'alerts','--check'],{encoding:'utf8',env})
  if(desktop){
    const report=alerts()
    assert.equal(report.status,3,report.stderr)
    assert.match(report.stdout,/Waiting for a paused computer to resume/)
    assert.doesNotMatch(report.stdout,/private-revision|beta/)
  }
  db("DELETE FROM watches WHERE project='app:1:1:11:example/Alpha'")
  await overview.getByText('2 need attention').waitFor()
  assert.equal(await first.getByText(stalled).count(),0)
  if(desktop)assert.equal(alerts().status,0)
  await overview.getByText('1 waiting').waitFor()
  await button(first,'Resume').click()
  await first.getByText('1 waiting check can use this computer.').waitFor()
  await button(first,'Cancel').click()
  await overview.getByRole('button',{name:'2 need attention'}).click()
  assert.deepEqual(await overview.locator('button.row .name').allTextContents(),[third,b])
  await overview.getByRole('button',{name:'Hide'}).click()
  await overview.getByRole('button',{name:/View all/}).click()
  const rows=overview.locator('button.row')
  assert.deepEqual(await rows.locator('.name').allTextContents(),[third,a,b])
  await overview.getByText(/This computer is paused/).waitFor()
  await overview.getByText('Last project test · Failed').waitFor()
  assert.doesNotMatch(JSON.stringify(await snapshot()),/private-project-detail|private-revision|failed-code/)
  assert.ok(await first.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
  if(process.env.CAPTURE_DIR)await overview.screenshot({path:join(process.env.CAPTURE_DIR,'overview.png')})
  const filter=overview.getByLabel('Show projects')
  await filter.selectOption('Waiting')
  assert.deepEqual(await rows.locator('.name').allTextContents(),[third])
  await filter.selectOption('All')
  const search=overview.getByRole('searchbox')
  await search.fill('ALPHA')
  assert.deepEqual(await rows.locator('.name').allTextContents(),[third,a])
  await search.clear()
  db(`BEGIN;
      DELETE FROM waiting;
      DELETE FROM paused;
      INSERT INTO jobs VALUES('active','app:2:2:33:another/Alpha','${JSON.stringify({...job,project:third,name:'active',stage:'running',result:null,finished:null,cleanup:'pending'})}');
      COMMIT;`)
  await overview.getByText('Running · This computer').waitFor()
  await overview.getByText('1 needs attention').waitFor()
  await filter.selectOption('Active')
  assert.deepEqual(await rows.locator('.name').allTextContents(),[third])
  db("UPDATE jobs SET body=json_set(body,'$.stage','releasing') WHERE name='active'")
  await overview.getByText('Machine removed. Waiting for GitHub to release the runner · This computer').waitFor()
  assert.equal(await first.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true)
  db("UPDATE jobs SET body=json_set(body,'$.cleanup','blocked','$.stage','attention','$.finished',4,'$.result','success') WHERE name='active'")
  await overview.getByText('No projects match this view.').waitFor()
  await filter.selectOption('Needs attention')
  await overview.getByText('Cleanup needs attention · This computer').waitFor()
  await overview.getByText('2 need attention').waitFor()
  await overview.getByText('1 active').waitFor({state:'detached'})
  await filter.selectOption('All')
  await first.setViewportSize({width:1100,height:900})
  assert.ok(await first.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
  if(process.env.CAPTURE_DIR)await overview.screenshot({path:join(process.env.CAPTURE_DIR,'overview-wide.png')})
  await first.setViewportSize({width:390,height:844})
  db("DELETE FROM jobs WHERE name='active'")
  await overview.getByText('1 needs attention').waitFor()
  await filter.selectOption('Needs attention')
  assert.deepEqual(await rows.locator('.name').allTextContents(),[b])
  await rows.first().click()
  await first.getByRole('heading',{name:'The check failed'}).waitFor()
  assert.equal(await first.getByRole('combobox',{name:'Project'}).inputValue(),b)
  await first.getByRole('combobox',{name:'Project'}).selectOption(a)
  await first.locator('.eyebrow b').getByText('Alpha').waitFor()
  await first.getByText('Manager connected').waitFor()
  if(process.platform==='darwin'){
    assert.equal((await request('organizations/ANOTHER/link?project='+a,'POST')).status,409)
    assert.equal((await request('organizations/bad_name/link?project='+a,'POST')).status,409)
    const candidate={name:'another/new',id:'9007199254740993'}
    const scopes=[]
    let resume
    const delayed=new Promise(resolve=>{resume=resolve})
    const source=r=>new URL(r.request().url()).searchParams.get('project')
    await first.route('**/api/projects/available?*',async r=>{
      scopes.push(source(r))
      if(source(r)===third){
        if(scopes.filter(value=>value===third).length===1){
          await delayed
          return r.fulfill({status:503,body:'Account unavailable'})
        }
        return r.fulfill({json:[candidate]})
      }
      return r.fulfill({json:[{name:'example/z',id:'44'},{name:'example/C',id:'45'}]})
    })
    let attempts=0
    await first.route('**/api/projects/connect?*',async r=>{
      assert.equal(source(r),third)
      assert.deepEqual(r.request().postDataJSON(),candidate)
      attempts++
      await r.fulfill({json:{state:'missing',editor:'https://github.com/another/new/new/main',source:'example',file:'example.yml'}})
    })
    await button(first,'Manage projects').click()
    await button(first,'Find projects').click()
    await first.getByText('Working…',{exact:true}).waitFor()
    const picker=first.getByRole('combobox',{name:'New project'})
    assert.equal(await picker.count(),0)
    resume()
    await first.getByText(/Could not load another/).waitFor()
    assert.deepEqual(scopes.sort(),[third,a])
    assert.deepEqual(await picker.locator('option').allTextContents(),['Choose a project','example/C','example/z'])
    await button(first,'Refresh projects').click()
    await picker.waitFor()
    assert.deepEqual(await picker.locator('option').allTextContents(),['Choose a project',candidate.name,'example/C','example/z'])
    const search=first.getByLabel('Search by account or project')
    await search.fill('OTHER/N')
    await picker.selectOption(candidate.name)
    await button(first,'Connect project').click()
    await first.getByRole('heading',{name:'Add a machine check to another/new'}).waitFor()
    await button(first,'Check again').click()
    await button(first,'Check again').waitFor()
    assert.equal(await first.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true)
    await search.fill('absent')
    await first.getByText(/No matching projects/).waitFor()
    await search.clear()
    assert.equal(await picker.inputValue(),'')
    assert.equal(await button(first,'Check again').count(),0)
    assert.equal(attempts,2)
    await button(first,'Close project settings').click()
    await button(first,'Add organization').click()
    await first.getByLabel('Organization name').fill('third')
    let setup
    if(desktop){
      // Never invoke the default browser in this trial.
      await first.route('**/api/organizations/third?*',r=>r.abort())
      await first.evaluate(()=>Object.defineProperty(navigator,'clipboard',{value:{writeText:async value=>{window.copied=value}}}))
      await button(first,'Use another browser').click()
      await button(first,'Copy setup link').click()
      await button(first,'Link copied').waitFor()
      setup=new URL(await first.evaluate(()=>window.copied))
      assert.equal((await request('organizations/fourth/link?project='+a,'POST')).status,409)
      await first.getByLabel('Organization name').fill('fourth')
      assert.equal(await button(first,'Link copied').count(),0)
    }else{
      await button(first,'Prepare private link').click()
      const link=first.getByRole('link',{name:'Continue setup for third'})
      await link.waitFor()
      setup=new URL(await link.getAttribute('href'))
    }
    assert.equal(setup.hostname,'127.0.0.1')
    assert.equal(setup.search,'')
    const local=await fetch(setup)
    assert.equal(local.status,200)
    assert.match(await local.text(),/organizations\/third\/settings\/apps\/new/)
    assert.equal((await request('status?project=third/site')).status,403)
    assert.equal(await first.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true)
  }
  console.log('Two organizations passed · activity, search, waiting, separate history and access controls')
}finally{
  await browser?.close()
  if(service.exitCode===null && service.signalCode===null){service.kill();await once(service,'exit')}
  await rm(root,{recursive:true,force:true})
}
