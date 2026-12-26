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
const step = workflow.split('      - name: Run project tests\n        shell: bash\n        run: |\n')[1]
assert.ok(step, 'Missing test step')
const script = step.replace(/^          /gm,'')
const cwd = mkdtempSync(join(tmpdir(),'gu-project-'))
const env = {PATH: process.env.PATH, HOME: cwd, npm_config_offline: 'true'}
function run(expected) {
  const result = spawnSync('bash',['-eo','pipefail','-c',script],{cwd,env,encoding:'utf8'})
  assert.equal(result.status,expected,result.stdout+result.stderr)
}
function file(name,contents) {
  writeFileSync(join(cwd,name),contents)
}
try {
  run(1)
  file('package.json',JSON.stringify({name:'sample',version:'1.0.0',scripts:{test:'node test.cjs'}}))
  file('test.cjs',"require('node:fs').writeFileSync('ran','yes')")
  run(1)
  file('package-lock.json',JSON.stringify({name:'sample',version:'1.0.0',lockfileVersion:3,packages:{'':{name:'sample',version:'1.0.0'}}}))
  run(0)
  assert.equal(readFileSync(join(cwd,'ran'),'utf8'),'yes')
  file('test.cjs','process.exit(1)')
  run(1)
  mkdirSync(join(cwd,'.gitterup'))
  file('.gitterup/check.sh','')
  run(1)
  file('.gitterup/check.sh','false | true\necho unreachable\n')
  run(1)
  file('.gitterup/check.sh','echo custom > ran\n')
  run(0)
  assert.equal(readFileSync(join(cwd,'ran'),'utf8').trim(),'custom')
  const starter=readFileSync(new URL('../src/github/npm-folder.sh',import.meta.url),'utf8')
  file('.gitterup/check.sh',starter.replace('__FOLDER__','apps/site/web'))
  run(1)
  mkdirSync(join(cwd,'apps/site/web'),{recursive:true})
  for(const name of ['package.json','package-lock.json'])file('apps/site/web/'+name,readFileSync(join(cwd,name)))
  file('apps/site/web/test.cjs',"require('node:fs').writeFileSync('ran','nested')")
  run(0)
  assert.equal(readFileSync(join(cwd,'apps/site/web/ran'),'utf8'),'nested')
  file('apps/site/web/test.cjs','process.exit(1)')
  run(1)
  assert.equal(readFileSync(join(cwd,'ran'),'utf8').trim(),'custom')
  console.log('Project workflow passed missing, npm, failure, custom script and nested folder checks.')
} finally {
  rmSync(cwd,{recursive:true,force:true})
}
