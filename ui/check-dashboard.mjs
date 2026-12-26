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
    if(width===1100)await page.addInitScript(()=>{window.isTauri=true})
    const project='example/sample'
    const managerBuild={version:'0.1.0-dev',os:'macos',arch:'aarch64',sha256:'a'.repeat(64)}
    const workerBuild={...managerBuild,os:'linux',arch:'x86_64',sha256:'b'.repeat(64)}
    const image={info:{current:'gitterup-base',previous:null,verified:null,previousVerified:null},task:{busy:false,error:null}}
    const worker={id:'worker-1',name:'Build Mac',online:true}
    const state={image,worker,project,platform:'Linux',jobs:[],watch:null}
    const job={worker_id:worker.id,name:'test',worker_name:worker.name,project,scenario:'project',stage:'queued',started:123,finished:null,automatic:true,cleanup:'pending'}
    let review={state:'missing',source:'sample file',file:'.github/workflows/gitterup-project.yml',editor:'https://github.com/example/sample/new/main?filename=.github%2Fworkflows%2Fgitterup-project.yml&value=sample+file'}
    const calls=[]
    let denied=true
    let socket
    await page.route('**/api/**',async route=>{
      const path=new URL(route.request().url()).pathname
      if(path.startsWith('/api/report/')){
        assert.equal(route.request().method(),'GET')
        const days=Number(path.split('/').pop())
        const missing={samples:0,seconds:0}
        const sample={kind:'Project tests',computer:'Example computer',arch:'ARM64',id:'12345678-example',
          builds:[{manager:managerBuild,worker:workerBuild,attempts:62,passed:60,failed:2},{manager:null,worker:null,attempts:3,passed:0,failed:1,stopped:1,interrupted:1}],
          attempts:65,passed:60,failed:3,stopped:1,interrupted:1,blocked:1,active:0,automatic:42,
          execution:{samples:62,seconds:420},local_wait:missing,preparation:{samples:60,seconds:180},github_wait:missing,cleanup:missing}
        return route.fulfill({json:{project,days,through:1717376400,groups:days===7?[]:[sample]}})
      }
      if(path==='/api/image/cleanup'){
        assert.equal(image.info.pending,true)
        assert.equal(route.request().postDataJSON().current,image.info.current)
        image.info.pending=false
        return route.fulfill({status:202})
      }
      if(path==='/api/image/update'){
        assert.deepEqual(route.request().postDataJSON(),{current:'gitterup-base',previous:null})
        image.task.busy=true
        return route.fulfill({status:202})
      }
      if(path==='/api/projects/verify'){
        assert.equal(route.request().method(),'POST')
        const accessWarning=denied?'GitHub denied access. Check permissions.':null
        state.overview=[{name:project,accessWarning}]
        socket.send(JSON.stringify(state))
        return denied?route.fulfill({status:409,body:accessWarning}):route.fulfill({status:204})
      }
      if(path==='/api/status')return route.fulfill({json:state})
      if(path==='/api/project-setup'){
        if(route.request().method()==='POST'){
          const {folder,revision}=route.request().postDataJSON()
          assert.equal(revision,'tip')
          assert.ok(review.folders.includes(folder))
          if(folder==='stale')return route.fulfill({status:409,body:'The project changed. Choose Check again to refresh the folder list.'})
          const options=folder==='api'?[]:[{folder,source:'cd -- ./'+folder+'\nnpm test',editor:'https://github.com/example/sample/new/main?value='+folder}]
          return route.fulfill({json:{...review,selected:folder,options}})
        }
        return route.fulfill({json:review})
      }
      if(path==='/api/waiting/project'){
        state.waiting={id:'requested',...route.request().postDataJSON(),scenario:'project',sha:'abcde12345'}
        return route.fulfill({json:state.waiting})
      }
      if(path==='/api/waiting/requested/cancel'){
        state.waiting=null
        return route.fulfill({status:204})
      }
      calls.push(path)
      if(path==='/api/either/worker-1/project'){
        if(state.occupancy?.local)return route.fulfill({status:409,body:'Neither computer is available.'})
        const placed={...job,automatic:false,name:'placed',stage:'running',finished:null,result:null,cleanup:'pending'}
        state.jobs.unshift(placed)
        return route.fulfill({json:placed})
      }
      if(path==='/api/watch/workers'){
        const body=route.request().postDataJSON()
        assert.deepEqual(body,{primary:worker.id,extras:['worker-2'],queue:true})
        state.watch={branch:'main',computer:'Build Mac or Second computer',worker:worker.id,extras:body.extras,queue:true}
      }
      if(path==='/api/watch/queue-either-worker-1')state.watch={branch:'main',computer:'Build Mac or this computer',worker:worker.id,queue:true,either:true}
      if(path==='/api/watch/first-paired-worker-1')state.watch={branch:'main',computer:worker.name,worker:worker.id,first_pending:true}
      if(path==='/api/watch/paired-worker-1')state.watch={branch:'main',computer:worker.name,worker:worker.id}
      if(path==='/api/watch/queue-paired-worker-1')state.watch={queue:true,branch:'main',computer:worker.name}
      if(path==='/api/watch/off')state.watch=null
      await route.fulfill({status:204})
    })
    await page.routeWebSocket('**/api/events',ws=>{socket=ws})
    await page.goto(server.resolvedUrls.local[0]+'#sample')
    await page.getByText('Manager connected').waitFor()
    const button=name=>page.getByRole('button',{name,exact:true})
    await button('View check report').click()
    const report=page.getByRole('region',{name:'Check report'})
    await report.getByText('60 passed').waitFor()
    await report.getByText('Cleanup needed · 1').waitFor()
    await report.getByRole('button',{name:'GitterUp versions'}).click()
    await report.getByText('Manager · 0.1.0-dev · macOS ARM64 · aaaaaaaaaaaa').waitFor()
    await report.getByText('Worker · 0.1.0-dev · Linux x64 · bbbbbbbbbbbb').waitFor()
    await report.getByText('62 started · 60 passed · 2 failed').waitFor()
    await report.getByText('Manager · Not recorded').waitFor()
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    await report.getByText('3s avg · 60 measured').waitFor()
    await report.getByText(/across 62 of 65 finished checks/).waitFor()
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    await report.getByLabel('Report period').selectOption('7')
    await report.getByText('No checks started in this period.').waitFor()
    await report.getByLabel('Report period').selectOption('0')
    await report.getByText('60 passed').waitFor()
    await button('Close report').click()
    await button('Build image on this Mac').click()
    async function space(free_gib){
      state.localCapacity={free_gib,cores:8,busy:false}
      socket.send(JSON.stringify(state))
      await page.getByRole('region',{name:'Build image'}).getByText(new RegExp('^'+free_gib+' GiB free')).waitFor()
    }
    await space(23)
    await page.getByText(/Free 1 more GiB to refresh/).waitFor()
    assert.ok(await button('Refresh image').isDisabled())
    await space(24)
    await button('Refresh image').click()
    await space(23)
    assert.ok(await button('Download and test').isDisabled())
    await space(24)
    await page.getByText(/24 GiB of free space/).waitFor()
    await button('Cancel').click()
    assert.equal(image.task.busy,false)
    await button('Refresh image').click()
    await button('Download and test').click()
    await page.getByText(/Checking temporary files and machines/).waitFor()
    image.task.busy=false
    image.info={current:'gitterup-0123456789abcd',previous:'gitterup-base',verified:1700000000,previousVerified:null}
    socket.send(JSON.stringify(state))
    await space(14)
    assert.ok(await button('Use previous image').isDisabled())
    await space(15)
    assert.ok(await button('Refresh image').isDisabled())
    await button('Use previous image').click()
    await space(0)
    assert.ok(await button('Test and switch back').isDisabled())
    await button('Test and switch back').waitFor()
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    await button('Cancel').click()
    image.info.pending=true
    image.info.changing=true
    socket.send(JSON.stringify(state))
    await page.getByText(/Checking temporary files and machines/).waitFor()
    assert.equal(await button('Finish cleanup').count(),0)
    image.info.changing=false
    socket.send(JSON.stringify(state))
    await page.getByText(/Your saved images will stay available/).waitFor()
    await button('Finish cleanup').click()
    await button('Refresh image').waitFor()
    assert.equal(image.info.pending,false)
    delete state.localCapacity
    socket.send(JSON.stringify(state))
    await button('Build image on this Mac').click()
    await page.getByLabel('Run on').selectOption('paired')
    await button('Project code').click()
    await page.getByRole('heading',{name:'Add tests to example/sample'}).waitFor()
    await page.getByText('Preview the test file').click()
    assert.equal(await page.getByLabel('Test file').inputValue(),'sample file')
    assert.equal(await page.getByRole('link',{name:'Review on GitHub'}).getAttribute('href'),review.editor)
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    assert.equal(await button('Test project').count(),0)
    await page.evaluate(()=>Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async value=>{window.copiedFile=value}}}))
    await button('Copy link').click()
    await button('Link copied').waitFor()
    assert.equal(await page.evaluate(()=>window.copiedFile),review.editor)
    await button('Copy instructions').click()
    await page.getByText('Copied.',{exact:true}).waitFor()
    assert.equal(await page.evaluate(()=>window.copiedFile),review.source)
    review={state:'changed',source:'sample file',file:review.file,message:'The first difference is on line 3.',existing:'https://github.com/example/sample/blob/abc/.github/workflows/gitterup-project.yml#L3'}
    await button('Check again').click()
    await page.getByRole('heading',{name:'Review your test setup'}).waitFor()
    assert.equal(await page.getByRole('link',{name:'Review on GitHub'}).count(),0)
    await page.getByText(/first difference is on line 3/).waitFor()
    const existing=page.getByRole('link',{name:'View existing file on GitHub'})
    assert.equal(await existing.getAttribute('href'),review.existing)
    assert.equal(await existing.getAttribute('rel'),'noopener noreferrer')
    assert.equal(await existing.getAttribute('target'),width===1100?'_self':'_blank')
    await button('Copy link').click()
    await button('Link copied').waitFor()
    assert.equal(await page.evaluate(()=>window.copiedFile),review.existing)
    assert.equal(await page.getByText('Copied.',{exact:true}).count(),0)
    review={state:'tests_missing',message:'Ask the maintainer to add package-lock.json.'}
    await button('Check again').click()
    await page.getByText(review.message).waitFor()
    assert.equal(await button('Test project').count(),0)
    assert.equal(await page.getByRole('link',{name:'Review on GitHub'}).count(),0)
    review={state:'tests_missing',folders:['api','apps/site/web','stale'],selected:'api',revision:'tip',message:'No npm test command.'}
    await button('Check again').click()
    const folder=page.getByLabel('Which folder should GitterUp test?')
    await folder.waitFor()
    assert.equal(await folder.inputValue(),'api')
    await page.getByText(/No npm test command/).waitFor()
    await folder.selectOption('apps/site/web')
    const instructions=page.getByLabel('Folder test instructions')
    assert.equal(await instructions.inputValue(),'cd -- ./apps/site/web\nnpm test')
    assert.equal(await page.getByRole('link',{name:'Review on GitHub'}).getAttribute('href'),'https://github.com/example/sample/new/main?value=apps/site/web')
    assert.equal(await button('Test project').count(),0)
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    await page.evaluate(()=>Object.defineProperty(navigator,'clipboard',{configurable:true,value:undefined}))
    await button('Copy instructions').click()
    await page.getByText(/Text selected/).waitFor()
    assert.ok(await instructions.evaluate(el=>el.selectionStart===0&&el.selectionEnd===el.value.length))
    await button('Copy link').click()
    const linkField=page.getByLabel('GitHub link',{exact:true})
    assert.equal(await linkField.inputValue(),'https://github.com/example/sample/new/main?value=apps/site/web')
    assert.ok(await linkField.evaluate(el=>el.selectionStart===0&&el.selectionEnd===el.value.length))
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    await folder.selectOption('stale')
    await page.getByText(/The project changed/).waitFor()
    assert.equal(await linkField.count(),0)
    assert.equal(await page.getByRole('link',{name:'Review on GitHub'}).count(),0)
    review={state:'tests_missing',folders:['web'],options:[{folder:'web',source:'npm test',editor:'https://github.com/example/sample/new/main'}]}
    await button('Check again').click()
    assert.equal(await instructions.inputValue(),'npm test')
    assert.equal(await folder.count(),0)
    review={state:'ready',plan:'npm'}
    await button('Check again').click()
    await page.getByText(/Found npm tests/).waitFor()
    review={state:'ready',plan:'script'}
    await button('Project code').click()
    await page.getByText(/Found the project’s own test instructions/).waitFor()
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    await page.getByLabel('Run automatically').selectOption('queue')
    const either=page.getByLabel('Use either computer')
    assert.equal(await either.isChecked(),false)
    state.workers=[worker,{...worker,id:'worker-2',name:'Second computer'}]
    state.additional=['worker-2']
    socket.send(JSON.stringify(state))
    const pool=page.getByLabel('Use the first free worker for automatic checks')
    await pool.check()
    await page.getByText(/Turning this on allows/).waitFor()
    state.additional=[]
    socket.send(JSON.stringify(state))
    await page.getByText(/The list of workers changed/).waitFor()
    assert.ok(await button('Turn on').isDisabled())
    await button('Review computers').click()
    state.additional=['worker-2']
    socket.send(JSON.stringify(state))
    await pool.check()
    await button('Turn on').click()
    await page.getByText('GitHub queue on · Build Mac or Second computer').waitFor()
    await button('Turn off').click()
    await button('Turn on').waitFor()
    assert.ok(!await pool.isChecked())
    delete state.additional
    delete state.workers
    socket.send(JSON.stringify(state))
    await either.check()
    const automatic=page.getByRole('region',{name:'Automatic checks'})
    await automatic.getByText(/Try Build Mac first/).waitFor()
    await either.uncheck()
    worker.online=false
    socket.send(JSON.stringify(state))
    await page.getByRole('heading',{name:'Computer offline'}).waitFor()
    assert.ok(await button('Turn on').isDisabled())
    await either.check()
    await automatic.getByText(/Build Mac is offline. GitterUp will try this computer./).waitFor()
    assert.ok(await button('Turn on').isEnabled())
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    await button('Turn on').click()
    await page.getByText('GitHub queue on · Build Mac or this computer').waitFor()
    const reviewRun=automatic.getByRole('link',{name:'Review waiting run on GitHub'})
    state.watch.warning='GitterUp skips reruns.'
    state.watch.review_run=42
    socket.send(JSON.stringify(state))
    await automatic.getByText(state.watch.warning).waitFor()
    assert.equal(await reviewRun.getAttribute('href'),'https://github.com/example/sample/actions/runs/42')
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    state.watch.warning=null
    delete state.watch.review_run
    state.paused=['local']
    socket.send(JSON.stringify(state))
    await reviewRun.waitFor({state:'detached'})
    await automatic.getByText('Build Mac is offline. This computer is paused. Checks will wait.').waitFor()
    worker.online=true
    socket.send(JSON.stringify(state))
    await automatic.getByText('This computer is paused. GitterUp will try Build Mac.').waitFor()
    state.paused=[]
    socket.send(JSON.stringify(state))
    await automatic.getByText(/Try Build Mac first/).waitFor()
    await button('Turn off').click()
    await either.waitFor()
    assert.equal(await either.isChecked(),false)
    await button('Turn on').click()
    await page.getByText('GitHub queue on · Build Mac').waitFor()
    await page.getByText('Waiting for the first GitHub queue check.').waitFor()
    await button('Turn off').click()
    await page.getByLabel('Run automatically').selectOption('first')
    await automatic.getByText(/Test the latest code as soon/).waitFor()
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    await button('Test and turn on').click()
    await automatic.getByText('Waiting to test the latest code on main.').waitFor()
    await button('Turn off').click()
    await automatic.getByText(/Skip the current version/).waitFor()
    assert.equal(await page.getByLabel('Run automatically').inputValue(),'changes')
    await button('Turn on').click()
    await page.getByText('Automatic checks on · Build Mac').waitFor()
    const update=()=>socket.send(JSON.stringify(state))
    await page.getByText('Waiting to check GitHub for new code.').waitFor()
    state.lastScan=1750000000
    update()
    const scanned=page.getByRole('region',{name:'Automatic checks'}).locator('time')
    await scanned.waitFor()
    assert.equal(await scanned.getAttribute('datetime'),new Date(state.lastScan*1000).toISOString())
    state.watch.warning='Check access to this project.'
    update()
    await page.getByText(state.watch.warning).waitFor()
    assert.ok(await scanned.isVisible())
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    state.watch.warning=null
    worker.online=false
    update()
    await page.getByText('Waiting for Build Mac to reconnect.').waitFor()
    worker.online=true
    state.occupancy={[worker.id]:project}
    state.jobs.push(job)
    update()
    await page.getByText('Waiting for Build Mac to be free before checking again.').waitFor()
    await page.getByRole('heading',{name:'Waiting for GitHub'}).waitFor()
    const row=page.locator('.history summary')
    assert.match(await row.innerText(),/Automatic/)
    assert.match(await row.innerText(),/Waiting/)
    assert.ok(await button('Machine check').isDisabled())
    await button('Turn off').click()
    await button('Turn off').waitFor({state:'detached'})
    assert.deepEqual(calls,['/api/watch/workers','/api/watch/off','/api/watch/queue-either-worker-1','/api/watch/off','/api/watch/queue-paired-worker-1','/api/watch/off','/api/watch/first-paired-worker-1','/api/watch/off','/api/watch/paired-worker-1','/api/watch/off'])
    await button('Stop check').waitFor()
    assert.equal(await button('Test project on either computer').count(),0)
    const local={...job,name:'local-job',scenario:'check',started:124,worker_id:null,worker_name:null,stage:'running',automatic:false}
    state.jobs.unshift(local)
    state.occupancy={local:project,[worker.id]:project}
    update()
    await page.getByRole('button',{name:/This computer is busy/}).waitFor()
    await page.getByRole('heading',{name:'Waiting for GitHub'}).waitFor()
    await page.getByLabel('Run on').selectOption('local')
    await page.getByRole('heading',{name:'Running your check'}).waitFor()
    await button('Stop check').click()
    await page.waitForFunction(()=>document.querySelector('button.busy:not(:disabled)'))
    assert.equal(calls.at(-1),'/api/jobs/local-job/cancel')
    await page.getByRole('button',{name:/Build Mac is busy/}).click()
    await page.getByRole('heading',{name:'Waiting for GitHub'}).waitFor()
    state.jobs.shift()
    state.occupancy={}
    job.stage='confirming'
    update()
    await page.getByRole('heading',{name:'Confirming the result'}).waitFor()
    await page.getByText(/waiting for GitHub to report the result/).waitFor()
    await row.getByText('Confirming',{exact:true}).waitFor()
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    job.stage='cleaning'
    update()
    await row.getByText('Cleaning up').waitFor()
    assert.ok(await button('Stop check').isDisabled())
    job.stage='saving'
    update()
    await page.getByRole('heading',{name:'Saving your result'}).waitFor()
    await page.getByText(/Check free space and write access/).waitFor()
    assert.ok(await button('Saving…').isDisabled())
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    Object.assign(job,{stage:'reconnect',finished:150,cleanup:'blocked',result:'error'})
    worker.online=false
    update()
    await page.getByRole('heading',{name:'Waiting for the computer'}).waitFor()
    await page.getByText(/Cleanup will resume automatically when Build Mac reconnects/).waitFor()
    assert.ok(await button('Waiting to reconnect…').isDisabled())
    assert.equal(await button('Retry cleanup').count(),0)
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    worker.online=true
    Object.assign(job,{stage:'attention',finished:150,cleanup:'blocked'})
    update()
    await button('Retry cleanup').click()
    await page.waitForFunction(()=>document.querySelector('.content button:not(:disabled)'))
    assert.equal(calls.at(-1),'/api/jobs/test/cleanup')
    state.recovering=['test']
    update()
    await page.getByRole('heading',{name:'Verifying cleanup'}).waitFor()
    assert.ok(await button('Cleaning up…').isDisabled())
    Object.assign(job,{stage:'releasing',finished:null,cleanup:'pending',result:'interrupted'})
    update()
    await page.getByRole('heading',{name:'Waiting for GitHub'}).waitFor()
    await page.getByText(/The temporary computer is gone/).waitFor()
    assert.ok(await button('Cleaning up…').isDisabled())
    state.recovering=[]
    update()
    await row.getByText('Waiting for GitHub').waitFor()
    assert.ok(await button('Cleaning up…').isDisabled())
    Object.assign(job,{stage:'finished',finished:150,cleanup:'clean'})
    update()
    await page.getByText(/The manager restarted before the check finished/).waitFor()
    assert.ok(await button('Run again').isEnabled())
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    const hero=page.locator('.hero')
    Object.assign(job,{stage:'finished',result:'failure',run_id:71,failed_job:83,step_name:'Run project tests'})
    update()
    await hero.getByText(/The project check failed/).waitFor()
    await hero.getByText('Cleanup verified').waitFor()
    const failed=hero.getByRole('link',{name:'View failed job'})
    assert.equal(await failed.getAttribute('href'),'https://github.com/example/sample/actions/runs/71/job/83')
    await hero.getByRole('button',{name:'Copy link'}).click()
    assert.equal(await hero.getByLabel('GitHub link').inputValue(),await failed.getAttribute('href'))
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    await row.click()
    await page.getByText('Local job time · Unavailable').waitFor()
    await page.getByText('Computer reserved · 27s including setup and cleanup').waitFor()
    const versions=page.locator('.detail').getByRole('button',{name:'GitterUp versions'})
    assert.equal(await versions.count(),0)
    Object.assign(job,{manager_build:managerBuild,worker_build:managerBuild})
    update()
    await versions.click()
    await page.getByText('Manager and worker · 0.1.0-dev · macOS ARM64 · aaaaaaaaaaaa').waitFor()
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    Object.assign(job,{execution_seconds:12,github_wait:17,prepare_seconds:9,cleanup_seconds:0,queued_job:83})
    state.jobs.push({...job,name:'older',execution_seconds:null})
    update()
    await page.getByText('Local job time · 12s across 1 of 2 finished checks shown').waitFor()
    await page.getByText('Local job time · 12s',{exact:true}).waitFor()
    await page.getByText('Waiting on GitHub · 17s (includes time preparing the computer)').first().waitFor()
    await page.getByText('Preparing the computer · 9s').first().waitFor()
    await page.getByText('Cleaning up · 0s').first().waitFor()
    Object.assign(job,{queued_job:null,local_wait:101,github_wait:3})
    update()
    await page.getByText('Waiting for a computer · 1m 41s').waitFor()
    await page.getByText('Waiting on GitHub · 3s',{exact:true}).waitFor()
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    state.jobs.pop()
    update()
    await row.click()
    for(const [step,message] of [
      ['Choose project tests',/missing test instructions/],
      ['Install npm dependencies',/Tests never started/],
      ['Run npm tests',/Packages installed. The npm test command failed/]
    ]){
      job.step_name=step
      update()
      await hero.getByText(message).waitFor()
      assert.equal(await failed.getAttribute('href'),'https://github.com/example/sample/actions/runs/71/job/83')
      assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
      await row.click()
      await page.locator('.detail').getByText(message).waitFor()
      await row.click()
    }
    job.step_name='Set up Node'
    update()
    await hero.getByText(/Project tests have not started/).waitFor()
    job.step_name='Check guest isolation'
    update()
    await hero.getByText(/failed its safety check/).waitFor()
    Object.assign(job,{step_name:null,failed_job:null})
    update()
    await hero.getByText(/without identifying a step/).waitFor()
    assert.equal(await hero.getByRole('link').getAttribute('href'),'https://github.com/example/sample/actions/runs/71')
    Object.assign(job,{stage:'finished',result:'error',finished:150,cleanup:'clean',no_cleanup:true,detail:'GitHub denied access.'})
    update()
    await hero.getByText('No cleanup needed').waitFor()
    await hero.getByText('GitHub denied access.').waitFor()
    Object.assign(job,{stage:'attention',result:'success',finished:150,cleanup:'blocked',no_cleanup:false,detail:null,cleanup_help:'Check project permissions on GitHub.'})
    update()
    await hero.getByText('The project tests passed.').waitFor()
    await hero.getByRole('heading',{name:'Cleanup needs attention'}).waitFor()
    assert.equal(await hero.getByText('Cleanup verified').count(),0)
    assert.equal(await hero.getByRole('link').count(),0)
    assert.ok(await button('Retry cleanup').isEnabled())
    await hero.getByText(/Check project permissions on GitHub/).waitFor()
    Object.assign(job,{stage:'finished',result:'success',finished:150,cleanup:'clean'})
    worker.online=false
    update()
    await page.getByRole('heading',{name:'Computer offline'}).waitFor()
    assert.ok(await button('Run again').isDisabled())
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    await page.getByLabel('Run on').selectOption('local')
    await button('Test project').waitFor()
    worker.online=true
    state.occupancy={local:'example/busy',[worker.id]:'example/other'}
    update()
    await page.getByText(/Waiting for example\/busy/).waitFor()
    const any=button('Test project on either computer')
    assert.ok(await button('Test project').isDisabled())
    const flexible=page.getByLabel('Allow either computer for this check')
    const runOn=page.getByLabel('Run on')
    for(const choice of ['local','paired']){
      await runOn.selectOption(choice)
      assert.ok(!await flexible.isChecked())
      await button('Queue project tests').click()
      await button('Cancel request').waitFor()
      assert.equal(state.waiting.local,choice==='local')
      assert.equal(state.waiting.worker,choice==='paired'?worker.id:null)
      await button('Cancel request').click()
      await flexible.check()
    }
    const extraWorker={...worker,id:'worker-2',name:'Second computer',online:false}
    state.additional=[extraWorker.id]
    state.workers=[worker,extraWorker]
    update()
    await page.getByLabel('Use the first free paired worker').check()
    await page.getByText(/Wait for Build Mac or Second computer/).waitFor()
    await button('Queue project tests').click()
    await page.getByText('Build Mac · Second computer',{exact:true}).waitFor()
    assert.deepEqual(state.waiting.extras,[extraWorker.id])
    assert.equal(state.waiting.local,false)
    assert.equal(state.waiting.worker,worker.id)
    await page.getByText(/Second computer is offline/).waitFor()
    await button('Cancel request').click()
    await button('Queue project tests').waitFor()
    delete state.additional
    delete state.workers
    update()
    await runOn.selectOption('local')
    assert.ok(!await flexible.isChecked())
    await flexible.check()
    await page.getByText(/Wait for Build Mac or this computer/).waitFor()
    await button('Queue project tests').click()
    await page.getByText('Project tests waiting · abcde123').waitFor()
    assert.equal(state.waiting.worker,worker.id)
    assert.equal(state.waiting.local,true)
    assert.equal(await button('Queue project tests').count(),0)
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    const waiting=page.getByRole('region',{name:'Waiting check'})
    await waiting.getByText('Build Mac is busy with example/other. This computer is busy with example/busy.').waitFor()
    const occupied=state.occupancy
    state.occupancy={}
    state.localCapacity={free_gib:9,cores:8,busy:false}
    worker.online=false
    update()
    await waiting.getByText('Build Mac is offline. This computer needs 15 GiB free on the build drive.').waitFor()
    worker.online=true
    worker.capacity={free_gib:20,cores:2,busy:false}
    state.reserved=['local']
    state.paused=['local']
    update()
    await waiting.getByText('Build Mac needs four processor cores. This computer is paused.').waitFor()
    await page.getByText(/Wait for active checks and cleanup to finish/).waitFor()
    await button('Resume').click()
    await button('Confirm resume').waitFor()
    await runOn.selectOption('paired')
    await waiting.getByRole('button',{name:'View this computer'}).click()
    assert.equal(await runOn.inputValue(),'local')
    assert.equal(await button('Confirm resume').count(),0)
    state.reserved=[]
    update()
    await page.getByText(/Idle. No check cleanup pending/).waitFor()
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    worker.capacity.cores=8
    update()
    await waiting.getByText('Waiting for the manager to assign a computer.').waitFor()
    state.waiting.worker='previous'
    update()
    await waiting.getByText(/The paired computer changed/).waitFor()
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    state.waiting.worker=worker.id
    state.paused=[]
    state.occupancy=occupied
    state.localCapacity=null
    update()
    await button('Cancel request').click()
    await button('Queue project tests').waitFor()
    assert.equal(state.waiting,null)
    assert.equal(await any.count(),0)
    assert.equal(await page.getByLabel('Run on').inputValue(),'local')
    state.occupancy={}
    state.localCapacity={cores:8,free_gib:12,busy:false}
    update()
    await page.getByText(/Currently 12 GiB free/).waitFor()
    assert.ok(await button('Test project').isDisabled())
    const count=calls.length
    await button('Switch to Build Mac').click()
    assert.equal(await page.getByLabel('Run on').inputValue(),'paired')
    assert.equal(calls.length,count)
    worker.capacity.cores=3
    update()
    await page.getByText('Build Mac needs four processor cores.').waitFor()
    assert.equal(await any.count(),0)
    assert.equal(await button('Switch to this computer').count(),0)
    await button('Queue project tests').waitFor()
    state.localCapacity.free_gib=15
    update()
    await button('Switch to this computer').click()
    assert.equal(calls.length,count)
    worker.capacity.cores=4
    update()
    await any.click()
    await page.getByRole('heading',{name:'Running your check'}).waitFor()
    assert.equal(await page.getByLabel('Run on').inputValue(),'paired')
    assert.equal(state.watch,null)
    assert.equal(await any.count(),0)
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    await button('Stop check').click()
    await page.waitForFunction(()=>document.querySelector('button.busy:not(:disabled)'))
    assert.equal(calls.at(-1),'/api/jobs/placed/cancel')
    await button('Manage projects').click()
    await button('Check GitHub access').click()
    await page.getByText(/GitHub denied access. Check permissions/).waitFor()
    const alert=page.getByText(/GitHub access check failed for example/)
    await alert.waitFor()
    await button('Close project settings').click()
    await button('Manage projects').click()
    await page.getByText(/GitHub denied access. Check permissions/).waitFor()
    denied=false
    await button('Check GitHub access').click()
    await page.getByText('GitterUp can read this project and its runner list.',{exact:true}).waitFor()
    await alert.waitFor({state:'hidden'})
    await button('Close project settings').click()
    delete state.overview
    state.container=true
    state.addProject=true
    state.projects=[project]
    update()
    const beforeSetup=calls.length
    await button('Add organization').click()
    const org=page.getByLabel('Organization name')
    const prepare=button('Show setup command')
    await org.fill('example')
    await prepare.click()
    await page.getByText(/Already connected. Use Find projects/).waitFor()
    await org.fill('second; echo invalid')
    await prepare.click()
    await page.getByText(/Use the organization name only/).waitFor()
    assert.equal(await button('Copy command').count(),0)
    await org.fill('second')
    await prepare.click()
    await page.getByText('sh compose-app.sh second',{exact:true}).waitFor()
    await page.evaluate(()=>Object.defineProperty(navigator,'clipboard',{value:{writeText:async value=>{window.savedCommand=value}}}))
    await button('Copy command').click()
    await button('Copied').waitFor()
    assert.equal(await page.evaluate(()=>window.savedCommand),'sh compose-app.sh second')
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    await org.fill('third')
    assert.equal(await button('Copied').count(),0)
    await prepare.click()
    state.projects.push('third/site')
    update()
    await button('View third/site').waitFor()
    assert.equal(calls.length,beforeSetup)
    await page.close()
  }
  console.log('Desktop and phone dashboard checks passed.')
} finally {
  await browser?.close()
  await server.close()
}
