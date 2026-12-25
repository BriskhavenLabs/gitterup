/**
 * Test local setup at phone width with a fictional registration. Intercept the
 * project request before it reaches the manager. Fail on any external request,
 * lost form origin, missing controls or horizontal scrolling.
 */
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdtemp, writeFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { chromium } from 'playwright'

const root = await mkdtemp(join(tmpdir(), 'gu-setup-'))
const service = spawn('../target/debug/gitterup', ['--data',root,'connect','--org','example'])
let browser
try {
  const url = await Promise.race([
    once(service.stdout,'data').then(([buffer])=>String(buffer).trim().split('\n').at(-1)),
    once(service,'exit').then(()=>{throw Error('Setup stopped. This test requires macOS.')})
  ])
  const origin = new URL(url).origin
  browser = await chromium.launch({channel:process.env.BROWSER_CHANNEL||undefined,headless:true})
  const page = await browser.newPage({viewport:{width:390,height:844}})
  page.setDefaultTimeout(6000)
  let external = false
  await page.route('**/*',async route=>{
    const request = route.request()
    if (new URL(request.url()).origin!==origin) {
      external = true
      return route.abort()
    }
    if(request.url()===url+'/projects')return route.fulfill({body:'Intercepted'})
    return route.continue()
  })
  await page.goto(url)
  assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
  const action = new URL(await page.locator('form').getAttribute('action'))
  assert.equal(action.origin,'https://github.com')
  assert.equal(action.pathname,'/organizations/example/settings/apps/new')
  assert.ok(action.searchParams.has('state'))
  const manifest = JSON.parse(await page.locator('input[name=manifest]').inputValue())
  assert.equal(manifest.redirect_url,origin+'/callback')
  assert.equal(manifest.public,false)
  await writeFile(join(root,'app.json'),JSON.stringify({id:111,slug:'example',owner:{login:'example'}}))
  await page.reload()
  const submission = page.waitForRequest(url+'/projects')
  await page.getByRole('button',{name:'Find my projects'}).click()
  const request = await submission
  assert.equal(request.method(),'POST')
  assert.equal(request.headers().origin,origin)
  assert.equal(external,false)
  console.log('Registration form, installation resume and local submission passed.')
} finally {
  service.kill()
  await browser?.close()
  await rm(root,{recursive:true,force:true})
}
