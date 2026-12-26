/**
 * Walk the first-run screens at two widths using simulated desktop responses.
 * No installation, browser handoff, credential or project is required.
 * Fail if the sequence, retry path, consent steps or layout change unexpectedly.
 */
import { chromium } from 'playwright'
import { preview } from 'vite'
import assert from 'node:assert/strict'
const server=await preview({preview:{host:'127.0.0.1',port:0,open:false}})
let browser
try{
  browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL||undefined,headless:true})
  for(const width of [390,940]){
    const page=await browser.newPage({viewport:{width,height:780}})
    page.setDefaultTimeout(6000)
    const calls=[]
    const exampleLink='http://127.0.0.1:12345/'+'a'.repeat(32)
    let pendingLink=false
    let failInspection=false
    let interrupted=false
    let finishSetup
    let pause=true
    let attempts=0
    let broken=false
    let saved=false
    let expired=false
    let completed=false
    let dashboardOnly=true
    const progress=()=>({registered:saved,owner:saved?'Example':null,connected:completed})
    await page.exposeFunction('desktop',async (name,{action,org})=>{
      assert.equal(name,'first_run')
      calls.push(action)
      if(action==='cleanup_setup'){
        if(++attempts===1)throw new Error('Could not verify cleanup')
        interrupted=false
        return null
      }
      if(action==='inspect'&&broken)return {system:'Apple Silicon Mac',cores:8,memory:16,free:80,virtualization:true,template:true,lima:true,issue:null}
      if(action==='prepare'&&pause)await new Promise(resolve=>{finishSetup=resolve})
      if(action==='prepare'&&broken)throw new Error('The local build test failed.')
      if(action==='repair_image'){broken=false;return progress()}
      if(action==='inspect'&&failInspection)throw Error('Inspection interrupted')
      if(action==='inspect'&&interrupted)return {cleanupPending:true,system:'Apple Silicon Mac',cores:8,memory:16,free:2,virtualization:true,template:false,lima:true,issue:'Free more space'}
      if(action==='inspect')return {system:'Apple Silicon Mac',cores:8,memory:16,free:calls.length===1?9:80,virtualization:true,template:false,lima:false,issue:calls.length===1?'Free more space':null}
      if(action==='prepare'||action==='manage_only')return {connected:false,registered:false}
      if(action==='resume_connect')return {...progress(),managerOnly:dashboardOnly}
      if(action==='connect_link'){
        assert.equal(org,saved?null:'example')
        pendingLink=true
        return {url:exampleLink}
      }
      if(action==='cancel_connect'){pendingLink=false;return progress()}
      if(action==='connected'&&pendingLink)return {...progress(),running:!expired}
      if(action==='connect')assert.equal(org,'example')
      if(action==='connected')return {connected:true,running:false}
      return null
    })
    await page.addInitScript(()=>{window.__TAURI_INTERNALS__={
      transformCallback:()=>1,
      invoke:(name,{progress,...args})=>{
        if(progress)window.setupStage=stage=>progress.onmessage(stage)
        return window.desktop(name,args)
      }
    }})
    await page.goto(server.resolvedUrls.local[0]+'?welcome')
    const button=name=>page.getByRole('button',{name,exact:true})
    async function verify(label){
      await button(label).waitFor()
      assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
      if(process.env.CAPTURE_DIR)await page.screenshot({path:process.env.CAPTURE_DIR+'/'+width+'-'+label.replaceAll(' ','-')+'.png',fullPage:true})
    }
    await verify('Get started')
    assert.deepEqual(calls,[])
    await button('Get started').click()
    await button('Check again').click()
    await verify('Prepare this Mac')
    await page.getByText(/private copy of Lima/).waitFor()
    assert.deepEqual(calls,['inspect','inspect'])
    await button('Prepare this Mac').click()
    const status=page.getByRole('status')
    await status.waitFor()
    for(const [stage,label] of [['ubuntu','Downloading and starting Ubuntu'],['sample','Running the sample build'],['cleanup','Removing the temporary computer'],['unknown','Removing the temporary computer']]){
      await page.evaluate(value=>window.setupStage(value),stage)
      await status.filter({hasText:label}).waitFor()
      assert.equal(await button('Organization').count(),0)
      assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    }
    await page.getByText(/Time elapsed · 0:0[1-9]/).waitFor()
    pause=false
    finishSetup()
    await button('Organization').click()
    await page.evaluate(()=>window.setupStage('ubuntu'))
    assert.equal(await status.count(),0)
    assert.ok(await button('Open default browser').isDisabled())
    await page.getByLabel('Organization name').fill('example')
    await verify('Open default browser')
    await button('Open default browser').click()
    await verify('Start at login and open')
    assert.equal(calls.at(-1),'connected')
    await button('Start at login and open').click()
    await page.getByRole('status').waitFor()
    assert.deepEqual(calls,['inspect','inspect','prepare','connect','connected','start'])
    calls.length=0
    await page.goto(server.resolvedUrls.local[0]+'?welcome&profile')
    await page.getByText('Advanced setup').click()
    await button('Manage other computers only').click()
    await button('Organization').click()
    assert.ok(await button('Use another browser').isDisabled())
    await page.getByLabel('Organization name').fill('example')
    await button('Use another browser').click()
    await verify('Copy setup link')
    assert.equal(await page.getByLabel('Private setup link').count(),0)
    await page.evaluate(()=>Object.defineProperty(navigator,'clipboard',{value:{writeText:async value=>{window.copied=value}}}))
    await button('Copy setup link').click()
    await button('Link copied').waitFor()
    assert.equal(await page.evaluate(()=>window.copied),exampleLink)
    await page.evaluate(()=>navigator.clipboard.writeText=async()=>{throw Error('Clipboard disabled')})
    await button('Link copied').click()
    assert.equal(await page.getByLabel('Private setup link').inputValue(),exampleLink)
    await verify('Try again')
    await button('Try again').click()
    await verify('Open default browser')
    assert.equal(await page.getByLabel('Private setup link').count(),0)
    assert.deepEqual(calls.filter(c=>c!=='connected'),['manage_only','connect_link','cancel_connect'])
    calls.length=0
    broken=true
    await page.goto(server.resolvedUrls.local[0]+'?welcome&repair')
    await button('Get started').click()
    await verify('Verify this Mac')
    assert.equal(await button('Build a fresh image').count(),0)
    await button('Verify this Mac').click()
    await verify('Build a fresh image')
    await page.getByText(/switch only if the new copy passes/).waitFor()
    assert.deepEqual(calls,['inspect','prepare','inspect'])
    assert.equal(await button('Organization').count(),0)
    await button('Build a fresh image').click()
    await verify('Organization')
    await page.getByText(/Sample build passed/).waitFor()
    assert.deepEqual(calls,['inspect','prepare','inspect','repair_image'])
    calls.length=0
    saved=true
    await page.goto(server.resolvedUrls.local[0]+'?welcome&resume')
    await verify('Continue setup')
    assert.deepEqual(calls,[])
    await button('Continue setup').click()
    await page.getByText(/private GitHub App for Example/).waitFor()
    assert.equal(await button('Organization').count(),0)
    await button('Use another browser').click()
    await verify('Try again')
    await button('Try again').click()
    await page.getByText(/private GitHub App for Example/).waitFor()
    assert.equal(await button('Personal').count(),0)
    assert.deepEqual(calls.filter(c=>c!=='connected'),['resume_connect','connect_link','cancel_connect'])
    expired=true
    await button('Use another browser').click()
    await page.getByText(/The link closed/).waitFor()
    assert.equal(await button('Copy setup link').count(),0)
    assert.equal(await button('Organization').count(),0)
    expired=false
    await button('Use another browser').click()
    await verify('Try again')
    completed=true
    await button('Try again').click()
    await verify('Start at login and open')
    await page.getByText(/This Mac won’t run checks/).waitFor()
    assert.ok(!calls.includes('start'))
    calls.length=0
    dashboardOnly=false
    await page.goto(server.resolvedUrls.local[0]+'?welcome&resume')
    await button('Continue setup').click()
    await verify('Start at login and open')
    await page.getByText(/Automatic checks start off/).waitFor()
    assert.deepEqual(calls,['resume_connect'])
    calls.length=0
    saved=false
    completed=false
    interrupted=true
    await page.goto(server.resolvedUrls.local[0]+'?welcome&cleanup')
    await button('Get started').click()
    await verify('Finish cleanup')
    assert.equal(await button('Back to setup options').count(),0)
    assert.equal(await button('Manage other computers only').count(),0)
    assert.deepEqual(calls,['inspect'])
    await button('Finish cleanup').click()
    await page.getByRole('alert').waitFor()
    await button('Finish cleanup').click()
    await verify('Prepare this Mac')
    assert.deepEqual(calls,['inspect','cleanup_setup','cleanup_setup','inspect'])
    calls.length=0
    await page.goto(server.resolvedUrls.local[0]+'?welcome&switch')
    await page.getByText(/You don’t need Docker/).waitFor()
    failInspection=true
    await button('Join an existing installation').click()
    await page.getByRole('alert').waitFor()
    failInspection=false
    await button('Get started').click()
    await page.getByText('Set up the dashboard and run checks on this Mac.').waitFor()
    await verify('Back to setup options')
    await button('Back to setup options').click()
    await button('Join an existing installation').click()
    await page.getByText(/Join your existing dashboard/).waitFor()
    await button('Back to setup options').click()
    await button('Get started').click()
    assert.deepEqual(calls,['inspect','inspect','inspect','inspect'])
    await button('Prepare this Mac').click()
    await verify('Organization')
    for(const fallback of [false,true]){
      calls.length=0
      await page.goto(server.resolvedUrls.local[0]+'?welcome&trial='+Number(fallback))
      if(fallback)await button('Get started').click()
      else await page.getByText('Advanced setup').click()
      await verify('Manage other computers only')
      await button('Manage other computers only').click()
      await button('Organization').click()
      await page.getByLabel('Organization name').fill('example')
      await button('Open default browser').click()
      await page.getByText(/This Mac won’t run checks/).waitFor()
      await button('Start at login and open').click()
      await page.getByRole('status').waitFor()
      assert.deepEqual(calls,[...(fallback?['inspect']:[]),'manage_only','connect','connected','start'])
    }
    await page.close()
    for(const worker of [false,true]){
      const update=await browser.newPage({viewport:{width,height:780}})
      update.setDefaultTimeout(5000)
      const actions=[]
      let connected=false
      let assigned=false
      await update.exposeFunction('desktop',async (name,{action})=>{
        if(action==='worker_connection')return {running:true,connected,assigned}
        actions.push(action)
        if(action==='update'&&actions.length===1)throw Error('Finish cleanup before updating.')
        if(action==='worker_state')return true
        return {worker}
      })
      await update.addInitScript(()=>{window.__TAURI_INTERNALS__={invoke:window.desktop}})
      const url=server.resolvedUrls.local[0]+'?welcome&update'+(worker?'&worker':'')
      await update.goto(url)
      const click=name=>update.getByRole('button',{name,exact:true}).click()
      await update.getByRole('heading',{name:'Update this Mac?'}).waitFor()
      assert.deepEqual(actions,[])
      assert.ok(await update.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
      await click('Update this Mac')
      await update.getByRole('alert').waitFor()
      await click('Update this Mac')
      if(worker){
        await update.getByRole('heading',{name:'Waiting for the manager'}).waitFor()
        connected=true
        assigned=true
        await update.getByRole('heading',{name:'Worker connected'}).waitFor()
        await update.getByText(/A check or cleanup is in progress/).waitFor()
        assert.ok(await update.getByRole('button',{name:'Disconnect this Mac'}).isDisabled())
        assert.ok(await update.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
        assigned=false
      }
      else await update.getByText('Opening GitterUp').waitFor()
      assert.deepEqual(actions,worker?['update','update']:['update','update','reopen'])
      await update.goto(url)
      await click('Keep current version')
      if(worker){
        await update.getByRole('heading',{name:'Worker connected'}).waitFor()
        assert.ok(await update.getByRole('button',{name:'Disconnect this Mac'}).isEnabled())
        connected=false
        await update.getByRole('heading',{name:'Waiting for the manager'}).waitFor()
      }
      else await update.getByText('Opening GitterUp').waitFor()
      assert.equal(actions.at(-1),worker?'worker_state':'reopen')
      await update.close()

      const login=await browser.newPage({viewport:{width,height:540}})
      login.setDefaultTimeout(5000)
      const events=[]
      let resume=false
      await login.exposeFunction('settings',async (command,args)=>{
        assert.equal(command,'manage_login')
        events.push(args.action)
        if(args.action==='inspect')return {worker,resume,snapshot:resume?'stopped-test':null}
        if(args.action==='archive'){
          assert.equal(args.reviewed,'stopped-test')
          if(events.filter(action=>action==='archive').length===1)throw Error('Setup changed. Reopen GitterUp to review it.')
          return {archive:'gitterup-archive-1234567890123456789'}
        }
        assert.equal(args.worker,worker)
        if(args.action.endsWith('stop'))throw Error('Finish the running check first.')
      })
      await login.addInitScript(()=>{window.__TAURI_INTERNALS__={invoke:window.settings}})
      await login.goto(server.resolvedUrls.local[0]+'?login')
      await login.getByRole('heading',{name:worker?'Stop this worker?':'Stop this manager?'}).waitFor()
      assert.deepEqual(events,['inspect'])
      const choose=name=>login.getByRole('button',{name,exact:true}).click()
      assert.equal(await login.getByRole('button',{name:/Undo setup/}).count(),0)
      await choose('Cancel')
      await login.getByRole('button',{name:'Cancel'}).waitFor()
      assert.ok(await login.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
      if(!worker){
        await login.getByText(/only manager/).waitFor()
        await choose('Back up and stop')
        await login.getByRole('alert').waitFor()
        await login.getByRole('checkbox').uncheck()
      }else assert.equal(await login.getByRole('checkbox').count(),0)
      await choose('Stop and quit')
      await login.getByRole('alert').waitFor()
      await login.waitForFunction(()=>!document.querySelector('.actions button').disabled)
      assert.deepEqual(events,worker?['inspect','cancel','stop']:['inspect','cancel','backup_stop','stop'])
      resume=true
      await login.reload()
      await login.getByRole('heading',{name:'Start GitterUp again?'}).waitFor()
      await choose('Stay stopped')
      await choose('Start at login')
      await login.waitForFunction(()=>!document.querySelector('.actions button').disabled)
      assert.deepEqual(events.slice(-3),['inspect','cancel','resume'])
      await choose('Undo setup on this Mac…')
      await login.getByText(worker?/Remove this computer/:/GitHub access and workflow/).waitFor()
      await choose('Go back')
      assert.ok(!events.includes('archive'))
      await choose('Undo setup on this Mac…')
      await choose('Archive setup')
      await login.getByRole('alert').waitFor()
      await choose('Go back')
      await choose('Undo setup on this Mac…')
      await choose('Archive setup')
      await login.getByText(/gitterup-archive-1234567890123456789/).waitFor()
      assert.ok(await login.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
      assert.equal(await login.getByRole('button').count(),1)
      await choose('Quit')
      await login.waitForFunction(()=>!document.querySelector('.actions button').disabled)
      assert.deepEqual(events.slice(-3),['archive','archive','quit'])
      await login.close()
    }
  }
  console.log('Welcome, prerequisite retry, account choice and startup consent passed.')
}finally{
  await browser?.close()
  await server.close()
}
