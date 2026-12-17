#!/usr/bin/env node
import { execFileSync } from 'node:child_process';
import { appendFileSync, lstatSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { assert, compareStrings, planDev, validChangeStatus } from './ci-dev-plan.mjs';

export function checkedSha(value, label) {
  assert(typeof value === 'string' && /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/i.test(value), label + ': full commit SHA required');
  return value.toLowerCase();
}
export function command(file,args,cwd) {
  // Tests may be launched from a Git hook. Never route a fixture/checkout command to its parent's repository.
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^GIT_/i.test(key)));
  return execFileSync(file,args,{cwd,encoding:'utf8',shell:false,maxBuffer:32*1024*1024,env});
}
function inside(root,file) {
  const rel=relative(root,file);
  assert(rel==='' || (!isAbsolute(rel) && rel!=='..' && !rel.startsWith('..'+sep)), 'input outside checkout: '+file);
  return rel.split(sep).join('/') || '.';
}
export function parseNameStatusZ(text) {
  const parts=text.split('\0');
  assert(parts.pop()==='', 'NUL-terminated git diff required');
  const changes=[];
  while(parts.length) {
    const status=parts.shift();
    assert(validChangeStatus(status), 'unsupported Git status: '+status);
    if(/^[RC]/.test(status)) {
      const oldPath=parts.shift(),path=parts.shift();assert(oldPath&&path,'incomplete rename');changes.push({status,oldPath,path});
    } else { const path=parts.shift();assert(path,'incomplete change');changes.push({status,path}); }
  }
  return changes;
}
export function normalizeMetadata(meta,checkout,options={}) {
  const canonical=options.verifyFilesystem===false ? resolve : realpathSync;
  const root=canonical(checkout);
  assert(Array.isArray(meta?.packages)&&Array.isArray(meta.workspace_members),'complete cargo metadata required');
  assert(canonical(meta.workspace_root)===root,'workspace root mismatch');
  const members=new Set(meta.workspace_members),packages=meta.packages.filter(p=>members.has(p.id));
  assert(packages.length===members.size,'metadata omitted workspace member');
  const directories=new Map();
  for(const p of packages) {
    const packageDir=dirname(canonical(p.manifest_path));
    inside(root,packageDir);assert(!directories.has(packageDir),'duplicate package directory');directories.set(packageDir,p.name);
    assert(Array.isArray(p.targets),'missing Cargo targets');
    for(const target of p.targets) inside(packageDir,canonical(target.src_path));
    if(options.verifyFilesystem!==false) assert(!lstatSync(p.manifest_path).isSymbolicLink(),'symlink manifest unsupported');
  }
  return {packages:packages.map(p=>{
    assert(Array.isArray(p.dependencies),'missing Cargo dependencies');
    const dependencies=new Set();
    for(const d of p.dependencies) {
      if(d.path) {
        const location=canonical(d.path);inside(root,location);
        assert(directories.has(location),'path dependency must be a workspace member: '+d.name);
        dependencies.add(directories.get(location));
      } else assert(d.source!=null,'unresolved workspace dependency: '+d.name);
    }
    const targets=p.targets.map(t=>{
      assert(Array.isArray(t.kind)&&t.kind.length===1,'ambiguous Cargo target kind');
      return {kind:t.kind[0],name:t.name,srcPath:inside(root,canonical(t.src_path)),
        requiredFeatures:t['required-features']??[],test:t.test,doctest:t.doctest===true};
    });
    return {name:p.name,dir:inside(root,dirname(canonical(p.manifest_path))),dependencies:[...dependencies].sort(compareStrings),targets};
  }).sort((a,b)=>compareStrings(a.name,b.name))};
}
export function assertCheckout(directory,sha) {
  assert(command('git',['rev-parse','HEAD'],directory).trim().toLowerCase()===sha,'checkout SHA mismatch: '+directory);
  assert(command('git',['status','--porcelain','--untracked-files=all'],directory).trim()==='','checkout must be clean: '+directory);
}
export function collectInput(options,run=command) {
  const basePath=realpathSync(options.basePath),sourcePath=realpathSync(options.sourcePath);
  assert(basePath!==sourcePath,'base and source checkout must be separate');
  const checkoutBaseSha=checkedSha(options.baseSha,'baseSha'),sourceSha=checkedSha(options.sourceSha,'sourceSha');
  const mode=options.bootstrap?'bootstrap':'incremental';
  assert(mode!=='bootstrap'||checkoutBaseSha===sourceSha,'bootstrap base checkout must equal source SHA');
  assertCheckout(basePath,checkoutBaseSha);assertCheckout(sourcePath,sourceSha);
  command('git',['merge-base','--is-ancestor',checkoutBaseSha,sourceSha],sourcePath);
  const policy=JSON.parse(readFileSync(realpathSync(options.policyPath),'utf8'));
  const metadata=directory=>normalizeMetadata(JSON.parse(run('cargo',['metadata','--no-deps','--locked','--all-features','--format-version','1'],directory)),directory);
  const base=metadata(basePath),head=metadata(sourcePath);
  // Without a compatible baseline, base == HEAD. Also compare the trusted policy
  // checkout's targets so a missing integration cannot disappear in an empty diff.
  const bootstrapPolicy=options.bootstrap?metadata(dirname(dirname(realpathSync(options.policyPath)))):null;
  const changes=parseNameStatusZ(command('git',['diff','--name-status','-z','--find-renames',checkoutBaseSha,sourceSha,'--'],sourcePath));
  const sourceTreeSha=checkedSha(command('git',['rev-parse',sourceSha+'^{tree}'],sourcePath).trim(),'sourceTreeSha');
  assertCheckout(basePath,checkoutBaseSha);assertCheckout(sourcePath,sourceSha);
  return {schemaVersion:1,stage:options.stage,mode,baseSha:mode==='bootstrap'?null:checkoutBaseSha,checkoutBaseSha,
    sourceSha,sourceTreeSha,...(options.policyDigest?{policyDigest:options.policyDigest}:{}),base,head,changes,policy,...(bootstrapPolicy?{bootstrapPolicy}:{})};
}
export function parseOptions(args,required,optional=[]) {
  const values={};
  for(let i=0;i<args.length;i+=2){
    assert(args[i]?.startsWith('--') && args[i+1]!=null,'expected --key value');
    const key=args[i].slice(2);assert(!(key in values),'duplicate option: '+key);values[key]=args[i+1];
  }
  for(const key of required) assert(values[key],'missing --'+key);
  for(const key of Object.keys(values)) assert([...required,...optional].includes(key),'unknown option --'+key);
  return values;
}
if(process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  try {
    const o=parseOptions(process.argv.slice(2),['base-path','source-path','base-sha','source-sha','policy','stage','out-dir'],['bootstrap','policy-digest']);
    assert(!o.bootstrap || ['true','false'].includes(o.bootstrap),'--bootstrap must be true or false');
    const input=collectInput({basePath:o['base-path'],sourcePath:o['source-path'],baseSha:o['base-sha'],sourceSha:o['source-sha'],policyPath:o.policy,
      stage:o.stage,bootstrap:o.bootstrap==='true',policyDigest:o['policy-digest']});
    const plan=planDev(input),out=resolve(o['out-dir']);mkdirSync(out,{recursive:true});
    writeFileSync(join(out,'input.json'),JSON.stringify(input,null,2)+'\n');writeFileSync(join(out,'plan.json'),JSON.stringify(plan,null,2)+'\n');
    if(process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT,Object.entries({
      transfer_inventory:plan.integrationTargets.some(t=>t.transfer),
      rust_required:plan.requiredLanes.includes('rust'),node_required:plan.requiredLanes.includes('node'),
      windows_required:plan.requiredLanes.includes('rust-windows'),macos_required:plan.requiredLanes.includes('rust-macos'),
      platform_required:plan.platformPackages.length>0,
      platform_lanes:JSON.stringify(plan.platformPackages.length?[{lane:'rust-windows',os:'windows-latest'},{lane:'rust-macos',os:'macos-latest'}]:[]),
      required_lanes:JSON.stringify(plan.requiredLanes),plan_hash:plan.planHash,source_sha:plan.sourceSha,source_tree_sha:plan.sourceTreeSha,
      base_sha:input.checkoutBaseSha,policy_digest:plan.policyDigest,
    }).map(([key,value])=>key+'='+value+'\n').join(''));
    console.log(JSON.stringify(plan,null,2));
  }catch(error){console.error('dev collector failed: '+error.message);process.exitCode=1;}
}
