#!/usr/bin/env node
import { integrationPlan } from './ci-dev-targets.mjs';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const GLOBAL = ['Cargo.toml', 'Cargo.lock', 'rust-toolchain', 'rust-toolchain.toml', '.cargo/', '.github/', 'scripts/', 'build.rs', '.gitmodules', '.gitattributes', '.gitignore'];
const DOCS = ['docs/', 'README.md', 'CHANGELOG.md', 'LICENSE', 'LICENSE.md'];
const CARGO_INPUT = /(^|\/)(Cargo\.toml|Cargo\.lock|build\.rs)$/;
const NPM_PROVENANCE_VERIFIER = 'npm/scripts/verify-npm-release-provenance.mjs';
const NPM_TEST_PATH = /^npm\/test\/(?:[^/]+\.test\.js|fixtures\/.+)$/;
// Only check_node_surfaces.sh runs the Python worker tests, and they read this example.
const PYTHON_TEST_INPUT = /^(?:tests\/[^/]+\.py$|examples\/tech-blog\/)/;
const IN_PLACE_NODE_SETTINGS = new Set(['scripts/ci-quality-policy.json', '.github/dependabot.yml']);
const SONAR_WORKFLOW_TESTS = [
  'scripts/sonar-import.test.mjs', 'scripts/sonar-observation.test.mjs',
  'scripts/sonar-quality.test.mjs', 'scripts/sonar-report.test.mjs',
];
const IN_PLACE_NODE_TESTS = new Map([
  ['scripts/agent-plan.mjs', ['scripts/agent-plan.test.mjs']],
  ['scripts/agent-plan.test.mjs', ['scripts/agent-plan.test.mjs']],
  ['scripts/ci-quality-jscpd.mjs', ['scripts/ci-quality-jscpd.test.mjs']],
  ['scripts/ci-quality-jscpd.test.mjs', ['scripts/ci-quality-jscpd.test.mjs']],
  ['.github/workflows/quality-codeql.yml', ['scripts/ci-quality-codeql.test.mjs', 'scripts/ci-quality-codeql-sarif.test.mjs']],
  ['.github/workflows/quality-dependency-review.yml', ['scripts/ci-quality-dependency-review.test.mjs']],
  ['.github/workflows/quality-mutation.yml', ['scripts/ci-quality-cargo-mutants.test.mjs']],
  ['.github/workflows/quality-scorecard.yml', ['scripts/ci-quality-scorecard.test.mjs']],
  ['.github/workflows/sonar-quality.yml', SONAR_WORKFLOW_TESTS],
  ...SONAR_WORKFLOW_TESTS.map(file => [file, [file]]),
]);
const unique = values => [...new Set(values)].sort();
// Hash inputs must keep the same ordinal order on every runner locale.
export const compareStrings = (left, right) => left < right ? -1 : left > right ? 1 : 0;
const matches = (path, prefix) => prefix.endsWith('/') ? path.startsWith(prefix) : path === prefix || path.startsWith(prefix + '/');
const mergeNodeScope = (current, next) => current === null || current === next ? next : 'all';

function isNpmVerificationChange(status, file, configuredGlobalPaths) {
  return (status === 'M' || status === 'A') &&
    (file === NPM_PROVENANCE_VERIFIER || NPM_TEST_PATH.test(file)) &&
    !CARGO_INPUT.test(file) &&
    !configuredGlobalPaths.some(prefix => prefix !== 'npm/' && matches(file, prefix));
}

