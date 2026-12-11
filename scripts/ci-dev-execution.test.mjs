import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync,mkdirSync,readFileSync,writeFileSync,rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join,resolve,dirname } from 'node:path';
import { command,parseNameStatusZ,normalizeMetadata,collectInput,assertCheckout } from './ci-dev-collect.mjs';
import { planDev } from './ci-dev-plan.mjs';
import { runLane,verifyPlan } from './ci-dev-run.mjs';

const policy=JSON.parse(readFileSync(new URL('./ci-dev-policy.json',import.meta.url),'utf8'));
function metadata(root) {
  return {workspace_root:root,target_directory:join(root,'target'),workspace_members:['root','member'],packages:[
    {id:'root',name:'akra-ade',manifest_path:join(root,'Cargo.toml'),targets:[{name:'akra_ade',kind:['lib'],test:true,src_path:join(root,'src/lib.rs')},
      ...policy.rootAfterIntegrationTargets.map(name=>({name,kind:['test'],test:true,src_path:join(root,'tests/'+name+'.rs')}))],
    dependencies:[{name:'issue-alias',path:join(root,'crates/issue-core'),source:null,kind:'dev',optional:true,target:'cfg(windows)'}]},
    {id:'member',name:'akra-issue-core',manifest_path:join(root,'crates/issue-core/Cargo.toml'),targets:[{name:'akra_issue_core',kind:['lib'],test:true,src_path:join(root,'crates/issue-core/src/lib.rs')}],dependencies:[]},
  ]};
}
test('NUL diff parsing preserves spaces rename sides and deletion',()=>{
  assert.deepEqual(parseNameStatusZ('R100\0old file.rs\0new file.rs\0D\0gone.rs\0'),[{status:'R100',oldPath:'old file.rs',path:'new file.rs'},{status:'D',path:'gone.rs'}]);
  // git zero-pads rename scores below 100 (R099, C075).
  assert.deepEqual(parseNameStatusZ('R099\0a.ts\0b.ts\0C075\0c.ts\0d.ts\0'),[{status:'R099',oldPath:'a.ts',path:'b.ts'},{status:'C075',oldPath:'c.ts',path:'d.ts'}]);
  assert.deepEqual(parseNameStatusZ(''),[]);assert.throws(()=>parseNameStatusZ('M\0some.rs'),/NUL/);assert.throws(()=>parseNameStatusZ('R100\0old.rs\0'),/incomplete/);
});
test('rename/copy similarity is numeric and bounded, with both paths required',()=>{
  for(const status of ['R000','C001','R099','C100','R9','C99','R','C']){
    assert.deepEqual(parseNameStatusZ(status+'\0old\0new\0'),[{status,oldPath:'old',path:'new'}]);
  }
  for(const status of ['R101','C999','R1000','R-01','C1x','M099']){
    assert.throws(()=>parseNameStatusZ(status+'\0old\0new\0'),/unsupported Git status/);
  }
});
test('optional target-specific aliased dev dependencies remain in the workspace graph',()=>{
  const root=resolve('/tmp/ci-meta'),snap=normalizeMetadata(metadata(root),root,{verifyFilesystem:false});
  assert.deepEqual(snap.packages.find(p=>p.name==='akra-ade').dependencies,['akra-issue-core']);
});
test('workspace packages use ordinal order instead of locale collation',()=>{
  const root=resolve('/tmp/ci-meta'),m=metadata(root);
  m.packages[1].name='Zeta';
  const snap=normalizeMetadata(m,root,{verifyFilesystem:false});
  assert.deepEqual(snap.packages.map(p=>p.name),['Zeta','akra-ade']);
  assert.deepEqual(snap.packages.find(p=>p.name==='akra-ade').dependencies,['Zeta']);
});
test('external inputs and incomplete metadata fail rather than producing a partial graph',()=>{
  const root=resolve('/tmp/ci-meta'),m=metadata(root);m.packages[0].dependencies[0].path=resolve('/tmp/external');
  assert.throws(()=>normalizeMetadata(m,root,{verifyFilesystem:false}),/outside checkout/);
  const target=metadata(root);target.packages[1].targets[0].src_path=join(root,'src/other.rs');
  assert.throws(()=>normalizeMetadata(target,root,{verifyFilesystem:false}),/outside checkout/);
  const incomplete=metadata(root);incomplete.packages.pop();assert.throws(()=>normalizeMetadata(incomplete,root,{verifyFilesystem:false}),/omitted/);
});
test('custom cache target directory does not change source ownership',()=>{
  const root=resolve('/tmp/ci-meta'),m=metadata(root);m.target_directory=resolve('/tmp/shared-build-cache');
  assert.equal(normalizeMetadata(m,root,{verifyFilesystem:false}).packages.length,2);
});
test('collector binds real Git source tree cumulative diff and clean snapshots without requiring Cargo/network',()=>{
  const temp=mkdtempSync(join(tmpdir(),'ci-dev-collector-')),seed=join(temp,'seed'),base=join(temp,'base'),source=join(temp,'source');
  mkdirSync(seed);const git=(cwd,args)=>command('git',args,cwd).trim();
  const write=(file,contents)=>{mkdirSync(dirname(file),{recursive:true});writeFileSync(file,contents);};
  try {
    git(seed,['init','--quiet']);git(seed,['config','user.name','CI fixture']);git(seed,['config','user.email','fixture@localhost.invalid']);
    write(join(seed,'Cargo.toml'),'[package]\nname="akra-ade"\n');write(join(seed,'Cargo.lock'),'# fixture\n');write(join(seed,'src/lib.rs'),'// initial\n');
    write(join(seed,'crates/issue-core/Cargo.toml'),'[package]\nname="akra-issue-core"\n');write(join(seed,'crates/issue-core/src/lib.rs'),'// initial\n');
    for(const target of policy.rootAfterIntegrationTargets)write(join(seed,'tests/'+target+'.rs'),'// fixture\n');
    write(join(seed,'scripts/ci-dev-policy.json'),JSON.stringify(policy));git(seed,['add','.']);git(seed,['commit','--quiet','-m','base']);
    const baseSha=git(seed,['rev-parse','HEAD']);git(temp,['clone','--quiet',seed,base]);git(temp,['clone','--quiet',seed,source]);
    git(source,['config','user.name','CI fixture']);git(source,['config','user.email','fixture@localhost.invalid']);
    write(join(source,'crates/issue-core/src/lib.rs'),'// earlier canceled change\n');git(source,['add','.']);git(source,['commit','--quiet','-m','earlier']);
    write(join(source,'src/lib.rs'),'// latest change\n');git(source,['add','.']);git(source,['commit','--quiet','-m','latest']);
    const sourceSha=git(source,['rev-parse','HEAD']);
    const args={basePath:base,sourcePath:source,baseSha,sourceSha,policyPath:join(base,'scripts/ci-dev-policy.json'),stage:'after',policyDigest:'d'.repeat(64)};
    const cargo=(file,argv,cwd)=>{assert.equal(file,'cargo');assert.ok(argv.includes('--locked'));assert.ok(argv.includes('--all-features'));return JSON.stringify(metadata(cwd));};
    const i=collectInput(args,cargo),p=verifyPlan(i,planDev(i));
    assert.equal(i.sourceTreeSha,git(source,['rev-parse','HEAD^{tree}']));assert.equal(i.changes.length,2);assert.equal(p.policyDigest,'d'.repeat(64));
    assert.equal(p.rootRequired,true);assert.deepEqual(p.unitPackages,['akra-issue-core']);
    assert.throws(()=>collectInput({...args,bootstrap:true},cargo),/bootstrap base checkout/);
    assert.throws(()=>assertCheckout(source,baseSha),/SHA mismatch/);
    write(join(source,'untracked.txt'),'unexpected');assert.throws(()=>collectInput(args,cargo),/clean/);
  }finally{rmSync(temp,{recursive:true,force:true});}
});
test('after lane executes consumer catalog integration targets actual build and startup',()=>{
  const m=metadata('/fixture'),snapshot=normalizeMetadata(m,'/fixture',{verifyFilesystem:false});
  const i={stage:'after',mode:'incremental',baseSha:'a'.repeat(40),sourceSha:'b'.repeat(40),sourceTreeSha:'c'.repeat(40),base:snapshot,head:snapshot,changes:[{status:'M',path:'crates/issue-core/src/lib.rs'}],policy};
  const p=planDev(i),calls=[];
  const architectureCases=Array.from({length:153},(_,index)=>'architecture_case_'+String(index).padStart(3,'0'));
  const artifact=(pkgId,name,kind,executable,test=true)=>({reason:'compiler-artifact',package_id:pkgId,target:{name,kind:[kind]},profile:{test},executable});
  const fake=(file,args)=>{
    calls.push({file,args});
    if(file==='cargo'&&args[0]==='check')return '';
    if(file==='cargo'&&args[0]==='metadata')return JSON.stringify(m);
    if(file==='cargo'&&args[0]==='build')return JSON.stringify(artifact('root','akra','bin','/fake/akra',false));
    if(file==='cargo'&&args.includes('--test')) {
      const names=args.flatMap((arg,index)=>arg==='--test'?[args[index+1]]:[]);
      return names.map(name=>JSON.stringify(artifact('root',name,'test','/fake/'+name))).join('\n');
    }
    if(file==='cargo')return [artifact('member','akra_issue_core','lib','/fake/member'),artifact('root','akra_ade','lib','/fake/root')].map(JSON.stringify).join('\n');
    if(args.includes('--help'))return 'Usage: akra';
    if(args.includes('--ignored'))return '';
    if(args.includes('--list')) {
      const names=file==='/fake/architecture_boundaries' ? architectureCases
        : file==='/fake/root' ? p.rootFilters.map(f=>f+'case') : ['one'];
      return names.map(n=>n+': test\n').join('');
    }
    return 'test result: ok. '+(args.length-2)+' passed; 0 failed; 0 ignored;';
  };
  const r=runLane(p,'rust','/fixture',fake);
  assert.ok(r.tests.selected>=9);assert.equal(r.tests.selected,r.tests.executed);
  const batches=calls.filter(c=>c.file==='/fake/architecture_boundaries'&&c.args.includes('--exact'))
    .map(c=>c.args.slice(2));
  assert.deepEqual(batches.map(names=>names.length),process.platform==='linux'?[153]:[48,48,48,9]);
  assert.deepEqual(batches.flat(),architectureCases);
  const integrationBuilds=calls.filter(c=>c.file==='cargo'&&c.args.includes('--test'));
  assert.deepEqual(integrationBuilds.map(({args})=>args.flatMap((arg,index)=>arg==='--test'?[args[index+1]]:[])),
    [p.rootIntegrationTargets]);
  for(const target of p.rootIntegrationTargets) {
    assert.ok(calls.some(c=>c.file==='/fake/'+target&&c.args.includes('--exact')),target);
  }
  assert.ok(calls.some(c=>c.file==='cargo'&&c.args[0]==='build'));
  assert.ok(calls.some(c=>c.file==='/fake/akra'&&c.args[0]==='--help'));
});
test('an artifact from another package cannot stand in for the expected unit test',()=>{
  const m=metadata('/fixture'),snapshot=normalizeMetadata(m,'/fixture',{verifyFilesystem:false});
  const p=planDev({stage:'pre',mode:'incremental',baseSha:'a'.repeat(40),sourceSha:'b'.repeat(40),sourceTreeSha:'c'.repeat(40),base:snapshot,head:snapshot,changes:[{status:'M',path:'crates/issue-core/src/lib.rs'}],policy});
  assert.throws(()=>runLane(p,'rust','/fixture',(file,args)=>args[0]==='metadata'?JSON.stringify(m):args[0]==='check'?'':JSON.stringify({reason:'compiler-artifact',package_id:'wrong',target:{name:'akra_issue_core',kind:['lib']},profile:{test:true},executable:'/fake'})),/Expected one executable/);
});
