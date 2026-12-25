/**
 * Verify a saved two-project installation with two real dashboard tabs at phone
 * width. Uses a temporary database and fictional registration. No GitHub calls.
 * Exit nonzero on a scope, authorization, status stream or layout mismatch.
 */
import assert from 'node:assert/strict'
import {spawn,execFileSync} from 'node:child_process'
import {once} from 'node:events'
import {mkdtemp,writeFile,rm} from 'node:fs/promises'
import {join} from 'node:path'
import {tmpdir} from 'node:os'
import {chromium} from 'playwright'

const root=await mkdtemp(join(tmpdir(),'gu-projects-'))
const env={...process.env}
for(const key of ['GH_TOKEN','GITHUB_TOKEN','GITTERUP_GH_USER','GITTERUP_PROJECT'])delete env[key]
const a='example/Alpha',b='example/beta'
const saved={app:{id:1,slug:'sample',owner:{login:'example'}},installation:1,project:b,additional:[a],ids:{[a]:11,[b]:22}}
await writeFile(join(root,'project.json'),JSON.stringify(saved))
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
  assert.deepEqual((await (await request('status')).json()).projects,[a,b])
  browser=await chromium.launch({channel:env.BROWSER_CHANNEL||undefined,headless:true,env})
  const context=await browser.newContext({viewport:{width:390,height:844}})
  const first=await context.newPage(),second=await context.newPage()
  for(const page of [first,second]){
    page.setDefaultTimeout(7000)
    await page.goto(url)
    await page.getByText('Manager connected').waitFor()
  }
  await second.getByRole('combobox',{name:'Project'}).selectOption(b)
  await second.locator('.eyebrow b').getByText('beta').waitFor()
  await second.getByText('Manager connected').waitFor()
  const button=(page,name)=>page.getByRole('button',{name,exact:true})
  await button(second,'Pause').click()
  await button(first,'Resume').waitFor()
  await first.reload()
  await first.getByText('Manager connected').waitFor()
  await button(first,'Resume').waitFor()
  assert.ok(await button(first,'Git it up!').isDisabled())
  assert.equal((await request('jobs?project='+a,'POST')).status,409)
  assert.equal((await request('computers/missing/resume?project='+b,'POST')).status,409)
  await button(first,'Resume').click()
  await button(second,'Pause').waitFor()
  assert.ok(await button(second,'Git it up!').isEnabled())
  const job={name:'demo',project:b,scenario:'check',stage:'finished',started:1,finished:2,sha:'',result:'success',cleanup:'clean'}
  execFileSync('sqlite3',[join(root,'jobs.sqlite'),"INSERT INTO jobs VALUES ('demo','example/beta','"+JSON.stringify(job)+"')"])
  await second.locator('summary').filter({hasText:'Machine check'}).waitFor()
  assert.equal(await first.locator('.eyebrow b').innerText(),'Alpha')
  assert.equal(await first.locator('summary').filter({hasText:'Machine check'}).count(),0)
  assert.equal(await second.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true)
  assert.equal((await (await request('status?project='+a)).json()).jobs.length,0)
  console.log('Two projects passed · independent tabs, live history, denied requests and phone layout')
}finally{
  await browser?.close()
  if(service.exitCode===null){service.kill();await once(service,'exit')}
  await rm(root,{recursive:true,force:true})
}
