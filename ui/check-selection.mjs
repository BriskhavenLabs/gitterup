/**
 * Render the server's project selection forms at two widths. Use a temporary
 * directory and intercepted requests only. Fail on a wrong submission, external
 * navigation, missing controls or horizontal overflow. No credentials required.
 */
import assert from 'node:assert/strict'
import {execFileSync} from 'node:child_process'
import {mkdtemp,readFile,rm} from 'node:fs/promises'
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
    const render=async(route,file)=>route.fulfill({
      path:join(dir,file),contentType:'text/html',
      headers:{'Content-Security-Policy':await readFile(join(dir,file+'.policy'),'utf8')}
    })
    let external=false
    await page.route('**/*',async route=>{
      const req=route.request()
      if(req.url()===origin+'/local')return render(route,'choose')
      if(req.url()!==origin+'/local/choose'){
        external=true
        return route.abort()
      }
      const fields=new URLSearchParams(req.postData())
      submissions.push({projects:fields.getAll('project'),confirm:fields.get('confirm')})
      return render(route,submissions.length===1?'review':'report')
    })
    const button=name=>page.getByRole('button',{name,exact:true})
    const fits=async()=>assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    await page.goto(origin+'/local')
    await fits()
    await button('Review all listed projects').click()
    await button('Connect').waitFor()
    await fits()
    // Pause the first navigation after the page handles the submit event.
    await page.evaluate(()=>window.addEventListener('submit',event=>event.preventDefault(),{once:true}))
    await button('Connect').click()
    await page.getByText('Checking 5 projects on GitHub… Keep this tab open.').waitFor()
    await fits()
    await button('Connect').click()
    assert.equal(submissions.length,1)
    await page.evaluate(()=>window.dispatchEvent(new Event('pageshow')))
    await button('Connect').click()
    await button('Connect ready projects').waitFor()
    await page.getByText(/GitHub denied access to this project’s runner list/).waitFor()
    await page.getByText(/Project identity changed/).waitFor()
    assert.ok(!(await page.locator('body').innerText()).includes('private error'))
    await fits()
    const links=page.getByRole('link')
    assert.equal(await links.count(),2)
    for(const link of await links.all())assert.equal(await link.getAttribute('rel'),'noopener noreferrer')
    assert.match(await links.last().getAttribute('href'),/different\/blob\/abc123\/.*#L2$/)
    await page.getByText('Preview the starter check').click()
    await page.evaluate(()=>Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async value=>{window.starter=value}}}))
    await button('Copy starter check').click()
    await page.getByText('Starter check copied.').waitFor()
    const starter=await readFile('../.github/workflows/gitterup-check.yml','utf8')
    assert.equal(await page.evaluate(()=>window.starter),starter)
    await page.evaluate(()=>Object.defineProperty(navigator,'clipboard',{configurable:true,value:undefined}))
    await button('Copy starter check').click()
    await page.getByText(/Text selected/).waitFor()
    assert.ok(await page.getByLabel('Starter check').evaluate(el=>el.selectionStart===0&&el.selectionEnd===el.value.length))
    await fits()
    await button('Connect ready projects').click()
    await button('Check again and connect all selected projects').click()
    assert.equal(submissions[0].projects.length,5)
    assert.equal(submissions[0].confirm,null)
    assert.deepEqual(submissions[1],{projects:submissions[0].projects,confirm:'yes'})
    assert.deepEqual(submissions[2],{projects:['7:42:example/other'],confirm:'yes'})
    assert.deepEqual(submissions[3],submissions[1])
    assert.equal(external,false)
    await page.unrouteAll()
    const pair=['7:1:example/project-001','7:500:example/project-500']
    const visits=[]
    await page.route('**/*',async route=>{
      const request=route.request()
      const path=request.url().slice(origin.length)
      const file={'/local':'large','/local/choose':'pair','/local/edit':'edited'}[path]
      if(!request.url().startsWith(origin)||!file){
        external=true
        return route.abort()
      }
      const fields=new URLSearchParams(request.postData())
      visits.push([path,fields.getAll('project'),fields.get('confirm')])
      return render(route,file)
    })
    await page.goto(origin+'/local')
    const search=page.getByRole('searchbox')
    const selected=page.getByLabel('Show selected only')
    const summary=page.locator('#summary')
    await search.waitFor()
    await fits()
    assert.equal(await summary.textContent(),'500 shown · 0 selected')
    assert.ok(await button('Review selection').isDisabled())
    await search.fill('  PROJECT-500 ')
    assert.ok(await button('Review all listed projects').isHidden())
    await page.getByLabel('example/project-500').check()
    await search.fill('missing')
    assert.equal(await summary.textContent(),'No matches · 1 selected')
    await search.fill('001')
    await page.getByLabel('example/project-001').check()
    assert.equal(visits.length,1)
    await button('Review selection').click()
    await button('Change selection').click()
    await selected.check()
    assert.equal(await summary.textContent(),'2 shown · 2 selected')
    await fits()
    assert.deepEqual(visits,[['/local',[],null],['/local/choose',pair,null],['/local/edit',pair,null]])
    assert.ok(await button('Review all listed projects').isHidden())
    await page.getByLabel('example/project-001').uncheck()
    assert.equal(await summary.textContent(),'1 shown · 1 selected')
    assert.equal(external,false)
    await page.close()
  }
  console.log('Search, edit, ready subset and full selection passed at phone and desktop widths.')
}finally{
  await browser?.close()
  await rm(dir,{recursive:true,force:true})
}
