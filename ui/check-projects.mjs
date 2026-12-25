/**
 * Verify two saved organizations with two real dashboard tabs at phone
 * width. Uses a temporary database and fictional registrations. No GitHub calls.
 * Exit nonzero on a scope, authorization, status stream or layout mismatch.
 */
import assert from 'node:assert/strict'
import {spawn,execFileSync} from 'node:child_process'
import {once} from 'node:events'
import {mkdir,mkdtemp,writeFile,rm} from 'node:fs/promises'
import {join} from 'node:path'
import {tmpdir} from 'node:os'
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
const service=spawn('../target/debug/gitterup',['--data',root,'serve','--port','0'],{env})
let browser
try {
  const url=await Promise.race([
    once(service.stdout,'data').then(([chunk])=>String(chunk).trim()),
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
  await stale.close()
  // A pause and resume can land between two status stream updates.
  const before=(await (await request('status?project='+b)).json()).revision
  await second.reload()
  await second.getByText('Manager connected').waitFor()
  await button(second,'Pause').click()
  await button(first,'Resume').waitFor()
  await first.reload()
  await first.getByText('Manager connected').waitFor()
  await button(first,'Resume').waitFor()
  assert.ok(await button(first,'Git it up!').isDisabled())
  assert.equal((await request('jobs?project='+a,'POST')).status,409)
  assert.equal((await request('computers/missing/resume?project='+b,'POST')).status,409)
  await button(first,'Resume').click()
  await button(first,'Pause').waitFor()
  const resumed=await (await request('status?project='+b)).json()
  assert.deepEqual(resumed.paused,[])
  assert.ok(resumed.revision>=before+2)
  await button(second,'Pause').waitFor()
  assert.ok(await button(second,'Git it up!').isEnabled())
  const job={name:'demo',project:b,scenario:'check',stage:'finished',started:1,finished:2,sha:'',result:'success',cleanup:'clean'}
  execFileSync('sqlite3',[join(root,'jobs.sqlite'),"INSERT INTO jobs VALUES ('demo','app:1:1:22:example/beta','"+JSON.stringify(job)+"')"])
  await second.locator('summary').filter({hasText:'Machine check'}).waitFor()
  assert.equal(await first.locator('.eyebrow b').innerText(),'Alpha')
  assert.equal(await first.locator('summary').filter({hasText:'Machine check'}).count(),0)
  assert.equal(await second.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true)
  assert.equal((await (await request('status?project='+a)).json()).jobs.length,0)
  assert.equal((await (await request('status?project='+third)).json()).jobs.length,0)
  if(process.platform==='darwin'){
    assert.equal((await request('organizations/ANOTHER?project='+a,'POST')).status,409)
    assert.equal((await request('organizations/bad_name?project='+a,'POST')).status,409)
    const projects=[{name:'example/new',id:'44'}]
    await first.route('**/api/projects/available?*',r=>r.fulfill({json:projects}))
    let attempts=0
    await first.route('**/api/projects/connect?*',async r=>{
      assert.deepEqual(r.request().postDataJSON(),projects[0])
      attempts++
      await r.fulfill({json:{state:'missing',editor:'https://github.com/example/new/new/main',source:'example',file:'example.yml'}})
    })
    await button(first,'Manage projects').click()
    await button(first,'Find projects').click()
    await first.getByLabel('New project').selectOption('example/new')
    await button(first,'Connect project').click()
    await first.getByRole('heading',{name:'Add a machine check to example/new'}).waitFor()
    assert.equal(attempts,1)
    assert.equal(await first.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true)
    await button(first,'Close project settings').click()
    await button(first,'Add organization').click()
    await first.getByLabel('Organization name').fill('third')
    await button(first,'Prepare private link').click()
    const link=first.getByRole('link',{name:'Continue setup for third'})
    await link.waitFor()
    const setup=new URL(await link.getAttribute('href'))
    assert.equal(setup.hostname,'127.0.0.1')
    assert.equal(setup.search,'')
    const local=await fetch(setup)
    assert.equal(local.status,200)
    assert.match(await local.text(),/organizations\/third\/settings\/apps\/new/)
    assert.equal((await request('status?project=third/site')).status,403)
    assert.equal(await first.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true)
  }
  console.log('Two organizations passed · separate history, rejected requests, shared pause and guided setup')
}finally{
  await browser?.close()
  if(service.exitCode===null){service.kill();await once(service,'exit')}
  await rm(root,{recursive:true,force:true})
}
