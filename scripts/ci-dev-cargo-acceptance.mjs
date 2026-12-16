#!/usr/bin/env node
// Explicit, offline acceptance with real Cargo. No product tests are moved or built.
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { execFileSync } from 'node:child_process';
import { normalizeMetadata } from './ci-dev-collect.mjs';
import { planDev } from './ci-dev-plan.mjs';
import { runLane, verifyPlan } from './ci-dev-run.mjs';

const temp = realpathSync(mkdtempSync(join(tmpdir(), 'akra-target-')));
const run = (file,args,cwd,env=process.env) => execFileSync(file,args,{cwd,encoding:'utf8',
  env:{...env,CARGO_NET_OFFLINE:'true',CARGO_TARGET_DIR:join(cwd,'target')}});
const headPath = join(temp,'head');

function snapshot(dir, moved) {
  const write = (file, source) => {
    mkdirSync(dirname(join(dir,file)),{recursive:true});
    writeFileSync(join(dir,file), source);
  };
  write('Cargo.toml', '[workspace]\nmembers=[".", "leaf"]\nresolver="3"\n' +
    '[package]\nname="akra-ade"\nversion="0.1.0"\nedition="2024"\n[[bin]]\nname="akra"\npath="src/main.rs"\n');
  write('src/main.rs', 'fn main() {}');
  write('src/lib.rs', '/// ~~~\n/// assert!(true);\n/// ~~~\npub fn documented() {}\n' +
    '#[cfg(test)] mod smoke { #[test] fn root_case() {} }\n' +
    '#[cfg(unix)] #[test] #[ignore] fn unix_helper() { panic!() }');
  write('tests/live.rs', '#[test] fn root_integration() {}');
  write('leaf/Cargo.toml', '[package]\nname="leaf"\nversion="0.1.0"\nedition="2024"\n' +
    '[features]\nmigration=[]\n' + (moved ?
      '[[test]]\nname="live"\npath="contracts/explicit.rs"\nrequired-features=["migration"]\n' : ''));
  write('leaf/src/lib.rs', '#[test] fn member_case() {}');
  write(moved ? 'leaf/contracts/explicit.rs' : 'tests/previous.rs',
    (moved ? '#[cfg(not(feature="migration"))] compile_error!("missing feature");\n' : '') +
    '#[test] fn moved_case() {}\n#[test] #[ignore] fn manual() { panic!() }');
  run('cargo',['generate-lockfile','--offline'],dir);
  run('cargo',['fmt','--all'],dir);
  const raw = run('cargo',['metadata','--offline','--locked','--no-deps','--all-features','--format-version','1'],dir);
  return normalizeMetadata(JSON.parse(raw),dir);
}
function workspace(dir, ignored) {
  const stdout = run('cargo',['test','--workspace','--locked','--all-features','--lib','--tests',
    '--','--list','--format','terse',...(ignored ? ['--ignored'] : [])],dir);
  return [...stdout.matchAll(/^(.+): test\r?$/gm)].map(m=>m[1]).sort();
}
try {
  const oldPath = join(temp,'old');
  const base = snapshot(oldPath,false), head = snapshot(headPath,true);
  const names = workspace(headPath,false), ignored = workspace(headPath,true);
  assert.deepEqual(workspace(oldPath,false),names);
  assert.deepEqual(workspace(oldPath,true),ignored);
  assert.deepEqual(ignored,process.platform==='win32'?['manual']:['manual','unix_helper']);
  const runnable = names.filter(n=>!ignored.includes(n));
  const target = (snapshot,pkg,name) => ({package:pkg,...snapshot.packages.find(p=>p.name===pkg)
    .targets.find(t=>t.kind==='test'&&t.name===name)});
  const policy = {schemaVersion:1,revision:2,rootPackage:'akra-ade',rootPreFilters:['smoke::'],
    rootAfterFilters:['smoke::'],rootAfterIntegrationTargets:['previous','live'],rootDeferredFilters:[],
    rootModuleMinimumDepth:3,rootMaximumDirectTests:30,integrationTransfers:[{
      from:target(base,'akra-ade','previous'),to:target(head,'leaf','live'),
      cases:['moved_case','manual'].map(name=>({before:name,after:name,ignored:name==='manual'})),
    }]};
  for (const [stage,bootstrap] of [['pre',false],['after',false],['after',true]]) {
    const input={base:bootstrap?head:base,head,policy,stage,mode:bootstrap?'bootstrap':'incremental',
      bootstrapPolicy:base,baseSha:bootstrap?null:'a'.repeat(40),sourceSha:'b'.repeat(40),sourceTreeSha:'c'.repeat(40),
      changes:bootstrap?[]:[{status:'R091',oldPath:'tests/previous.rs',path:'leaf/contracts/explicit.rs'},
        {status:'M',path:'leaf/Cargo.toml'},{status:'M',path:'tests/live.rs'}]};
    const plan=verifyPlan(input,planDev(input),{policy});
    const result=runLane(plan,'rust',headPath,run);
    const executed=result.commands.filter(c=>c.args[0]==='--exact').flatMap(c=>c.args.slice(2)).sort();
    assert.deepEqual(executed,runnable);
    assert.equal(result.tests.executed,runnable.length);
    console.log(stage,plan.mode,{executed,ignored});
  }
  assert.match(run('cargo',['test','--workspace','--locked','--all-features','--doc'],headPath), /1 passed; 0 failed/);
  console.log('Workspace doctest passed separately.');
} finally {
  rmSync(temp,{recursive:true,force:true});
}
