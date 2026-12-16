#!/usr/bin/env node
// Explicit, offline acceptance with real Cargo. No product tests are moved or built.
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { execFileSync } from 'node:child_process';
import { command, normalizeMetadata } from './ci-dev-collect.mjs';
import { compareContractInventory, parseTestInventory } from './ci-contract-targets.mjs';
import { planDev } from './ci-dev-plan.mjs';
import { runLane, verifyPlan } from './ci-dev-run.mjs';

const temp = realpathSync(mkdtempSync(join(tmpdir(), 'akra-target-')));
const headPath = join(temp,'head'), oldPath=join(temp,'old');
function run(file,args,cwd,env=process.env) {
  const target=env===process.env ? join(cwd,'target') : env.CARGO_TARGET_DIR;
  return execFileSync(file,args,{cwd,encoding:'utf8',env:{...env,CARGO_NET_OFFLINE:'true',CARGO_TARGET_DIR:target}});
}

function snapshot(dir, moved) {
  const write = (file, source) => {
    mkdirSync(dirname(join(dir,file)),{recursive:true});
    writeFileSync(join(dir,file), source);
  };
  const check = who=>'assert_eq!(std::fs::read_to_string("identity.txt").unwrap(), "'+who+'");';
  write('identity.txt','root');
  write('leaf/identity.txt','member');
  write('.gitignore','/target/\n');
  write('Cargo.toml', '[workspace]\nmembers=[".", "leaf"]\nresolver="3"\n' +
    '[package]\nname="akra-ade"\nversion="0.1.0"\nedition="2024"\n[[bin]]\nname="akra"\npath="src/main.rs"\n');
  write('src/main.rs', 'fn main() {}');
  write('src/lib.rs', '/// ~~~\n/// assert!(true);\n/// ~~~\npub fn documented() {}\n' +
    '#[cfg(test)] mod smoke { #[test] fn root_case() {} }\n' +
    '#[cfg(unix)] #[test] #[ignore] fn unix_helper() { panic!() }');
  write('tests/live.rs', '#[test] fn common() {'+check('root')+'}\n' +
    '#[test] fn manual() {}\n#[test] #[ignore] fn shared_case() { panic!() }');
  write('leaf/Cargo.toml', '[package]\nname="leaf"\nversion="0.1.0"\nedition="2024"\n' +
    '[features]\nmigration=[]\n' + (moved ?
      '[[test]]\nname="live"\npath="contracts/explicit.rs"\nrequired-features=["migration"]\n' : ''));
  write('leaf/src/lib.rs', '#[test] fn member_case() {'+check('member')+'}');
  write(moved ? 'leaf/contracts/explicit.rs' : 'tests/previous.rs',
    (moved ? '#[cfg(not(feature="migration"))] compile_error!("missing feature");\n' : '') +
    '#[test] fn common() {'+check(moved?'member':'root')+'}\n' +
    '#[test] fn shared_case() {}\n#[test] #[ignore] fn manual() { panic!() }');
  run('cargo',['generate-lockfile','--offline'],dir);
  run('cargo',['fmt','--all'],dir);
  const raw = run('cargo',['metadata','--offline','--locked','--no-deps','--all-features','--format-version','1'],dir);
  return JSON.parse(raw);
}
function executables(raw,output) {
  const byFile=new Map();
  for (const item of output.split(/\r?\n/).filter(Boolean).map(JSON.parse)) {
    if(item.reason!=='compiler-artifact'||!item.profile.test||!item.executable) continue;
    const pkg=raw.packages.find(p=>p.id===item.package_id);
    assert.ok(pkg);
    byFile.set(item.executable,{package:pkg.name,cwd:dirname(pkg.manifest_path),
      target:{kind:item.target.kind[0],name:item.target.name}});
  }
  return byFile;
}
const entry=(owner,name,ignored)=>({package:owner.package,target:owner.target,name,ignored});
const cases=(owner,inventory,ignored)=>inventory.map(name=>entry(owner,name,ignored.includes(name)));

function workspace(raw) {
  const output=run('cargo',['test','--workspace','--locked','--all-features','--lib','--tests',
    '--no-run','--message-format=json'],raw.workspace_root);
  const result=[];
  for(const [file,owner] of executables(raw,output)) {
    const list=flags=>parseTestInventory(run(file,['--list',...flags,'--format','terse'],owner.cwd));
    result.push(...cases(owner,list([]),list(['--ignored'])));
  }
  return result;
}

