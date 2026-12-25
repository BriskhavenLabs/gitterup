/**
 * Render the server's project selection forms at two widths. Use a temporary
 * directory and intercepted requests only. Fail on a wrong submission, external
 * navigation, missing controls or horizontal overflow. No credentials required.
 */
import assert from 'node:assert/strict'
import {execFileSync} from 'node:child_process'
import {mkdtemp,rm} from 'node:fs/promises'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {chromium} from 'playwright'

const dir=await mkdtemp(join(tmpdir(),'gu-selection-'))
const origin='http://127.0.0.1:45678'
let browser
try{
  execFileSync('cargo',['test','--locked','--quiet','mixed_projects_offer_only_verified_names'],{
    cwd:'..',env:{...process.env,GITTERUP_TEST_PAGES:dir}
  })
  browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL||undefined,headless:true})
  for(const width of [390,940]){
    const page=await browser.newPage({viewport:{width,height:780}})
    page.setDefaultTimeout(5000)
    const submissions=[]
    let external=false
    await page.route('**/*',route=>{
      const req=route.request()
      if(req.url()===origin+'/local')return route.fulfill({path:join(dir,'choose'),contentType:'text/html'})
      if(req.url()!==origin+'/local/choose'){
        external=true
        return route.abort()
      }
      const fields=new URLSearchParams(req.postData())
      submissions.push({projects:fields.getAll('project'),confirm:fields.get('confirm')})
      return route.fulfill({path:join(dir,submissions.length===1?'review':'report'),contentType:'text/html'})
    })
    const button=name=>page.getByRole('button',{name,exact:true})
    const fits=async()=>assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    await page.goto(origin+'/local')
    await fits()
    await button('Review all listed projects').click()
    await button('Connect').waitFor()
    await fits()
    await button('Connect').click()
    await button('Connect ready projects').waitFor()
    await fits()
    assert.equal(await page.getByRole('link').count(),1)
    assert.equal(await page.getByRole('link').getAttribute('rel'),'noopener noreferrer')
    await button('Connect ready projects').click()
    await button('Check again and connect all selected projects').click()
    assert.equal(submissions[0].projects.length,5)
    assert.equal(submissions[0].confirm,null)
    assert.deepEqual(submissions[1],{projects:submissions[0].projects,confirm:'yes'})
    assert.deepEqual(submissions[2],{projects:['7:42:example/other'],confirm:'yes'})
    assert.deepEqual(submissions[3],submissions[1])
    assert.equal(external,false)
    await page.close()
  }
  console.log('Ready subset and full selection passed at phone and desktop widths.')
}finally{
  await browser?.close()
  await rm(dir,{recursive:true,force:true})
}
