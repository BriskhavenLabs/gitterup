/**
 * Exercise the exact shell step shipped to other projects with local fixtures.
 * Run with Node, npm and Bash. No network, GitHub access or guest is required.
 * Fail if a project takes the wrong path or a failed test is reported as passing.
 */
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const workflow = readFileSync(new URL('../.github/workflows/gitterup-project.yml', import.meta.url),'utf8')
// Both checks must work on the same pool, even on a laptop testing one CPU.
const machine = readFileSync(new URL('../.github/workflows/gitterup-check.yml', import.meta.url),'utf8')
for (const source of [machine,workflow]) {
  assert.match(source,/runs-on: \[self-hosted, Linux, "\$\{\{ inputs.ticket/)
  const guard = source.match(/case "\$RUNNER_ARCH:.*?esac/s)?.[0]
  assert.ok(guard, 'Missing processor check')
  for (const [label,cpu,expected] of [
    ['ARM64','aarch64',0], ['X64','x86_64',0], ['ARM64','x86_64',1],
    ['X64','aarch64',1], ['X64','i686',1], ['','x86_64',1]
  ]) {
    const result = spawnSync('bash',['-eu','-c','uname() { echo "$CPU"; }\n'+guard],
      {env:{RUNNER_ARCH:label,CPU:cpu}})
    assert.equal(result.status,expected,label+' on '+cpu)
  }
}
// Run each shipped shell block separately, as GitHub does. Reject changes
// to the conditions instead of silently running a different set of steps.
const steps=workflow.slice(workflow.indexOf('      - name: Choose project tests')).trimEnd().split('      - name: ').slice(1).map(block=>{
  const [header,commands]=block.split('        run: |\n')
  const [name,condition,shell]=header.trimEnd().split('\n')
  assert.equal(shell,'        shell: bash')
  return {name,condition,script:commands.replace(/^          /gm,'')}
})
assert.deepEqual(steps.map(({name,condition})=>[name,condition]),[
  ['Choose project tests','        id: plan'],
  ['Install npm dependencies',"        if: steps.plan.outputs.kind == 'npm'"],
  ['Run npm tests',"        if: steps.plan.outputs.kind == 'npm'"],
  ['Run project tests',"        if: steps.plan.outputs.kind == 'script'"]
])
const cwd = mkdtempSync(join(tmpdir(),'gu-project-'))
const env = {PATH: process.env.PATH, HOME: cwd, npm_config_offline: 'true',GITHUB_OUTPUT:join(cwd,'plan')}
function run(expectedFailure=null) {
  writeFileSync(env.GITHUB_OUTPUT,'')
  let kind=''
  for(const step of steps){
    if(kind && !step.condition.endsWith("'"+kind+"'"))continue
    const result = spawnSync('bash',['-eo','pipefail','-c',step.script],{cwd,env,encoding:'utf8'})
    if(result.status!==0){
      assert.equal(result.status,1,result.stdout+result.stderr)
      assert.equal(step.name,expectedFailure,result.stdout+result.stderr)
      return
    }
    if(!kind){
      const plan=readFileSync(env.GITHUB_OUTPUT,'utf8').trim()
      assert.match(plan,/^kind=(npm|script)$/)
      kind=plan.slice(5)
    }
  }
  assert.equal(expectedFailure,null)
}
function file(name,contents) {
  writeFileSync(join(cwd,name),contents)
}
try {
  run('Choose project tests')
  file('package.json',JSON.stringify({name:'sample',version:'1.0.0',scripts:{test:'node test.cjs'}}))
  file('test.cjs',"require('node:fs').writeFileSync('ran','yes')")
  run('Choose project tests')
  file('package-lock.json','invalid')
  run('Install npm dependencies')
  assert.throws(()=>readFileSync(join(cwd,'ran')),{code:'ENOENT'})
  file('package-lock.json',JSON.stringify({name:'sample',version:'1.0.0',lockfileVersion:3,packages:{'':{name:'sample',version:'1.0.0'}}}))
  run()
  assert.equal(readFileSync(join(cwd,'ran'),'utf8'),'yes')
  file('test.cjs','process.exit(1)')
  run('Run npm tests')
  mkdirSync(join(cwd,'.gitterup'))
  file('.gitterup/check.sh','')
  run('Choose project tests')
  file('.gitterup/check.sh','false | true\necho unreachable\n')
  run('Run project tests')
  file('.gitterup/check.sh','echo custom > ran\n')
  run()
  assert.equal(readFileSync(join(cwd,'ran'),'utf8').trim(),'custom')
  const starter=readFileSync(new URL('../src/github/npm-folder.sh',import.meta.url),'utf8')
  file('.gitterup/check.sh',starter.replace('__FOLDER__','apps/site/web'))
  run('Run project tests')
  mkdirSync(join(cwd,'apps/site/web'),{recursive:true})
  for(const name of ['package.json','package-lock.json'])file('apps/site/web/'+name,readFileSync(join(cwd,name)))
  file('apps/site/web/test.cjs',"require('node:fs').writeFileSync('ran','nested')")
  run()
  assert.equal(readFileSync(join(cwd,'apps/site/web/ran'),'utf8'),'nested')
  file('apps/site/web/test.cjs','process.exit(1)')
  run('Run project tests')
  assert.equal(readFileSync(join(cwd,'ran'),'utf8').trim(),'custom')
  console.log('Project workflow passed missing, install failure, npm test failure, custom script and nested folder checks.')
} finally {
  rmSync(cwd,{recursive:true,force:true})
}
