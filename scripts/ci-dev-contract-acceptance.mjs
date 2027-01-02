#!/usr/bin/env node
// Explicit, offline acceptance with real Cargo: the live policy's required contracts
// run before and after their modules move to workspace members. No product code is built.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { normalizeMetadata } from './ci-dev-collect.mjs';
import { planDev } from './ci-dev-plan.mjs';
import { runLane } from './ci-dev-run.mjs';

const live=JSON.parse(readFileSync(new URL('./ci-dev-policy.json',import.meta.url),'utf8'));
const policy={...live,rootAfterIntegrationTargets:[],platformPackages:[]};
const prefixes=Object.entries(policy.contractPackages),members=prefixes.map(([,name])=>name);
const testName=filter=>filter.endsWith('::')?filter+'case':filter;
const goal=policy.rootFileContracts.flatMap(rule=>rule.filters).map(testName);
const deferred=policy.rootDeferredFilters.map(testName);
const bounded=policy.boundedPackages;
const extra=prefixes.map(([prefix])=>testName(prefix+'unrelated::'));
const all=[...new Set([...[...policy.rootPreFilters,...policy.rootAfterFilters].map(testName),...goal,...deferred,...extra,
  ...Object.values(bounded).flat().map(testName)])];
const required=filters=>all.filter(name=>filters.some(filter=>name.startsWith(filter)));
const contracts={pre:required(policy.rootPreFilters),after:required(policy.rootAfterFilters)};
const owner=name=>prefixes.find(([prefix])=>name.startsWith(prefix))?.[1]??policy.rootPackage;

const temp=realpathSync(mkdtempSync(join(tmpdir(),'akra-contract-')));
function run(file,args,cwd,env=process.env) {
  return execFileSync(file,args,{cwd,encoding:'utf8',stdio:['ignore','pipe','pipe'],
    env:{...env,CARGO_NET_OFFLINE:'true',CARGO_TARGET_DIR:join(temp,'target')}});
}
// Nested modules give every test the same name in the root and in a member.
function source(names) {
  const tree={};
  for(const name of names) name.split('::').reduce((node,part)=>node[part]??={},tree);
  const render=(node,path)=>Object.entries(node).map(([name,child])=>Object.keys(child).length
    ?'mod '+name+' {'+render(child,[...path,name])+'}'
    :'#[test] fn '+name+'() {'+(deferred.includes([...path,name].join('::'))?'panic!("deferred")':'')+'}').join('\n');
  return '#![cfg(test)]\n'+render(tree,[]);
}
function workspace(name,moved,names=all) {
  const dir=join(temp,name),write=(file,text)=>{mkdirSync(dirname(join(dir,file)),{recursive:true});writeFileSync(join(dir,file),text);};
  const manifest=pkg=>'[package]\nname="'+pkg+'"\nversion="0.1.0"\nedition="2024"\n';
  const crate=pkg=>'crates/'+pkg.replace('akra-','');
  write('Cargo.toml','[workspace]\nmembers=['+['.',...moved.map(crate)].map(x=>'"'+x+'"')+']\nresolver="3"\n'+manifest(policy.rootPackage)+
    '[[bin]]\nname="akra"\npath="src/main.rs"\n[dependencies]\n'+moved.map(pkg=>pkg+'={path="'+crate(pkg)+'"}\n').join(''));
  write('src/main.rs','fn main() {}');
  write('src/lib.rs',source(names.filter(test=>!moved.includes(owner(test)))));
  for(const pkg of moved) {
    write(crate(pkg)+'/Cargo.toml',manifest(pkg));
    write(crate(pkg)+'/src/lib.rs',source(names.filter(test=>owner(test)===pkg)));
  }
  run('cargo',['generate-lockfile'],dir);run('cargo',['fmt','--all'],dir);
  return {dir,snapshot:normalizeMetadata(JSON.parse(run('cargo',['metadata','--locked','--no-deps','--all-features','--format-version','1'],dir)),dir)};
}
function executed({dir,snapshot},stage,file,base=snapshot) {
  const names=[],plan=planDev({stage,mode:'incremental',baseSha:'a'.repeat(40),sourceSha:'b'.repeat(40),sourceTreeSha:'c'.repeat(40),
    base,head:snapshot,changes:[{status:'M',path:file}],policy});
  // The synthetic workspace has no repository scripts.
  const result=runLane(plan,'rust',dir,(exe,args,cwd,env)=>{if(exe===process.execPath)return '';if(args[0]==='--exact')names.push(...args.slice(2));return run(exe,args,cwd,env);});
  assert.equal(result.tests.executed,names.length);
  assert.ok(names.every(name=>!deferred.includes(name)),'deferred test executed');
  return names.sort();
}
const same=(actual,expected,message)=>assert.deepEqual(actual,[...new Set(expected)].sort(),message);
const includes=(actual,expected,message)=>same(actual.filter(name=>expected.includes(name)),expected,message);

try {
  const before=workspace('before',[]),after=workspace('after',members);
  const goalFiles=policy.rootFileContracts.flatMap(rule=>rule.paths);
  for(const stage of ['pre','after']) {
    // The same required tests run for a root-only change, wherever they live.
    same(executed(before,stage,'src/lib.rs'),contracts[stage],stage+' root, before');
    same(executed(after,stage,'src/lib.rs'),contracts[stage],stage+' root, after');
    includes(executed(after,stage,'Cargo.toml',before.snapshot),contracts[stage],stage+' extraction');
    for(const file of goalFiles) {
      const here=file.startsWith('crates/')?after:before;
      includes(executed(here,stage,file),goal,stage+' '+file);
    }
    for(const pkg of members.filter(name=>Object.hasOwn(bounded,name))) {
      // The changed module and the contracts run; the other tests of the member do not.
      const prefix=prefixes.find(([,name])=>name===pkg)[0],directory='crates/'+pkg.replace('akra-','')+'/src/',unrelated=testName(prefix+'unrelated::');
      const memberTests=file=>executed(after,stage,directory+file).filter(name=>owner(name)===pkg);
      const fixed=required([...bounded[pkg],...(stage==='after'?policy.rootAfterFilters.filter(f=>owner(f)===pkg):[])]).filter(name=>!deferred.includes(name));
      same(memberTests('lib.rs'),fixed,stage+' '+pkg+' contracts');
      same(memberTests(prefix.replaceAll('::','/')+'unrelated.rs'),[...fixed,unrelated],stage+' '+pkg+' module');
    }
    for(const pkg of members.filter(name=>!Object.hasOwn(bounded,name))) {
      const own=all.filter(name=>owner(name)===pkg&&!deferred.includes(name));
      includes(executed(after,stage,'crates/'+pkg.replace('akra-','')+'/src/lib.rs'),own,stage+' '+pkg);
    }
    console.log(stage,{contracts:contracts[stage].length,members:members.length,bounded:Object.keys(bounded).length,goalFiles:goalFiles.length});
  }
  const lost=contracts.pre.find(name=>owner(name)!==policy.rootPackage);
  const missing=workspace('missing',members,all.filter(name=>name!==lost));
  assert.throws(()=>executed(missing,'pre','src/lib.rs'),/contract matched zero runnable tests in akra-domain/);
  console.log('A contract that disappears during the move is rejected.');
} finally {
  rmSync(temp,{recursive:true,force:true});
}