export function assert(condition, message) { if (!condition) throw new Error(message); }
// Git emits zero-padded similarity scores; keep legacy unpadded forms but reject >100.
export function validChangeStatus(status) {
  if (typeof status !== 'string') return false;
  const match=/^(?:[AMDT]|[RC]([0-9]{1,3})?)$/.exec(status);
  return !!match && (match[1]===undefined || Number(match[1])<=100);
}
export function canonical(value) {
  if (Array.isArray(value)) return value.map(canonical);
  if (value && typeof value === 'object') return Object.fromEntries(Object.keys(value).sort().map(key => [key, canonical(value[key])]));
  return value;
}
export const digest = value => createHash('sha256').update(JSON.stringify(canonical(value))).digest('hex');
function list(value, name) { assert(Array.isArray(value) && value.every(x => typeof x === 'string' && x.length), name + ': nonempty strings required'); return unique(value); }
function path(value) {
  assert(typeof value === 'string' && value && !/[\x00-\x1f\x7f\\]/.test(value) && !value.startsWith('/') && !/^[A-Za-z]:/.test(value), 'invalid repository path');
  assert(value === '.' || value.replace(/\/$/, '').split('/').every(x => x && x !== '.' && x !== '..'), 'noncanonical repository path');
  return value;
}
function sha(value, name, nullable = false) {
  if (nullable && value === null) return value;
  assert(typeof value === 'string' && /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/.test(value), name + ': full SHA required');
  return value;
}
export function packages(snapshot) {
  assert(Array.isArray(snapshot?.packages) && snapshot.packages.length, 'complete Cargo workspace required');
  const result = snapshot.packages.map(p => {
    assert(typeof p.name === 'string' && /^[A-Za-z0-9_][A-Za-z0-9_-]*$/.test(p.name), 'invalid package name');
    const dir = path(p.dir);
    assert(Array.isArray(p.targets) && p.targets.length, 'complete Cargo target inventory required: ' + p.name);
    const targets = p.targets.map(t => {
      assert(typeof t.name === 'string' && /^[A-Za-z0-9_][A-Za-z0-9_-]*$/.test(t.name), 'invalid target name');
      assert(['lib','bin','test','example','bench','custom-build'].includes(t.kind), 'unsupported target kind');
      assert(typeof t.test === 'boolean' && typeof t.doctest === 'boolean', 'target test flags required');
      const srcPath = path(t.srcPath), requiredFeatures = list(t.requiredFeatures, 'required features');
      assert(dir === '.' || srcPath.startsWith(dir + '/'), 'target outside package');
      assert(requiredFeatures.every(f => /^[A-Za-z0-9_][A-Za-z0-9_.+-]*$/.test(f)), 'unsupported target feature');
      return {kind:t.kind,name:t.name,srcPath,requiredFeatures,test:t.test,doctest:t.doctest};
    }).sort((a,b) => compareStrings(JSON.stringify(a),JSON.stringify(b)));
    assert(new Set(targets.map(t => t.kind + ':' + t.name)).size === targets.length, 'duplicate Cargo target');
    return {name:p.name, dir, dependencies:list(p.dependencies, 'dependencies'),targets};
  }).sort((a,b) => compareStrings(a.name,b.name));
  const names = new Set(result.map(p => p.name));
  assert(names.size === result.length && new Set(result.map(p => p.dir)).size === result.length, 'duplicate workspace identity');
  for (const p of result) for (const d of p.dependencies) assert(names.has(d), 'missing workspace dependency: ' + d);
  return result;
}
function contractPackages(value) {
  assert(value && typeof value === 'object' && !Array.isArray(value), 'invalid contract package map');
  const prefixes = Object.keys(value);
  for (const prefix of prefixes) {
    assert(/^(?:[a-z0-9_]+::)+$/.test(prefix) && typeof value[prefix] === 'string' &&
      /^[A-Za-z0-9_][A-Za-z0-9_-]*$/.test(value[prefix]), 'invalid contract package: ' + prefix);
    assert(!prefixes.some(other => other !== prefix && other.startsWith(prefix)), 'overlapping contract package prefix: ' + prefix);
  }
  return value;
}
// Members selected by changed module, like the root, instead of by whole package.
// Their contracts always run, so an empty module selection cannot pass silently.
function boundedPackages(value, { rootPackage, platformPackages, contractPackages }) {
  assert(value && typeof value === 'object' && !Array.isArray(value), 'invalid bounded package map');
  return Object.fromEntries(Object.entries(value).map(([name, contracts]) => {
    const filters = list(contracts, 'bounded package contracts');
    assert(name !== rootPackage && !platformPackages.includes(name), 'package cannot be bounded: ' + name);
    assert(filters.length && filters.every(filter => Object.entries(contractPackages)
      .some(([prefix, owner]) => owner === name && filter.startsWith(prefix))), 'bounded package needs its own contracts: ' + name);
    return [name, filters];
  }));
}
export function rootModule(pathname) {
  if (!/^src\/.+\.rs$/.test(pathname) || /^src\/(lib|main)\.rs$/.test(pathname) || pathname.startsWith('src/bin/')) return null;
  const parts = pathname.slice(4, -3).split('/');
  if (parts.at(-1) === 'mod') parts.pop();
  return parts.length ? parts.join('::') + '::' : null;
}

