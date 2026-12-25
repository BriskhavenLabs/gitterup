/**
 * Exercise a private machine check through the real local UI in a headless browser.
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
  await page.getByRole('button',{name:'Git it up!'}).click()
  await page.getByRole('button',{name:'Stop check'}).waitFor()
  assert.equal((await fetch(origin+'/api/jobs',{method:'POST',headers:auth})).status,409)
  await page.close()
  const other = await browser.newPage({viewport:{width:390,height:844}})
  await other.goto(url)
  await other.getByText('Manager connected').waitFor()
  assert.ok(await other.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
  await other.getByText('Your check passed').waitFor({timeout:500000})
  await other.locator('summary').first().click()
  await other.getByText('Cleanup · Verified').waitFor()
  await other.screenshot({path:join(root,'result.png'),fullPage:true})
  console.log('Authentication, duplicate protection, reconnect, result and cleanup passed.')
} finally {
  await browser?.close()
  service.kill('SIGTERM')
}
