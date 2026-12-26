/**
 * Exercise a private machine or project check through the real local UI in a headless browser.
 * Requires a built binary, GH_TOKEN, GITTERUP_PROJECT and GITTERUP_IMAGE.
 * Exits nonzero on a manager, authorization, layout or check failure.
 */
import { chromium } from 'playwright'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdtemp } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import assert from 'node:assert/strict'
const project = process.argv[2] === '--project'
assert.ok(process.argv.length === 2 || (project && process.argv.length === 3), 'Expected no arguments or --project')
const activeMode = project ? 'Project code' : 'This computer'
const root = await mkdtemp(join(tmpdir(), 'gu-live-'))
const service = spawn('../target/debug/gitterup', ['--data',root,'serve','--port','0'], {stdio:['ignore','pipe','inherit']})
let browser
try {
  const url = String(await Promise.race([once(service.stdout,'data').then(([bytes])=>bytes),once(service,'exit').then(()=>{throw Error('Manager exited')})])).trim()
  const origin = new URL(url).origin
  const auth = {'X-GitterUp':new URL(url).hash.slice(1)}
  assert.equal((await fetch(origin+'/api/status')).status,401)
  assert.equal((await fetch(origin+'/api/jobs',{method:'POST',headers:{...auth,Origin:'https://example.invalid'}})).status,403)
  const env = {...process.env}
  delete env.GH_TOKEN
  delete env.GITHUB_TOKEN
  browser = await chromium.launch({channel:process.env.BROWSER_CHANNEL||undefined,headless:true,env})
  const page = await browser.newPage({viewport:{width:1100,height:820}})
  page.setDefaultTimeout(12000)
  await page.goto(url)
  await page.getByText('Manager connected').waitFor()
  await page.screenshot({path:join(root,'start.png')})
  console.log(root)
  const mode = (view,name) => view.getByRole('button',{name,exact:true})
  if(process.env.GITTERUP_PROJECT.includes(',')){
    assert.equal(await page.getByRole('combobox',{name:'Project'}).inputValue(),process.env.GITTERUP_PROJECT.split(',')[0])
  }
  await mode(page,'Project code').click()
  await mode(page,'Test project').waitFor()
  await mode(page,'This computer').click()
  await mode(page,'Git it up!').waitFor()
  await mode(page,activeMode).click()
  await mode(page,project?'Test project':'Git it up!').click()
  await page.getByRole('button',{name:'Stop check'}).waitFor()
  const names=process.env.GITTERUP_PROJECT.split(',')
  const scope=names.length>1?'?project='+encodeURIComponent(names[0]):''
  assert.equal((await fetch(origin+'/api/jobs'+scope,{method:'POST',headers:auth})).status,409)
  if(scope){
    const picker=page.getByRole('combobox',{name:'Project'})
    await picker.selectOption(names[1])
    await page.getByText('Waiting for '+names[0],{exact:false}).waitFor()
    assert.ok(await mode(page,'Git it up!').isDisabled())
    assert.equal(await mode(page,'Stop check').count(),0)
  }
  await page.close()
  const other = await browser.newPage({viewport:{width:390,height:844}})
  await other.goto(url)
  await other.getByText('Manager connected').waitFor()
  assert.ok(await other.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
  await mode(other,'Stop check').waitFor()
  assert.equal(await mode(other,activeMode).getAttribute('aria-pressed'),'true')
  for(const name of ['This computer','Project code'])assert.ok(await mode(other,name).isDisabled())
  await other.getByRole('heading',{name:/Your check passed|The check failed|Check interrupted|Cleanup needs attention/}).waitFor({timeout:project?1100000:500000})
  assert.equal(await other.locator('h1').innerText(),'Your check passed')
  await mode(other,project?'This computer':'Project code').click()
  await mode(other,project?'Git it up!':'Test project').waitFor()
  await mode(other,activeMode).click()
  await mode(other,'Run again').waitFor()
  await other.locator('.history summary').first().click()
  await other.getByText('Cleanup · Verified').waitFor()
  await other.screenshot({path:join(root,'result.png'),fullPage:true})
  console.log(await other.locator('.history details').first().getByRole('link').getAttribute('href'))
  console.log('Authentication, mode switching, duplicate protection, reconnect, result and cleanup passed.')
} finally {
  await browser?.close()
  service.kill('SIGTERM')
}