export function planDev(input) {
  assert(input && typeof input === 'object', 'input required');
  const stage = input.stage;
  assert(stage === 'pre' || stage === 'after', 'stage must be pre or after');
  const mode = input.mode ?? 'incremental';
  assert(mode === 'incremental' || mode === 'bootstrap', 'invalid baseline mode');
  assert(mode !== 'bootstrap' || stage === 'after', 'bootstrap is after-merge only');
  const sourceSha = sha(input.sourceSha, 'sourceSha');
  const sourceTreeSha = sha(input.sourceTreeSha, 'sourceTreeSha');
  const baseSha = sha(input.baseSha, 'baseSha', mode === 'bootstrap');
  const base = packages(input.base), head = packages(input.head);
  const bootstrapPolicy = mode === 'bootstrap' ? packages(input.bootstrapPolicy) : null;
  const p = input.policy;
  assert(p && p.schemaVersion === 1, 'versioned dev policy required');
  const rootPackage = p.rootPackage;
  assert(head.some(x => x.name === rootPackage && x.dir === '.'), 'root package not present');
  const configuredGlobalPaths = list(p.globalPaths ?? [], 'globalPaths').map(path);
  const policy = {
    schemaVersion:1, revision:p.revision, rootPackage,
    globalPaths:unique([...GLOBAL, ...configuredGlobalPaths]),
    nodePrefixes:list(p.nodePrefixes ?? [], 'nodePrefixes').map(path),
    platformPackages:list(p.platformPackages ?? [], 'platformPackages'),
    rootPreFilters:list(p.rootPreFilters, 'rootPreFilters'), rootAfterFilters:list(p.rootAfterFilters, 'rootAfterFilters'),
    rootDeferredFilters:list(p.rootDeferredFilters, 'rootDeferredFilters'),
    rootAfterIntegrationTargets:list(p.rootAfterIntegrationTargets ?? [], 'rootAfterIntegrationTargets'),
    ...(p.rootFilterRenames ? {rootFilterRenames:p.rootFilterRenames} : {}),
    integrationTransfers:p.integrationTransfers ?? [],
    contractPackages:contractPackages(p.contractPackages ?? {}),
    boundedPackages:p.boundedPackages ?? {},
    rootFileContracts:(p.rootFileContracts ?? []).map(rule=>({
      paths:list(rule.paths,'contract paths').map(path),filters:list(rule.filters,'contract filters'),
    })),
    rootModuleMinimumDepth:p.rootModuleMinimumDepth, rootMaximumDirectTests:p.rootMaximumDirectTests,
  };
  policy.boundedPackages = boundedPackages(policy.boundedPackages, policy);
  assert(Number.isInteger(policy.rootModuleMinimumDepth) && policy.rootModuleMinimumDepth >= 2, 'bounded module depth required');
  assert(Number.isInteger(policy.rootMaximumDirectTests) && policy.rootMaximumDirectTests > 0, 'bounded direct-test limit required');
  for (const rule of policy.rootFileContracts) assert(rule.paths.length && rule.filters.length, 'empty file contract');
  for (const f of [...policy.rootPreFilters, ...policy.rootAfterFilters, ...policy.rootDeferredFilters,
    ...policy.rootFileContracts.flatMap(rule=>rule.filters), ...Object.values(policy.boundedPackages).flat(),
    ...list(Object.values(policy.rootFilterRenames ?? {}), 'rootFilterRenames')]) assert(!/[\x00-\x1f\x7f]/.test(f) && !f.startsWith('-'), 'invalid test filter');
  const policyHash = digest(policy);
  const policyDigest = input.policyDigest ?? policyHash;
  assert(/^[a-f0-9]{64}$/.test(policyDigest), 'policyDigest required');
  assert(Array.isArray(input.changes), 'changes required');
  const changes = input.changes.map(c => {
    assert(validChangeStatus(c.status), 'invalid change status');
    return {status:c.status, path:path(c.path), ...(/^[RC]/.test(c.status) ? {oldPath:path(c.oldPath)} : {})};
  }).sort((a,b) => compareStrings(JSON.stringify(a),JSON.stringify(b)));
  const names = new Set([...base, ...head].map(x => x.name)), headNames = new Set(head.map(x => x.name));
  const direct = new Set(), affected = new Set(), ownedPaths = new Map(), docs = [], broadened = [];
  let globalChange = mode === 'bootstrap', nodeScope = mode === 'bootstrap' ? 'all' : null;
  const nodeTests = [];
  const owner = (file, pkgs) => {
    const member = pkgs.filter(x => x.dir !== '.' && matches(file, x.dir + '/')).sort((a,b) => b.dir.length-a.dir.length)[0];
    return member?.name ?? (/^(src|tests|benches|examples)\//.test(file) ? rootPackage : null);
  };
  // Explicit [[test]] paths need not live below tests/ or even use .rs.
  const files = unique(changes.flatMap(c => [c.oldPath,c.path].filter(Boolean)));
  for (const pkg of [...base,...head]) {
    if (pkg.targets.some(t => files.includes(t.srcPath))) direct.add(pkg.name);
  }
  for (const change of changes) for (const file of [change.oldPath, change.path].filter(Boolean)) {
    // These files run only in the npm test and consumer verification paths.
    if (isNpmVerificationChange(change.status, file, configuredGlobalPaths)) {
      nodeScope = mergeNodeScope(nodeScope, 'npm'); continue;
    }
    if (change.status === 'M' && !configuredGlobalPaths.some(prefix => matches(file, prefix))) {
      // These in-place inputs affect Node checks without changing Cargo consumers.
      const tests = IN_PLACE_NODE_TESTS.get(file);
      if (tests) { nodeTests.push(...tests); continue; }
      if (IN_PLACE_NODE_SETTINGS.has(file)) { nodeScope = 'all'; continue; }
    }
    if (policy.globalPaths.some(prefix => matches(file, prefix)) || CARGO_INPUT.test(file)) {
      globalChange = true; nodeScope = 'all'; broadened.push(file); continue;
    }
    if (policy.nodePrefixes.some(prefix => matches(file, prefix))) {
      // Only the full Node surface installs the packaging dependencies.
      nodeScope = mergeNodeScope(nodeScope, matches(file, 'desktop/packaging/') ? 'all' : 'desktop'); continue;
    }
    if (PYTHON_TEST_INPUT.test(file)) nodeScope = 'all';
    if (DOCS.some(prefix => matches(file,prefix)) && (/\.(md|rst|txt|adoc|png|svg|jpe?g|webp|gif)$/i.test(file) || file === 'LICENSE')) { docs.push(file); continue; }
    const snapshots = change.status[0] === 'A' ? [head] : change.status[0] === 'D' ? [base] : [base,head];
    const owners = unique(snapshots.map(s => owner(file,s)).filter(Boolean));
    if (!owners.length) { globalChange = true; nodeScope = 'all'; broadened.push(file); }
    for (const name of owners) { direct.add(name); ownedPaths.set(name, [...(ownedPaths.get(name) ?? []), file]); }
  }
  const reverse = new Map([...names].map(n=>[n,new Set()]));
  for (const pkg of [...base,...head]) for (const dep of pkg.dependencies) reverse.get(dep).add(pkg.name);
  for (const name of direct) affected.add(name);
  const queue = [...affected];
  while(queue.length) for(const consumer of reverse.get(queue.shift()) ?? []) if(!affected.has(consumer)){affected.add(consumer);queue.push(consumer);}
  if(globalChange) for(const name of headNames) {direct.add(name);affected.add(name);}
  const testedMembers = unique([...(stage === 'pre' ? direct : affected)].filter(x=>x !== rootPackage && headNames.has(x)));
  const isBounded = name => Object.hasOwn(policy.boundedPackages, name);
  const unitPackages = testedMembers.filter(name => !isBounded(name));
  const boundedMembers = testedMembers.filter(isBounded);
  const modulesOf = name => {
    // A member keeps its crate-relative module path, so the root rule applies below its directory.
    const dirs = [...base,...head].filter(x => x.name === name && x.dir !== '.').map(x => x.dir + '/');
    return unique((ownedPaths.get(name) ?? []).map(file => rootModule(file.slice(dirs.find(dir => file.startsWith(dir))?.length ?? 0))).filter(Boolean));
  };
  // A contract stays in the root until its registered member exists in the head
  // workspace. Then it must run there; zero matches fail in either place.
  const contractOwner = filter => {
    const prefix = Object.keys(policy.contractPackages).find(x => filter.startsWith(x));
    return prefix && headNames.has(policy.contractPackages[prefix]) ? policy.contractPackages[prefix] : rootPackage;
  };
  const fileFilters = policy.rootFileContracts
    .filter(rule => mode === 'bootstrap' || rule.paths.some(file => files.includes(file)))
    .flatMap(rule => rule.filters);
  const rootRequired = globalChange || direct.has(rootPackage) || (stage === 'after' && affected.has(rootPackage)) ||
    fileFilters.some(filter => contractOwner(filter) === rootPackage);
  const filters = unique([
    ...(rootRequired ? (stage === 'pre' ? policy.rootPreFilters : policy.rootAfterFilters) : []), ...fileFilters,
  ]);
  const rootFilters = filters.filter(filter => contractOwner(filter) === rootPackage);
  const memberContracts = unique([...filters.map(contractOwner), ...boundedMembers]).filter(name => name !== rootPackage)
    .map(name => ({package:name, filters:unique([
      ...filters.filter(filter => contractOwner(filter) === name),
      ...(boundedMembers.includes(name) ? policy.boundedPackages[name] : []),
    ])}));
  const memberModules = boundedMembers.map(name => ({package:name, modules:modulesOf(name)}));
  const rootModules = modulesOf(rootPackage);
  const integrationTargets = integrationPlan({ base:bootstrapPolicy ?? base, head, policy, files, stage,
    bootstrap:mode === 'bootstrap', rootRequired, unitPackages:testedMembers });
  const rootIntegrationTargets = integrationTargets.filter(t => t.package === rootPackage).map(t => t.name).sort();
  const platformPackages = stage === 'after' ? policy.platformPackages.filter(n=>affected.has(n)&&headNames.has(n)) : [];
  // An unchanged member may own a replacement for a retired root contract.
  const compilePackages = unique([...affected, ...integrationTargets.map(t=>t.package)].filter(x=>headNames.has(x)));
  const rustRequired = compilePackages.length > 0;
  const nodeTestFiles = unique(nodeTests);
  const nodeRequired = nodeScope !== null || nodeTestFiles.length > 0;
  const requiredLanes = unique([...(rustRequired?['rust']:[]), ...(nodeRequired?['node']:[]), ...(platformPackages.length?['rust-windows','rust-macos']:[])]);
  const result = {
    schemaVersion:1,status:'ready',stage,mode,validationLevel:stage === 'pre' ? 'dev-pre-merge' : 'dev-after-merge',
    sourceSha,sourceTreeSha,baseSha,policyDigest,policyHash,
    rootPackage, integrationTargets, headInventoryHash:digest(head),
    changedPackages:unique(direct),compilePackages,unitPackages,memberContracts,...(memberModules.length ? {memberModules} : {}),rootRequired,rootFilters,rootModules,rootIntegrationTargets,
    ...(policy.rootFilterRenames ? {rootFilterRenames:policy.rootFilterRenames} : {}),
    rootDeferredFilters:policy.rootDeferredFilters,rootModuleMinimumDepth:policy.rootModuleMinimumDepth,rootMaximumDirectTests:policy.rootMaximumDirectTests,
    platformPackages,nodeRequired,nodeScope,nodeTestFiles,requiredLanes,globalChange,broadenedInputs:unique(broadened),
    docsOnly:!rustRequired && changes.length>0 && docs.length === changes.reduce((n,c)=>n+(c.oldPath?2:1),0),noChanges:changes.length===0 && mode!=='bootstrap',
    deferred:['prerelease-full-root-tests','prerelease-all-feature-platform-matrix','prerelease-full-desktop-e2e',...policy.rootDeferredFilters,
      ...boundedMembers.map(name => 'prerelease-full-member-tests:' + name)],
  };
  return {...result,planHash:digest({base,head,bootstrapPolicy,changes,policy,result})};
}

if(process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)){
  try { console.log(JSON.stringify(planDev(JSON.parse(readFileSync(process.argv[2],'utf8'))),null,2)); }
  catch(error){console.error(error.message);process.exitCode=1;}
}
