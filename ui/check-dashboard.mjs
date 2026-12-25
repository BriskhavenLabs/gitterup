/**
 * Run against built UI assets and simulated local events only. Check phone and
 * desktop layouts, status accuracy, computer selection and automatic checks.
 * Exit nonzero on any mismatch. No manager, GitHub account or guest is needed.
 */
import assert from 'node:assert/strict'
import { chromium } from 'playwright'
import { preview } from 'vite'

const server = await preview({preview:{host:'127.0.0.1',port:0,open:false}})
let browser
try {
  browser = await chromium.launch({channel:process.env.BROWSER_CHANNEL||undefined,headless:true})
  for(const width of [390,1100]){
    const page = await browser.newPage({viewport:{width,height:844}})
    page.setDefaultTimeout(5000)
    const project='example/sample'
    const worker={id:'worker-1',name:'Build Mac',online:true}
    const state={worker,project,platform:'Linux',jobs:[],watch:null}
    const job={worker_id:worker.id,name:'test',worker_name:worker.name,project,scenario:'project',stage:'queued',started:123,finished:null,automatic:true,cleanup:'pending'}
    const calls=[]
    let socket
    await page.route('**/api/**',async route=>{
      const path=new URL(route.request().url()).pathname
      if(path==='/api/status')return route.fulfill({json:state})
      calls.push(path)
      if(path==='/api/watch/paired')state.watch={branch:'main',computer:worker.name}
      if(path==='/api/watch/queue-paired')state.watch={queue:true,branch:'main',computer:worker.name}
      if(path==='/api/watch/off')state.watch=null
      await route.fulfill({status:204})
    })
    await page.routeWebSocket('**/api/events',ws=>{socket=ws})
    await page.goto(server.resolvedUrls.local[0]+'#sample')
    await page.getByText('Manager connected').waitFor()
    const button=name=>page.getByRole('button',{name,exact:true})
    await page.getByLabel('Run on').selectOption('paired')
    await button('Project code').click()
    await page.getByLabel('Run automatically').selectOption('queue')
    await button('Turn on').click()
    await page.getByText('GitHub queue on · Build Mac').waitFor()
    await button('Turn off').click()
    await page.getByLabel('Run automatically').selectOption('changes')
    await button('Turn on').click()
    await page.getByText('Automatic checks on · Build Mac').waitFor()
    state.jobs.push(job)
    const update=()=>socket.send(JSON.stringify(state))
    update()
    await page.getByRole('heading',{name:'Waiting for GitHub'}).waitFor()
    const row=page.locator('summary')
    assert.match(await row.innerText(),/Automatic/)
    assert.match(await row.innerText(),/Waiting/)
    assert.ok(await button('Machine check').isDisabled())
    await button('Turn off').click()
    await button('Turn off').waitFor({state:'detached'})
    assert.deepEqual(calls,['/api/watch/queue-paired','/api/watch/off','/api/watch/paired','/api/watch/off'])
    await button('Stop check').waitFor()
    job.stage='cleaning'
    update()
    await row.getByText('Cleaning up').waitFor()
    assert.ok(await button('Stop check').isDisabled())
    Object.assign(job,{stage:'finished',result:'success',finished:150,cleanup:'clean'})
    worker.online=false
    update()
    await page.getByRole('heading',{name:'Computer offline'}).waitFor()
    assert.ok(await button('Run again').isDisabled())
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    await page.getByLabel('Run on').selectOption('local')
    await button('Test project').waitFor()
    await page.close()
  }
  console.log('Desktop and phone dashboard checks passed.')
} finally {
  await browser?.close()
  await server.close()
}
