#!/usr/bin/env node
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { verifyPrevious, verifyReplacement } from './ci-dev-targets.mjs';
import { assert, canonical, digest, packages, planDev } from './ci-dev-plan.mjs';
import { assertCheckout, checkedSha, command, normalizeMetadata, parseOptions } from './ci-dev-collect.mjs';
import { exactTestExecutable, parseTestInventory } from './ci-contract-targets.mjs';
import { testRuntimeEnvironment } from './run_native_rust_contracts.mjs';

const policyDirectory=dirname(fileURLToPath(import.meta.url));
export function verifyPlan(input,provided,options={}) {
  const computed=planDev(input);
  if(input.checkoutBaseSha) assert(input.checkoutBaseSha===(computed.mode==='bootstrap'?computed.sourceSha:computed.baseSha),'base checkout is not bound to the plan');
  assert(JSON.stringify(canonical(computed))===JSON.stringify(canonical(provided)),'plan/input hash or contents mismatch');
  const trusted=options.policy ?? JSON.parse(readFileSync(join(policyDirectory,'ci-dev-policy.json'),'utf8'));
  assert(planDev({...input,policy:trusted}).policyHash===computed.policyHash,'plan policy differs from trusted executor policy');
  return computed;
}
export function passedTests(output) {
  const summaries=[...output.matchAll(/test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored;/g)];
  assert(summaries.length>0,'missing successful libtest summary');
  const last=summaries.at(-1);assert(last[2]==='0'&&last[3]==='0','failed or ignored tests cannot certify the selection');
  return Number(last[1]);
}
export function selectRootTests(plan,inventory,ignored=[]) {
  const ignoredSet=new Set(ignored),available=inventory.filter(n=>!ignoredSet.has(n));
  assert(ignored.every(n=>inventory.includes(n)),'ignored inventory is not a subset');
  const selected=new Set(),deferred=[];
  const allowed=names=>names.filter(n=>!plan.rootDeferredFilters.some(prefix=>n.startsWith(prefix)));
  for(const filter of plan.rootFilters) {
    const runnable=prefix=>allowed(available.filter(n=>n.startsWith(prefix)));
    // The policy comes from the base, so a move needs both names until it merges. Only one may exist.
    const renamed=plan.rootFilterRenames?.[filter],moved=renamed?runnable(renamed):[],original=runnable(filter);
    assert(!moved.length||!original.length,'root contract exists under both names: '+filter);
    const matches=moved.length?moved:original;
    assert(matches.length>0,'root contract matched zero runnable tests: '+filter);
    matches.forEach(n=>selected.add(n));
  }
  for(const module of plan.rootModules) {
    const parts=module.split('::').filter(Boolean);
    let chosen=false;
    while(parts.length>=plan.rootModuleMinimumDepth) {
      const prefix=parts.join('::')+'::',beside=[...parts.slice(0,-1),'tests',parts.at(-1)].join('::')+'::';
      // Tests inside a/b.rs must not hide its tests in a/tests/b.rs. Without them the parent module covers both.
      const inside=allowed(available.filter(n=>n.startsWith(prefix)));
      const matches=inside.length?allowed(available.filter(n=>n.startsWith(prefix)||n.startsWith(beside))):[];
      if(matches.length>plan.rootMaximumDirectTests) {
        deferred.push({module,reason:'module-exceeds-dev-budget',matchingTests:matches.length});chosen=true;break;
      }
      if(matches.length) { matches.forEach(n=>selected.add(n));chosen=true;break; }
      parts.pop();
    }
    if(!chosen) deferred.push({module,reason:'no-bounded-module-tests-use-root-catalog'});
  }
  assert(selected.size>0,'empty root test selection');
  return {names:[...selected].sort(),deferred};
}
export function selectMemberTests(plan,name,inventory,ignored=[]) {
  const ignoredSet=new Set(ignored);
  const runnable=inventory.filter(n=>!ignoredSet.has(n)&&!plan.rootDeferredFilters.some(prefix=>n.startsWith(prefix)));
  const filters=plan.memberContracts.find(c=>c.package===name)?.filters??[];
  for(const filter of filters) assert(runnable.some(n=>n.startsWith(filter)),'contract matched zero runnable tests in '+name+': '+filter);
  return plan.unitPackages.includes(name)?runnable:runnable.filter(n=>filters.some(filter=>n.startsWith(filter)));
}
// A bounded member uses the root rule: contracts, then changed modules within the limits.
export function selectBoundedTests(plan,{package:name,modules},inventory,ignored=[]) {
  const contracts=selectMemberTests(plan,name,inventory,ignored);
  const filters=plan.memberContracts.find(c=>c.package===name)?.filters??[];
  const {names,deferred}=selectRootTests({...plan,rootFilters:filters,rootModules:modules},inventory,ignored);
  assert(contracts.length>0&&contracts.every(n=>names.includes(n)),'bounded member dropped its contracts: '+name);
  const unselected=inventory.length-ignored.length-names.length;
  return {names,deferred:[...deferred.map(d=>({package:name,...d})),
    ...(unselected?[{package:name,reason:'bounded-member-tests-left-to-prerelease',unselectedTests:unselected}]:[])]};
}
export function execute(file,args,cwd,env=process.env) {
  console.log('CI command: '+file+' '+args.join(' '));
  const result=spawnSync(file,args,{cwd,shell:false,encoding:'utf8',maxBuffer:64*1024*1024,env});
  const machineOutput=args.includes('--message-format=json')||args[0]==='metadata'||args.includes('--list');
  if(result.stdout&&(!machineOutput||result.status!==0)) process.stdout.write(result.stdout);
  if(result.stderr) process.stderr.write(result.stderr);
  assert(!result.error,result.error?.message??'spawn failed');
  assert(result.status===0&&!result.signal,file+' failed: '+(result.signal??result.status));
  return result.stdout??'';
}
function enabledTargets(pkg,kind) {
  return pkg.targets.filter(t=>t.kind.includes(kind)&&t.test!==false&&(t['required-features']??[]).length===0);
}
// The caller has verified the plan against the policy checkout, not the candidate.
// Never take a repository, checkout path or command from the proposed transfer.
function measureInventory({origin,from},repository,{sha,tree},invoke) {
  const git=args=>command('git',args,repository).trim();
  assert(git(['rev-parse',sha+'^{tree}'])===tree,'trusted inventory tree mismatch');
  const temp=realpathSync(mkdtempSync(join(tmpdir(),'akra-transfer-'))),root=join(temp,'original');
  const env=Object.fromEntries(Object.entries(process.env).filter(([name])=>
    !/^(GIT_|GITHUB_|GH_|ACTIONS_|CARGO_TARGET_DIR|.*TOKEN)/i.test(name)));
  env.CARGO_TARGET_DIR=join(temp,'target');
  let attached=false;
  try {
    git(['worktree','add','--quiet','--detach',root,sha]);attached=true;
    assertCheckout(root,sha);
    const host=invoke('rustc',['-vV'],env,root).match(/^host: (\S+)/m)?.[1];
    assert(host===origin.host,'trusted inventory host mismatch');
    const meta=JSON.parse(invoke('cargo',['metadata','--no-deps','--locked','--all-features','--format-version','1'],env,root));
    const workspace=packages(normalizeMetadata(meta,root));
    const pkg=workspace.find(p=>p.name===from.package);
    const target=pkg?.targets.find(t=>t.test && t.kind==='test' && t.name===from.name);
    assert(target && target.srcPath===from.srcPath && digest(target.requiredFeatures)===digest(from.requiredFeatures),
      'trusted inventory original selector mismatch');
    const packageId=meta.packages.find(p=>p.name===pkg.name && meta.workspace_members.includes(p.id)).id;
    const features=target.requiredFeatures.length?['--features',target.requiredFeatures.join(',')]:[];
    const output=invoke('cargo',['test','--locked','-p',pkg.name,...features,'--test',target.name,
      '--profile',origin.profile,'--target',host,'--no-run','--message-format=json'],env,root);
    const exe=exactTestExecutable(output,{package:pkg.name,packageId,target,workspaceRoot:root});
    const runtime=testRuntimeEnvironment(exe,env,process.platform);
    const list=extra=>parseTestInventory(invoke(exe,['--list',...extra,'--format','terse'],runtime,resolve(root,pkg.dir)));
    const inventory=list([]),ignored=list(['--ignored']);
    assert(ignored.every(name=>inventory.includes(name)),'original ignored inventory is not a subset');
    assertCheckout(root,sha);
    return {from,origin,snapshot:{sha,tree},inventory,ignored};
  } finally {
    if(attached) git(['worktree','remove','--force',root]);
    rmSync(temp,{recursive:true,force:true});
  }
}
export function runLane(plan,lane,sourcePath,run=execute,
  {policyRoot=resolve(policyDirectory,'..'),basePath}={}) {
  assert(plan.requiredLanes.includes(lane),'unexpected or empty lane: '+lane);
  const commands=[],tests={selected:0,executed:0,unit:lane==='node'?'validation-commands':'test-cases'},deferred=[];
  const invoke=(file,args,env=process.env,cwd=sourcePath)=>{
    const record={file,args,conclusion:'running'};commands.push(record);
    const output=run(file,args,cwd,env);record.conclusion='success';return output;
  };
  if(lane==='node') {
    const validate=(file,args,env)=>{tests.selected++;const output=invoke(file,args,env);tests.executed++;return output;};
    if(plan.nodeScope==='all') {
      validate('bash',['scripts/check_node_surfaces.sh']);
    } else if(plan.nodeScope==='npm') {
      validate('npm',['--prefix','npm','test']);
    } else if(plan.nodeScope==='desktop') {
      validate('npm',['--prefix','desktop','ci'],{...process.env,ELECTRON_SKIP_BINARY_DOWNLOAD:'1'});
      validate(process.execPath,['scripts/npm-audit-gate.mjs','desktop']);
      for(const task of ['check','test','build']) validate('npm',['--prefix','desktop','run',task]);
    }
    if(plan.nodeTestFiles.length) validate(process.execPath,['--test',...plan.nodeTestFiles]);
    assert(tests.selected>0,'empty Node validation selection');
    return {commands,tests,deferred};
  }
  const platform=lane==='rust-windows'?'win32':lane==='rust-macos'?'darwin':process.platform;
  const portable=lane==='rust-windows'||lane==='rust-macos';
  assert(!portable||platform===process.platform,'platform lane must run on its native OS');
  const previous=new Map();
  if(!portable) for(const {transfer} of plan.integrationTargets) {
    if(!transfer) continue;
    const {origin,target}=transfer;
    let base;
    if(plan.mode==='bootstrap') {
      // HEAD is not its own previous state; only still-present originals can be checked here.
      assert(!target,'bootstrap cannot certify an integration move without verified transition evidence');
    } else {
      assert(basePath && plan.baseSha,'trusted base checkout required for integration transfer');
      assertCheckout(basePath,plan.baseSha);
      if(target) {
        // The cumulative CI baseline is not necessarily HEAD's immediate predecessor.
        // Read the immutable parent header; never follow candidate-selected history.
        assertCheckout(sourcePath,plan.sourceSha);
        const header=command('git',['cat-file','commit',plan.sourceSha],sourcePath).split(/\r?\n\r?\n/,1)[0];
        const firstParent=header.match(/^parent ([a-f0-9]{40,64})\r?$/m)?.[1];
        assert(firstParent===plan.baseSha,'integration move requires the verified immediate first-parent base');
      }
      const tree=checkedSha(command('git',['rev-parse','HEAD^{tree}'],basePath).trim(),'base tree');
      base={sha:plan.baseSha,tree};
    }
    command('git',['merge-base','--is-ancestor',origin.sha,'HEAD'],policyRoot);
    const frozen=measureInventory(transfer,policyRoot,origin,invoke);
    verifyPrevious(transfer,frozen); // Reject incomplete rules before running candidate tests.
    let latest;
    if(base) {
      latest=base.tree===origin.tree ? {...frozen,snapshot:base} : measureInventory(transfer,basePath,base,invoke);
      verifyPrevious(transfer,latest);
    }
    previous.set(transfer, {frozen,...(latest?{latest}:{})});
  }
  if(!portable) invoke('cargo',['fmt','--all','--','--check']);
  const pkgNames=portable?plan.platformPackages:plan.unitPackages;
  const compile=portable?pkgNames:plan.compilePackages;
  invoke('cargo',['check','--locked','--all-targets',...compile.flatMap(name=>['-p',name])]);
  // Every manifest, lock file and ownership change is a global change.
  if(plan.globalChange&&!portable) {
    invoke(process.execPath,['scripts/check_crate_boundaries.mjs']);
    invoke(process.execPath,['scripts/third-party-notices.mjs','--check']);
  }
  const metadata=JSON.parse(invoke('cargo',['metadata','--no-deps','--locked','--all-features','--format-version','1']));
  const head=normalizeMetadata(metadata,sourcePath,{verifyFilesystem:false});
  assert(digest(packages(head))===plan.headInventoryHash,'head Cargo inventory differs from plan');
  const root=plan.rootRequired&&!portable;
  // An unchanged member can own a contract that a root change still requires.
  const contractOnly=portable?[]:plan.memberContracts.map(c=>c.package).filter(name=>!pkgNames.includes(name));
  const selectedPackages=[...pkgNames,...contractOnly,...(root?[plan.rootPackage]:[])];
  const members=new Set(metadata.workspace_members);
  const requests=selectedPackages.map(name=>{
    const packages=metadata.packages.filter(p=>p.name===name&&members.has(p.id));assert(packages.length===1,'package missing or ambiguous: '+name);
    const pkg=packages[0],targets=enabledTargets(pkg,'lib');assert(targets.length===1,'unit tier requires exactly one enabled libtest target: '+name);
    return {package:name,packageId:pkg.id,target:{kind:'lib',name:targets[0].name}};
  });
  function runSelection(request,buildOutput,isRoot=false) {
    const executable=exactTestExecutable(buildOutput,request),env=testRuntimeEnvironment(executable,process.env,platform);
    const cwd=resolve(sourcePath,head.packages.find(pkg=>pkg.name===request.package).dir);
    const inventory=parseTestInventory(invoke(executable,['--list','--format','terse'],env,cwd));
    const ignored=parseTestInventory(invoke(executable,['--list','--ignored','--format','terse'],env,cwd));
    assert(ignored.every(n=>inventory.includes(n)),'ignored inventory is not a subset');
    if(request.transfer) verifyReplacement(request.transfer,inventory,ignored,previous.get(request.transfer).frozen);
    const bounded=request.target.kind==='lib'&&plan.memberModules?.find(m=>m.package===request.package);
    const selection=isRoot?selectRootTests(plan,inventory,ignored)
      :bounded?selectBoundedTests(plan,bounded,inventory,ignored)
      :{names:request.target.kind==='lib'?selectMemberTests(plan,request.package,inventory,ignored):inventory.filter(n=>!ignored.includes(n)),deferred:[]};
    assert(selection.names.length>0,'zero runnable tests in '+request.package+'/'+request.target.name);
    deferred.push(...selection.deferred);
    tests.selected+=selection.names.length;
    // A larger batch lets Linux schedule the whole architecture suite together.
    const batchSize=platform==='linux'&&request.target.kind==='test'&&request.target.name==='architecture_boundaries'
      ? 192 : 48;
    for(let i=0;i<selection.names.length;i+=batchSize) {
      const names=selection.names.slice(i,i+batchSize);
      const output=invoke(executable,['--exact','--nocapture',...names],env,cwd);
      const passed=passedTests(output);assert(passed===names.length,'executed test count differs from selected inventory');tests.executed+=passed;
    }
  }
  if(requests.length) {
    const output=invoke('cargo',['test','--locked','--no-run','--message-format=json','--lib',...selectedPackages.flatMap(name=>['-p',name])]);
    for(const request of requests) runSelection(request,output,request.package===plan.rootPackage);
  }
  if(!portable) {
    // Cargo target names are scoped to a package; selectors and features must not
    // spill into another package, even when its target has the very same name.
    const groups=new Map();
    for(const target of plan.integrationTargets) {
      const key=JSON.stringify([target.package,target.requiredFeatures]);
      if(!groups.has(key)) groups.set(key,[]);
      groups.get(key).push(target);
    }
    for(const targets of groups.values()) {
      const {package:name,requiredFeatures}=targets[0];
      const pkg=metadata.packages.find(p=>p.name===name&&members.has(p.id));
      const features=requiredFeatures.length?['--features',requiredFeatures.join(',')]:[];
      const selectors=targets.flatMap(t=>['--test',t.name]);
      const output=invoke('cargo',['test','--locked','-p',name,...features,...selectors,'--no-run','--message-format=json']);
      for(const target of targets) runSelection({package:name,packageId:pkg.id,workspaceRoot:sourcePath,target,transfer:target.transfer},output);
    }
  }
  if(plan.stage==='after'&&!portable) {
    const rootPkg=metadata.packages.find(p=>p.name===plan.rootPackage&&members.has(p.id));
    // A cargo check alone does not prove code generation, linking, or CLI startup.
    const output=invoke('cargo',['build','--locked','--message-format=json',...plan.compilePackages.flatMap(name=>['-p',name])]);
    if(plan.compilePackages.includes(plan.rootPackage)) {
      const executables=output.split(/\r?\n/).filter(Boolean).map(line=>JSON.parse(line)).filter(x=>x.reason==='compiler-artifact'&&x.package_id===rootPkg.id&&x.target?.name==='akra'&&x.target?.kind?.includes('bin')&&x.executable).map(x=>x.executable);
      assert(new Set(executables).size===1,'expected one linked akra executable');invoke(executables[0],['--help']);
    }
  }
  assert(tests.selected>0&&tests.executed===tests.selected,'Rust lane did not execute every selected test');
  return {commands,tests,deferred,...(previous.size?{previousInventories:[...previous.values()]}:{})};
}