function validate(plan,raw,expected) {
  const byFile=new Map(),listed=new Map(),observed=[],executed=[];
  const capture=(file,args,cwd,env)=>{
    const owner=byFile.get(file);
    if(owner) assert.equal(cwd,owner.cwd,'wrong manifest directory for '+owner.package);
    const output=run(file,args,cwd,env);
    if(file==='cargo' && cwd===headPath && args.includes('--no-run')) {
      for(const [exe,pkg] of executables(raw,output)) byFile.set(exe,pkg);
    }
    if(owner && args.includes('--list')) {
      const names=parseTestInventory(output);
      if(args.includes('--ignored')) observed.push(...cases(owner,listed.get(file),names));
      else listed.set(file,names);
    }
    if(args[0]==='--exact') {
      assert.ok(owner,'only candidate targets may execute');
      executed.push(...args.slice(2).map(name=>entry(owner,name,false)));
    }
    return output;
  };
  const result=runLane(plan,'rust',headPath,capture,oldPath);
  const runnable=expected.filter(t=>!t.ignored);
  compareContractInventory(expected,observed);
  compareContractInventory(runnable,executed);
  assert.equal(result.tests.executed,runnable.length);
  assert.equal(result.previousInventories.length,1);
  console.log(plan.stage,plan.mode,{executed:executed.length,ignored:expected.length-runnable.length});
}

try {
  const old=snapshot(oldPath,false), current=snapshot(headPath,true);
  const git=(...args)=>command('git',args,oldPath).trim();
  git('init','--quiet');git('add','.');
  git('-c','user.name=Fixture','-c','user.email=fixture@localhost.invalid','commit','--quiet','-m','origin');
  const origin={sha:git('rev-parse','HEAD'),tree:git('rev-parse','HEAD^{tree}'),profile:'test',defaultFeatures:true,
    host:run('rustc',['-vV'],oldPath).match(/^host: (\S+)/m)[1]};
  const base=normalizeMetadata(old,oldPath),head=normalizeMetadata(current,headPath);
  const target=(snapshot,pkg,name)=>({package:pkg,...snapshot.packages.find(p=>p.name===pkg)
    .targets.find(t=>t.kind==='test'&&t.name===name)});
  const from=target(base,'akra-ade','previous'),to=target(head,'leaf','live');
  const before=workspace(old),after=workspace(current);
  // A policy upgrade can outlive the old target. Its immutable ancestor must
  // still be sufficient when both the rolling baseline and HEAD lack it.
  git('mv','tests/previous.rs','retired.rs');
  git('-c','user.name=Fixture','-c','user.email=fixture@localhost.invalid','commit','--quiet','-m','retire original target');
  assert.notEqual(git('rev-parse','HEAD'),origin.sha);
  const moved=before.filter(c=>c.package==='akra-ade' && c.target.name==='previous');
  assert.equal(moved.length,3);
  compareContractInventory(before,after,moved.map(c=>({from:c,to:entry({package:to.package,target:to},c.name,c.ignored)})));
  assert.equal(after.filter(t=>t.ignored).length,process.platform==='win32'?2:3);
  const policy={schemaVersion:1,revision:2,rootPackage:'akra-ade',rootPreFilters:['smoke::'],
    rootAfterFilters:['smoke::'],rootAfterIntegrationTargets:['previous','live'],rootDeferredFilters:[],
    rootModuleMinimumDepth:3,rootMaximumDirectTests:30,integrationTransfers:[{from,to,origin,
      cases:moved.map(c=>({before:c.name,after:c.name,ignored:c.ignored}))}]};
  for (const [stage,bootstrap] of [['pre',false],['after',false],['after',true]]) {
    const input={base:bootstrap?head:base,head,policy,stage,mode:bootstrap?'bootstrap':'incremental',
      bootstrapPolicy:head,baseSha:bootstrap?null:'a'.repeat(40),sourceSha:'b'.repeat(40),sourceTreeSha:'c'.repeat(40),
      changes:bootstrap?[]:[{status:'R091',oldPath:'tests/previous.rs',path:'leaf/contracts/explicit.rs'},
        {status:'M',path:'leaf/Cargo.toml'},{status:'M',path:'tests/live.rs'}]};
    const plan=verifyPlan(input,planDev(input),{policy});
    validate(plan,current,after);
    const changed=structuredClone(policy);
    changed.integrationTransfers[0].origin.sha=git('rev-parse','HEAD');
    assert.throws(()=>verifyPlan(input,plan,{policy:changed}),/trusted executor policy/);
    const invalid=structuredClone(plan);
    invalid.integrationTargets.find(t=>t.transfer).transfer.origin.tree='e'.repeat(40);
    assert.throws(()=>runLane(invalid,'rust',headPath,run,oldPath),/inventory tree mismatch/);
    if (bootstrap) {
      const partial=structuredClone(input);
      const rule=partial.policy.integrationTransfers[0];
      rule.cases=rule.cases.filter(c=>!c.ignored);
      const incomplete=verifyPlan(partial,planDev(partial),{policy:partial.policy});
      assert.throws(()=>runLane(incomplete,'rust',headPath,run,oldPath),/Missing test after extraction: manual/);
    }
  }
  assert.match(run('cargo',['test','--workspace','--locked','--all-features','--doc'],headPath), /1 passed; 0 failed/);
  console.log('Workspace doctest passed separately.');
} finally {
  rmSync(temp,{recursive:true,force:true});
}
