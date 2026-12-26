// Test the built image with fictional credentials on an internal Docker network.
// Run from the checkout with node tests/compose-app.mjs after building the manager.
import assert from 'node:assert/strict'
import {execFileSync,spawn} from 'node:child_process'
import {generateKeyPairSync, verify, randomUUID} from 'node:crypto'
import {mkdirSync,existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs'
import {request} from 'node:http'
import {createServer} from 'node:https'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {setTimeout as wait} from 'node:timers/promises'

const project = 'example/site'
const repository = {id:42,full_name:project,private:true,archived:false,fork:false,default_branch:'main'}

// The throwaway app key exists only in the test service and the setup volume.
function fixture(){
  let listGrants=0
  const {privateKey,publicKey}=generateKeyPairSync('rsa',{modulusLength:2048})
  const second=generateKeyPairSync('rsa',{modulusLength:2048})
  const pem=privateKey.export({type:'pkcs8',format:'pem'})
  const server=createServer({key:readFileSync('/test/server.key'),cert:readFileSync('/test/server.crt')},async(req,res)=>{
    const json=value=>res.end(JSON.stringify(value))
    const grant=(token,seconds=3600)=>json({token,expires_at:new Date(Date.now()+seconds*1000).toISOString()})
    const token=req.headers.authorization?.slice(7)
    const path=req.url
    const mode=existsSync('/tmp/discovery')?readFileSync('/tmp/discovery','utf8'):''
    if(path==='/app-manifests/example/conversions' && req.method==='POST'){
      return json({id:11,slug:'example-app',owner:{login:'example'},pem})
    }
    if(path==='/app-manifests/second/conversions' && req.method==='POST'){
      return json({id:12,slug:'second-app',owner:{login:'second'},pem:second.privateKey.export({type:'pkcs8',format:'pem'})})
    }
    if(path.startsWith('/app/')){
      const [header,payload,signature]=token.split('.')
      const issuer=JSON.parse(Buffer.from(payload,'base64url')).iss
      assert.ok(verify('RSA-SHA256',Buffer.from(header+'.'+payload),issuer==='12'?second.publicKey:publicKey,Buffer.from(signature,'base64url')))
      if(issuer==='12'){
        if(path==='/app/installations?per_page=100&page=1')return json([{id:8,account:{login:'second'},suspended_at:null}])
        assert.equal(path,'/app/installations/8/access_tokens')
        let body=''
        for await(const part of req)body+=part
        const scope=JSON.parse(body)
        if(scope.repository_ids){
          assert.deepEqual(scope.repository_ids,[44])
          return grant('second-only')
        }
        assert.deepEqual(scope,{permissions:{metadata:'read'}})
        return grant('second-list')
      }
      assert.equal(issuer,'11')
      if(path==='/app/installations?per_page=100&page=1'){
        if(mode==='missing')return json([])
        if(mode==='limit')return res.writeHead(429).end('private test response')
        if(mode==='auth')return res.writeHead(401).end('private test response')
        return json(Array.from({length:100},(_,i)=>({id:i+100,account:{login:'another-'+i},suspended_at:null})))
      }
      if(path==='/app/installations?per_page=100&page=2'){
        return json([{id:7,account:{login:'example'},suspended_at:mode==='paused'?'2026-01-01':null}])
      }
      assert.equal(path,'/app/installations/7/access_tokens')
      let text=''
      for await(const chunk of req)text+=chunk
      const scope=JSON.parse(text)
      if(scope.repository_ids){
        if(scope.repository_ids[0]===43){
          assert.deepEqual(scope.repository_ids,[43])
          return grant('other-only')
        }
        assert.deepEqual(scope.repository_ids,[42])
        if(existsSync('/tmp/denied'))return res.writeHead(422).end('private test response')
        if(existsSync('/tmp/expired'))return grant('expired-private-value',-120)
        return grant('selected-only')
      }
      assert.deepEqual(scope,{permissions:{metadata:'read'}})
      if(mode==='no-expiry')return json({token:'list-only'})
      if(mode==='expired')return grant('list-only',-60)
      if(mode==='refresh' && ++listGrants===1)return grant('first-page-only',180)
      return grant('list-only')
    }
    if(path.startsWith('/installation/repositories?')){
      if(token==='second-list')return json({total_count:1,repositories:[{...repository,id:44,full_name:'second/site'}]})
      // Require fresh access before the second page, without waiting for a real expiry.
      assert.equal(token,mode==='refresh'&&path.endsWith('&page=1')?'first-page-only':'list-only')
      if(mode==='empty')return json({total_count:1,repositories:[{...repository,archived:true}]})
      if(path.endsWith('&page=1')){
        const ignored=Array.from({length:99},(_,i)=>({...repository,id:100+i,archived:true,full_name:'example/archived-'+i}))
        return json({total_count:101,repositories:[repository,...ignored]})
      }
      assert.ok(path.endsWith('&page=2'))
      if(mode==='outage')return res.writeHead(503).end('private test response')
      if(mode==='count')return json({total_count:100,repositories:[]})
      if(mode==='short')return json({total_count:101,repositories:[]})
      return json({total_count:101,repositories:[{...repository,id:mode==='duplicate'?42:43,full_name:'example/other'}]})
    }
    const other=path.startsWith('/repos/example/other')
    const another=path.startsWith('/repos/second/site')
    assert.equal(token,another?'second-only':other?'other-only':'selected-only')
    assert.equal(req.method,'GET')
    const base=another?'/repos/second/site':other?'/repos/example/other':'/repos/'+project
    if(path===base && another)return json({...repository,id:44,full_name:'second/site'})
    if(path===base)return json(other?{...repository,id:43,full_name:'example/other'}:repository)
    if(mode==='nested'){
      if(path===base+'/git/trees/revision')return json({truncated:false,tree:[{path:'web',type:'tree',sha:'b'.repeat(40)}]})
      if(path===base+'/git/trees/revision?recursive=1')return json({truncated:false,tree:[
        {path:'web',type:'tree'},{path:'apps',type:'tree'},{path:'apps/ui',type:'tree'},
        ...['web','apps/ui'].flatMap(folder=>[
          {path:folder+'/package.json',type:'blob',mode:'100644',size:50},
          {path:folder+'/package-lock.json',type:'blob',mode:'100644',size:100}
        ])
      ]})
      if(['web','apps/ui'].some(folder=>path===base+'/contents/'+folder+'/package.json?ref=revision'))return json({scripts:{test:'private command'}})
    }
    if(path===base+'/git/trees/revision')return json({truncated:false,tree:[{path:'.gitterup',type:'tree',sha:'a'.repeat(40)}]})
    if(path===base+'/git/trees/'+'a'.repeat(40))return json({truncated:false,tree:[{path:'check.sh',type:'blob',mode:'100644',size:42}]})
    if(path===base+'/actions/runners?per_page=1&page=1'){
      if(mode==='no-runner-access')return res.writeHead(403).end('private runner response')
      if(mode==='limit-runners')return res.writeHead(403,{'x-ratelimit-remaining':'0'}).end('private rate response')
      if(mode==='invalid-list')return json({error:'private runner response'})
      if(another && existsSync('/tmp/no-runners'))return res.writeHead(403).end('private runner response')
      return json({runners:[]})
    }
    if(path===base+'/commits/HEAD' && mode==='no-revision')return res.writeHead(409).end('private branch response')
    if(path===base+'/commits/HEAD')return json({sha:'revision'})
    if(path===base+'/contents/.github/workflows?ref=revision'){
      if(existsSync('/tmp/legacy'))return json(['gitterup-check.yml','old build.yaml'].map(name=>({name,type:'file',size:4000})))
      return json(['gitterup-check.yml','gitterup-project.yml','old build.yaml'].map(name=>({name,type:'file',size:4000})))
    }
    if(path===base+'/contents/.github/workflows/old%20build.yaml?ref=revision')return res.end('jobs: {build: {runs-on: ubuntu-latest}}')
    if(existsSync('/tmp/legacy') && path===base+'/contents/.github/workflows/gitterup-check.yml?ref=revision')return res.end(readFileSync('/legacy/gitterup-check.yml'))
    for(const file of ['gitterup-check.yml','gitterup-project.yml']){
      if(path===base+'/contents/.github/workflows/'+file+'?ref=revision')return res.end(readFileSync('/workflows/'+file))
    }
    res.writeHead(404).end()
  })
  server.listen(443)
}

// Act like the browser through the internal network without publishing ports.
async function visit(service,setupHost="setup"){
  const url=new URL(readFileSync(0,'utf8').trim())
  const adding=service==='add' || service==='added'
  function call(path,fields,origin=url.origin){
    return new Promise((resolve,reject)=>{
      const headers={host:url.host,origin,'content-type':'application/x-www-form-urlencoded'}
      if(url.hash)headers['x-gitterup']=url.hash.slice(1)
      if(typeof fields==='string')headers['content-type']='application/json'
      const req=request({hostname:adding||service==='both'?'manager':service==='register'||service==='second'?setupHost:service,port:url.port,path,headers,method:fields?'POST':'GET'},res=>{
        let body=''
        res.on('data',chunk=>body+=chunk)
        res.on('end',()=>resolve({code:res.statusCode,body}))
      })
      req.on('error',reject)
      req.end(fields?.toString())
    })
  }
  if(service==='second'){
    const page=await call(url.pathname)
    assert.ok(page.body.includes('/organizations/second/settings/apps/new'))
    const state=page.body.match(/new\?state=(\w+)/)[1]
    assert.equal((await call('/callback?state='+state+'&code=second')).code,303)
    const list=await call(url.pathname+'/projects',new URLSearchParams())
    assert.ok(list.body.includes('8:44:second/site')&&!list.body.includes('example/site'))
    const fields=new URLSearchParams({project:'8:44:second/site'})
    const endpoint=url.pathname+'/choose'
    assert.ok((await call(endpoint,fields)).body.includes('Connect these projects?'))
    fields.set('confirm','yes')
    assert.ok((await call(endpoint,fields)).body.includes('Organization connected'))
    return
  }
  if(service==='both'){
    for(const name of [project,'second/site']){
      const state=JSON.parse((await call('/api/status?project='+name)).body)
      assert.deepEqual(state.projects,['example/other',project,'second/site'])
      assert.deepEqual(state.allowed,{local:false,worker:null})
      assert.equal(state.project,name)
      assert.ok(!state.watch&&!state.waiting&&!state.jobs.length)
      assert.equal(JSON.parse((await call('/api/project-setup?project='+name)).body).state,'ready')
    }
    return
  }
  if(adding){
    if(service==='add'){
      const endpoint='/api/projects/connect?project=example/site'
      const choose=id=>call(endpoint,JSON.stringify({name:'example/other',id}))
      assert.equal((await choose('999')).code,409)
      writeFileSync('/tmp/discovery','no-runner-access')
      const denied=await choose('43')
      assert.equal(denied.code,409)
      assert.match(denied.body,/denied access to this project’s runner list/)
      assert.doesNotMatch(denied.body,/private runner response|other-only/)
      assert.deepEqual(JSON.parse((await call('/api/status')).body).projects,[project])
      writeFileSync('/tmp/discovery','')
      const added=await choose('43')
      assert.equal(added.code,200)
      assert.equal(JSON.parse(added.body).state,'ready')
    }
    const current=JSON.parse((await call('/api/status?project=example/other')).body)
    assert.deepEqual(current.projects,['example/other',project])
    assert.deepEqual(current.allowed,{local:false,worker:null})
    assert.ok(!current.watch&&!current.waiting&&!current.jobs.length)
    assert.deepEqual(JSON.parse((await call('/api/projects/available?project=example/other')).body),[])
    return
  }
  if(service==='register'){
    const page=await call(url.pathname)
    assert.ok(page.code===200 && page.body.includes('private Docker volume'))
    assert.ok(page.body.includes('http://127.0.0.1:5785/callback'))
    assert.ok(page.body.includes('/organizations/example/settings/apps/new'))
    const state=page.body.match(/new\?state=(\w+)/)[1]
    assert.equal((await call('/callback?state=wrong&code=example')).code,403)
    assert.equal((await call('/callback?state='+state+'&code=example')).code,303)
    writeFileSync('/tmp/discovery','missing')
    const pending=await call(url.pathname+'/projects',new URLSearchParams())
    assert.ok(pending.body.includes('Finish installing your app'))
    const note=pending.body.match(/<textarea[^>]*>([^<]*)<\/textarea>/)[1]
    assert.ok(note.includes('example-app on example'))
    assert.ok(!note.includes(url.pathname) && !note.includes(state))
    return
  }
  if(service==='setup'){
    const saved=await call(url.pathname)
    assert.ok(saved.body.includes('Find my projects') && saved.body.includes('/apps/example-app/installations/new'))
    assert.ok(!saved.body.includes('/settings/apps/new'))
    const list=url.pathname+'/projects'
    assert.equal((await call(list,new URLSearchParams(),'https://example.invalid')).code,403)
    const change=mode=>writeFileSync('/tmp/discovery',mode)
    for(const [mode,reason] of Object.entries({
      'no-expiry':'Check the manager’s date and time',expired:'Check the manager’s date and time',
      missing:'Finish installing your app',paused:'App access is paused',auth:'Check the app connection',
      limit:'limiting requests',empty:'No active private projects yet',outage:'temporarily unavailable',
      short:'list changed',count:'list changed',duplicate:'list changed'
    })){
      change(mode)
      const retry=await call(list,new URLSearchParams())
      assert.equal(retry.code,200)
      assert.ok(retry.body.includes(reason) && retry.body.includes('Check again'),mode)
      assert.doesNotMatch(retry.body,/private test response|example\/site|PRIVATE KEY|list-only/)
    }
    change('refresh')
    const available=await call(list,new URLSearchParams())
    change('')
    assert.doesNotMatch(available.body,/first-page-only|list-only/)
    assert.ok(available.body.indexOf('example/other')<available.body.indexOf('example/site'))
    assert.ok(!available.body.includes('example/archived-'))
    assert.ok(available.body.includes('example/other') && available.body.includes('7:42:example/site'))
    const fields=new URLSearchParams({project:'7:42:example/site'})
    const choose=url.pathname+'/choose'
    const review=await call(choose,fields)
    assert.ok(review.body.includes('Connect these projects?') && !review.body.includes('example/other'))
    fields.set('confirm','yes')
    for(const [mode,reason] of Object.entries({
      'no-runner-access':'denied access to this project’s runner list',
      'limit-runners':'limiting requests',
      'invalid-list':'couldn’t read the list of build computers',
      'no-revision':'add a README on GitHub'
    })){
      change(mode)
      const denied=await call(choose,fields)
      assert.equal(denied.code,200)
      assert.ok(denied.body.includes(reason),mode)
      assert.doesNotMatch(denied.body,/private .* response|selected-only|Connect ready projects|Preview the starter check|private dashboard link/)
    }
    change('paused')
    assert.ok((await call(choose,fields)).body.includes('App access is paused'))
    change('')
    assert.ok((await call(choose,fields)).body.includes('private dashboard link'))
  }else{
    const status=JSON.parse((await call('/api/status')).body)
    assert.ok(status.container && status.managerOnly && !status.watch)
    assert.ok(status.addProject && !status.addOrganization)
    assert.equal((await call('/api/organizations/another','{}')).code,403)
    assert.equal((await call('/api/organizations/another/link','{}')).code,403)
    assert.deepEqual(status.projects,[project])
    assert.equal((await call('/api/status?project=example/other')).code,403)
    writeFileSync('/tmp/discovery','paused')
    const paused=await call('/api/projects/available')
    assert.equal(paused.code,409)
    assert.match(paused.body,/suspended/)
    writeFileSync('/tmp/discovery','outage')
    const outage=await call('/api/projects/available')
    assert.equal(outage.code,409)
    assert.match(outage.body,/temporarily unavailable/)
    assert.doesNotMatch(outage.body,/private test response|list-only|example\/other/)
    writeFileSync('/tmp/discovery','')
    assert.deepEqual(JSON.parse((await call('/api/projects/available')).body),[{name:'example/other',id:'43'}])
    assert.deepEqual(JSON.parse((await call('/api/status')).body).projects,[project])
    if(existsSync('/tmp/denied')){
      assert.equal((await call('/api/workflows')).code,409)
      const denied=await call('/api/project-setup')
      assert.equal(denied.code,409)
      assert.match(denied.body,/project is still selected on GitHub/)
      assert.doesNotMatch(denied.body,/private test response|access_tokens|installations\//)
      assert.deepEqual(JSON.parse((await call('/api/status')).body).jobs,[])
    }else{
      writeFileSync('/tmp/discovery','nested')
      const preview=await call('/api/project-setup')
      assert.equal(preview.code,200)
      assert.doesNotMatch(preview.body,/private command/)
      const plan=JSON.parse(preview.body)
      assert.equal(plan.state,'tests_missing')
      assert.deepEqual(plan.folders,['apps/ui','web'])
      assert.deepEqual(plan.options.map(o=>o.folder),['apps/ui'])
      const option=plan.options[0]
      assert.ok(option.source.includes("cd -- './apps/ui'"))
      const editor=new URL(option.editor)
      assert.equal(editor.searchParams.get('filename'),'.gitterup/check.sh')
      assert.equal(editor.searchParams.get('value'),option.source)
      const select=(folder,revision)=>call('/api/project-setup',JSON.stringify({folder,revision}))
      const chosen=await select('web',plan.revision)
      assert.equal(chosen.code,200)
      assert.doesNotMatch(chosen.body,/private command/)
      assert.equal(JSON.parse(chosen.body).options[0].folder,'web')
      assert.equal((await select('web','old')).code,409)
      assert.equal((await select('../web',plan.revision)).code,409)
      assert.deepEqual(JSON.parse((await call('/api/status')).body).jobs,[])
      writeFileSync('/tmp/discovery','')
      assert.deepEqual(JSON.parse((await call('/api/project-setup')).body),{state:'ready',plan:'script'})
      const review=JSON.parse((await call('/api/workflows')).body)
      assert.deepEqual(review.jobs.map(j=>j.state),['Compatible','Compatible','Needs changes'])
      assert.equal(review.remaining,0)
      assert.equal(review.migration.forward,'')
      assert.equal(review.migration.blocked,false)
    }
  }
}

async function trial(){
  const dir=mkdtempSync(join(tmpdir(),'gu-compose-'))
  const name='gu-test-'+randomUUID()
  const run=(cmd,args,input,encoding='utf8')=>execFileSync(cmd,args,{cwd:dir,input,encoding,stdio:'pipe',timeout:60000})
  const options=['compose','-p',name,'-f',process.cwd()+'/compose.app.yaml','-f',dir+'/trial.yaml']
  const compose=(args,input,encoding)=>run('docker',[...options,...args],input,encoding)
  async function link(args,previous=''){
    for(let i=0;i<50;i++){
      let value
      try{value=compose(args).match(/http:\/\/127\.0\.0\.1:578[35]\/[^\s]+/)?.[0]}catch{}
      if(value && value!==previous)return value
      await wait(200)
    }
    throw Error('Temporary service did not publish its local link')
  }
  try{
    // The CA is trusted only by the two disposable containers in this trial.
    run('openssl',['req','-x509','-newkey','rsa:2048','-nodes','-days','1','-subj','/CN=Fixture','-addext','basicConstraints=critical,CA:TRUE','-keyout','ca.key','-out','ca.crt'])
    run('openssl',['req','-newkey','rsa:2048','-nodes','-subj','/CN=api.github.com','-keyout','server.key','-out','server.csr'])
    writeFileSync(join(dir,'ext'),'subjectAltName=DNS:api.github.com\n')
    run('openssl',['x509','-req','-in','server.csr','-CA','ca.crt','-CAkey','ca.key','-CAcreateserial','-days','1','-extfile','ext','-out','server.crt'])
    writeFileSync(join(dir,'trial.yaml'),`networks:
  default:
    internal: true
x-isolated: &isolated
  ports: !reset []
  restart: "no"
  environment:
    SSL_CERT_FILE: ${dir}/ca.crt
  volumes:
    - ${dir}/ca.crt:${dir}/ca.crt:ro
services:
  manager: *isolated
  setup:
    <<: *isolated
    command: ["--org","example"]
  fixture:
    image: node:26-alpine
    command: ["node","/trial.mjs","fixture"]
    networks:
      default:
        aliases: [api.github.com]
    volumes:
      - ${dir}:/test:ro
      - ${process.cwd()}/tests/compose-app.mjs:/trial.mjs:ro
      - ${process.cwd()}/.github/workflows:/workflows:ro
      - ${process.cwd()}/src/github/legacy:/legacy:ro
`)
    const probe=(service,url)=>compose(['exec','-T','fixture','node','/trial.mjs',service],url)
    compose(['up','-d','--no-build','fixture','setup'])
    const address=await link(['logs','--no-log-prefix','setup'])
    probe('register',address)
    compose(['up','-d','--force-recreate','--no-deps','--no-build','setup'])
    const resumed=await link(['logs','--no-log-prefix','setup'],address)
    probe('setup',resumed)
    console.log('Registration, access recovery, pagination and explicit selection passed.')
    compose(['up','-d','--no-build','manager'])
    const args=['exec','-T','manager','cat','/data/dashboard.url']
    const initial=await link(args)
    probe('manager',initial)
    compose(['exec','-T','fixture','touch','/tmp/legacy'])
    const migrate=(...args)=>compose(['exec','-T','manager','gitterup','--data','/data','repos','migrate',...args])
    assert.match(migrate(),/Update gitterup-check.yml from ARM64/)
    assert.throws(()=>migrate('--patch','forward','--revision','old'),error=>String(error.stderr).includes('Revision changed'))
    const patch=direction=>migrate('--patch',direction,'--revision','revision')
    const forward=patch('forward'),rollback=patch('rollback')
    const folder=join(dir,'.github/workflows')
    mkdirSync(folder,{recursive:true})
    const original=readFileSync('src/github/legacy/gitterup-check.yml')
    writeFileSync(join(folder,'gitterup-check.yml'),original)
    writeFileSync(join(folder,'old build.yaml'),'jobs: {build: {runs-on: ubuntu-latest}}')
    const apply=diff=>run('git',['apply','--no-index','-'],diff)
    apply(forward)
    for(const file of ['gitterup-check.yml','gitterup-project.yml']){
      assert.deepEqual(readFileSync(join(folder,file)),readFileSync(join('.github/workflows',file)))
    }
    apply(rollback)
    assert.deepEqual(readFileSync(join(folder,'gitterup-check.yml')),original)
    assert.ok(!existsSync(join(folder,'gitterup-project.yml')))
    assert.equal(readFileSync(join(folder,'old build.yaml'),'utf8'),'jobs: {build: {runs-on: ubuntu-latest}}')
    compose(['exec','-T','fixture','rm','/tmp/legacy'])
    console.log('Migration and rollback restored the original files. Stale export rejected.')
    compose(['exec','-T','manager','sh','-ec','test -r /keys/11.pem && test ! -w /keys/11.pem && ! grep -r -q "PRIVATE KEY" /data'])
    compose(['restart','-t','1','manager'])
    const restarted=await link(args,initial)
    compose(['exec','-T','fixture','touch','/tmp/denied'])
    probe('manager',restarted)
    compose(['exec','-T','fixture','rm','/tmp/denied'])
    probe('manager',restarted)
    console.log('Read-only signing, denied project, restored access and manager restart passed.')

    // Keep the fixture alive to verify signatures after restoring to empty volumes.
    compose(['stop','-t','1','manager'])
    const archive=compose(['run','--rm','-T','--no-deps','--entrypoint','tar','manager',
      '-C','/','--exclude=data/dashboard.url','--exclude=data/manager.lock','-cf','-','data','keys'],undefined,null)
    writeFileSync(join(dir,'restore.yaml'),`services:
  setup:
    volumes: [restored-state:/data, restored-keys:/keys]
  manager:
    volumes: [restored-state:/data, restored-keys:/keys:ro]
volumes:
  restored-state:
  restored-keys:
`)
    options.push('-f',dir+'/restore.yaml')
    compose(['run','--rm','-T','--no-deps','--entrypoint','sh','setup','-ec',
      'cd / && test -z "$(ls -A /data)" && test -z "$(ls -A /keys)" && tar -xf - && test ! -e /data/dashboard.url'],archive)
    compose(['up','-d','--no-build','manager'])
    const restored=await link(args)
    probe('manager',restored)
    probe('add',restored)
    compose(['restart','-t','1','manager'])
    const before=await link(args,restored)
    probe('added',before)
    const cli=(...commands)=>compose(['exec','-T','manager','gitterup','--data','/data',...commands])
    const loadOrg=name=>cli('repos','load-organization',name)
    assert.throws(()=>loadOrg('missing'))
    assert.throws(()=>loadOrg('../invalid'))
    assert.throws(()=>compose(['run','--rm','-T','--no-deps','setup','--add','--org','Example']))
    assert.throws(()=>compose(['run','--rm','-T','--no-deps','setup','--org','second']))
    // Exercise the exact operator command against the isolated, restored stack.
    const config=compose(['--profile','setup','config'])
    writeFileSync(join(dir,'compose.app.yaml'),config)
    writeFileSync(join(dir,'compose-app.sh'),readFileSync(process.cwd()+'/compose-app.sh'))
    const setup=spawn('sh',['compose-app.sh','second'],{cwd:dir,
      env:{...process.env,COMPOSE_PROJECT_NAME:name},stdio:['ignore','pipe','ignore'],timeout:60000})
    const finished=new Promise(resolve=>setup.once('exit',resolve))
    let output=''
    setup.stdout.on('data',chunk=>output+=chunk)
    try{
      for(let i=0;i<100&&!output.includes('127.0.0.1:5785/')&&setup.exitCode===null;i++)await wait(150)
      const setupLink=output.match(/http:\/\/127\.0\.0\.1:5785\/[^\s]+/)?.[0]
      assert.ok(setupLink,'Organization setup link missing')
      const container=run('docker',['ps','-q','--filter','label=com.docker.compose.project='+name,
        '--filter','label=com.docker.compose.service=setup']).trim()
      const host=run('docker',['inspect','--format','{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}',container]).trim()
      assert.throws(()=>loadOrg('example'))
      probe('added',before)
      compose(['exec','-T','fixture','node','/trial.mjs','second',host],setupLink)
      assert.equal(await finished,0)
      assert.ok(output.includes('Organization connected'))
    }finally{
      if(setup.exitCode===null)setup.kill()
    }
    loadOrg('Second')
    assert.ok(compose(args).trim()===before,'Unexpected manager restart')
    probe('both',before)
    compose(['exec','-T','manager','sh','-ec','test ! -w /keys/12.pem && ! cmp -s /keys/11.pem /keys/12.pem && ! grep -r -q "PRIVATE KEY" /data'])
    compose(['restart','-t','1','manager'])
    probe('both',await link(args,before))
    const verify=(name)=>cli(...(name?['--selected',name]:[]),'repos','verify')
    const mark=(action,file)=>compose(['exec','-T','fixture',action,'/tmp/'+file])
    const alerts=()=>cli('alerts')
    assert.equal(verify().match(/runner list readable/g).length,3)
    // Temporarily move only the first fixture's synthetic key. A fresh
    // verification must distinguish local storage failure from GitHub denial.
    const moveKey=(from,to)=>compose(['run','--rm','-T','--no-deps','--entrypoint','mv','setup',from,to])
    moveKey('/keys/11.pem','/keys/held')
    try{
      assert.throws(()=>verify(),error=>{
        assert.equal(error.stdout.match(/matching key volume/g)?.length,2)
        assert.match(error.stdout,/second\/site · Project and runner list readable/)
        assert.doesNotMatch(error.stdout,/PRIVATE KEY|\/keys\/|access_tokens|GitHub denied/)
        return true
      })
      assert.equal(alerts().trim().split('\n').length,2)
    }finally{
      moveKey('/keys/held','/keys/11.pem')
    }
    assert.equal(verify().match(/runner list readable/g).length,3)
    assert.equal(alerts().trim(),'No projects need attention.')
    console.log('Missing key detected for only its projects and restored without restart.')
    // The ordinary project clients have warm caches. Verification must still
    // see a denial from a new token request and continue to the next account.
    mark('touch','expired')
    assert.throws(()=>verify(),error=>{
      assert.match(error.stdout,/example\/site · .*expiration time/)
      assert.equal(error.stdout.match(/runner list readable/g)?.length,2)
      assert.doesNotMatch(error.stdout,/expired-private-value|access_tokens/)
      return true
    })
    mark('rm','expired')
    assert.equal(verify().match(/runner list readable/g).length,3)
    console.log('Expired access stopped only the affected project. Fresh access restored it.')
    mark('touch','denied')
    assert.throws(()=>verify(),error=>{
      assert.match(error.stdout,/example\/site · GitHub couldn’t grant access/)
      assert.match(error.stdout,/second\/site · Project and runner list readable/)
      assert.doesNotMatch(error.stdout,/private test response|selected-only|access_tokens/)
      return true
    })
    assert.equal(alerts().trim(),'example/site · GitHub access check failed')
    mark('touch','no-runners')
    assert.throws(()=>verify('second/site'),error=>error.stdout.includes('GitHub denied access')&&!error.stdout.includes('private runner response'))
    assert.equal(alerts().trim().split('\n').length,2)
    mark('rm','denied')
    verify(project)
    assert.equal(alerts().trim(),'second/site · GitHub access check failed')
    mark('rm','no-runners')
    verify('second/site')
    assert.equal(alerts().trim(),'No projects need attention.')
    probe('both',compose(args))
    console.log('Setup and later additions rejected inaccessible runner lists and recovered after access was restored.')
    console.log('Fresh project credentials, isolated read failures, runner list denial and recovery passed.')
    console.log('Two separate signing keys, live organization addition, locked setup and restart passed.')
    console.log('A second project joined without restart and retained its separate permissions after restart.')
    console.log('Restored the selection and signing key on two fresh volumes.')
  }finally{
    try{
      const remove=['--profile','setup','down','--volumes','--timeout','1']
      compose(remove)
      // Compose only deletes volumes used by the current service definitions.
      if(options.at(-1).endsWith('/restore.yaml')){
        options.splice(-2)
        compose(remove)
      }
    }
    finally{rmSync(dir,{recursive:true,force:true})}
  }
}

if(process.argv[2]==='fixture')fixture()
else if(process.argv[2])await visit(process.argv[2],process.argv[3])
else await trial()