if(process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  let resultPath,result;
  try {
    const o=parseOptions(process.argv.slice(2),['base-path','source-path','input','plan','lane','result']);resultPath=resolve(o.result);
    const input=JSON.parse(readFileSync(o.input,'utf8')),plan=verifyPlan(input,JSON.parse(readFileSync(o.plan,'utf8')));
    const baseSha=checkedSha(input.checkoutBaseSha??plan.baseSha,'checkoutBaseSha');
    assertCheckout(o['base-path'],baseSha);assertCheckout(o['source-path'],plan.sourceSha);
    assert(command('git',['rev-parse','HEAD^{tree}'],o['source-path']).trim()===plan.sourceTreeSha,'source tree mismatch');
    result={schemaVersion:1,validationLevel:plan.validationLevel,baseSha:plan.baseSha,sourceSha:plan.sourceSha,sourceTreeSha:plan.sourceTreeSha,
      policyDigest:plan.policyDigest,policyHash:plan.policyHash,planHash:plan.planHash,lane:o.lane,status:'running',conclusion:'in_progress'};
    Object.assign(result,runLane(plan,o.lane,resolve(o['source-path']),execute,{basePath:resolve(o['base-path'])}));
    assertCheckout(o['base-path'],baseSha);assertCheckout(o['source-path'],plan.sourceSha);
    result.status='success';result.conclusion='success';result.resultHash=digest(result);
  }catch(error){result={...(result??{}),status:'failure',conclusion:'failure',error:error.message};console.error('dev runner failed: '+error.message);process.exitCode=1;}
  finally{if(resultPath){mkdirSync(dirname(resultPath),{recursive:true});writeFileSync(resultPath,JSON.stringify(result,null,2)+'\n');}}
}
