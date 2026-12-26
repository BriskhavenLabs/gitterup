/**
 * Run the built Mac window against temporary loopback pages in an isolated
 * home folder. An optional argument selects a local app bundle.
 * Check that a new port or session reloads the same window. No real GitHub credentials, manager or login service needed.
 * Exits nonzero on a missing bundle, early exit or missed page load.
 */
import assert from 'node:assert/strict'
import {spawn} from 'node:child_process'
import {randomUUID} from 'node:crypto'
import {once} from 'node:events'
import {mkdir,mkdtemp,rename,rm,writeFile} from 'node:fs/promises'
import {createServer} from 'node:http'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {setTimeout as delay} from 'node:timers/promises'

assert.equal(process.platform,'darwin')
assert.ok(process.argv.length<=3,'Expected at most one app path')
const app=process.argv[2]||'target/release/bundle/macos/GitterUp.app'
const home=await mkdtemp(join(tmpdir(),'gu-reconnect-'))
const data=join(home,'Library','Application Support','gitterup')
const servers=[]
let child
try{
  await mkdir(data,{recursive:true})
  const address=async()=>{
    const server=createServer()
    servers.push(server)
    server.listen(0,'127.0.0.1')
    await once(server,'listening')
    return server
  }
  // A second loopback server must never replace the dashboard. Use a
  // real click in the Mac window, with no external site or browser launcher.
  const other=await address()
  let crossed=false
  other.on('request',(_,res)=>{crossed=true;res.end('Unexpected navigation')})
  const visit=async server=>{
    const key=randomUUID().replaceAll('-','')
    const link='http://127.0.0.1:'+server.address().port+'/#'+key
    let ready=false
    server.removeAllListeners('request')
    server.on('request',(req,res)=>{
      res.setHeader('Cache-Control','no-store')
      if(req.url==='/ready'){ready=true;res.end();return}
      res.setHeader('Content-Type','text/html')
      res.end(`<title>Test connection</title>
        <a id="link" href="http://127.0.0.1:${other.address().port}/blocked" target="_self" rel="noopener noreferrer">Other origin</a>
        <script>
          if(window.isTauri && location.hash==='#${key}'){
            document.getElementById('link').click()
            setTimeout(()=>fetch('/ready'),250)
          }
        </script>`)
    })
    await writeFile(join(data,'next'),link,{mode:0o600})
    await rename(join(data,'next'),join(data,'dashboard.url'))
    if(!child){
      const env={HOME:home,CFFIXED_USER_HOME:home,PATH:'/usr/bin:/bin',TMPDIR:tmpdir()}
      child=spawn(join(app,'Contents','MacOS','gitterup-desktop'),[],{env,stdio:'ignore'})
    }
    for(let i=0;i<100&&!ready;i++){
      assert.equal(child.exitCode,null)
      await delay(100)
    }
    assert.equal(crossed,false,'The dashboard left its local origin')
    assert.ok(ready,'The desktop window did not load the new local session')
  }
  const first=await address()
  await visit(first)
  console.log('Initial dashboard loaded')
  first.close()
  const second=await address()
  await visit(second)
  console.log('New port loaded')
  await visit(second)
  console.log('Same port with a new session loaded')
}finally{
  if(child?.pid && child.exitCode===null && !child.signalCode){
    const stopped=once(child,'exit')
    child.kill()
    await stopped
  }
  for(const server of servers){server.close();server.closeAllConnections()}
  await rm(home,{recursive:true,force:true})
}
