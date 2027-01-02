import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { workspaceFixture } from './ci-dev-workspace.fixture.mjs';
import { planDev,rootModule,digest } from './ci-dev-plan.mjs';
import { parseNameStatusZ } from './ci-dev-collect.mjs';
import { verifyPlan,selectRootTests,selectMemberTests,selectBoundedTests,passedTests,runLane } from './ci-dev-run.mjs';

const policy=JSON.parse(readFileSync(new URL('./ci-dev-policy.json',import.meta.url),'utf8'));
const workspace=workspaceFixture(policy);
const input=(changes,stage='pre',extra={})=>({stage,mode:'incremental',baseSha:'a'.repeat(40),sourceSha:'b'.repeat(40),sourceTreeSha:'c'.repeat(40),base:workspace,head:workspace,bootstrapPolicy:workspace,changes,policy,...extra});
const changed=file=>[{status:'M',path:file}];

test('a small issue-core PR tests its crate and compiles the root consumer',()=>{
  const p=planDev(input(changed('crates/issue-core/src/issue_work.rs')));
  assert.deepEqual(p.unitPackages,['akra-issue-core']);assert.deepEqual(p.compilePackages,['akra-ade','akra-issue-core']);
  assert.equal(p.rootRequired,false);assert.deepEqual(p.requiredLanes,['rust']);
});
test('all known leaf crates are supported without the pilot allowlist',()=>{
  for(const crate of workspace.packages.slice(1)){
    const p=planDev(input(changed(crate.dir+'/src/lib.rs')));assert.equal(p.status,'ready');assert.deepEqual(p.unitPackages,[crate.name]);
  }
});
test('after-merge native change includes transitive consumer behavior and native platforms',()=>{
  const p=planDev(input(changed('crates/native/src/lib.rs'),'after'));
  assert.deepEqual(p.unitPackages,['akra-native','akra-verification-native']);assert.equal(p.rootRequired,true);
  assert.deepEqual(p.platformPackages,['akra-native','akra-verification-native']);assert.deepEqual(p.requiredLanes,['rust','rust-macos','rust-windows']);
  assert.ok(p.rootIntegrationTargets.includes('architecture_boundaries'));
  assert.ok(p.rootIntegrationTargets.includes('kernel_headless_boundaries'));
  assert.ok(p.rootIntegrationTargets.includes('native_validation_scripts'));
});
test('after-merge verification change includes native adapter through reverse dependency closure',()=>{
  const p=planDev(input(changed('crates/verification/src/lib.rs'),'after'));
  assert.deepEqual(p.unitPackages,['akra-verification','akra-verification-native']);assert.deepEqual(p.platformPackages,['akra-verification-native']);
});
test('new ordinary workspace crate automatically gets a unit lane',()=>{
  const next={packages:[...workspace.packages,{name:'new-core',dir:'crates/new-core',dependencies:[],targets:[{kind:'lib',name:'new_core',srcPath:'crates/new-core/src/lib.rs',test:true,doctest:true,requiredFeatures:[]}]}]};
  const p=planDev(input([{status:'A',path:'crates/new-core/src/lib.rs'}],'pre',{head:next}));
  assert.deepEqual(p.unitPackages,['new-core']);
});
test('renames check both old and new crate owners',()=>{
  const p=planDev(input([{status:'R100',oldPath:'crates/native/src/old.rs',path:'crates/issue-core/src/new.rs'}]));
  assert.deepEqual(p.unitPackages,['akra-issue-core','akra-native']);assert.ok(p.compilePackages.includes('akra-verification-native'));
});
test('zero-padded rename and copy scores from git reach the plan',()=>{
  const changes=parseNameStatusZ('R099\0crates/native/src/old.rs\0crates/issue-core/src/new.rs\0C075\0crates/native/src/a.rs\0crates/native/src/b.rs\0');
  const p=planDev(input(changes));
  assert.deepEqual(p.unitPackages,['akra-issue-core','akra-native']);
});
test('planner rejects forged similarity scores even without collector',()=>{
  for(const status of ['R101','C999','R1000','R-01','M099']) {
    assert.throws(()=>planDev(input([{status,oldPath:'crates/native/src/old.rs',path:'crates/issue-core/src/new.rs'}])),/invalid change status/);
  }
});
test('deleted crate uses the previous graph to preserve consumer checks',()=>{
  const next={packages:workspace.packages.filter(p=>p.name!=='akra-native').map(p=>({...p,dependencies:p.dependencies.filter(d=>d!=='akra-native')}))};
  const p=planDev(input([{status:'D',path:'crates/native/src/lib.rs'}],'after',{head:next}));
  assert.deepEqual(p.compilePackages,['akra-ade','akra-verification-native']);assert.equal(p.rootRequired,true);
});
test('cumulative changes cover earlier canceled work as well as the newest commit',()=>{
  const p=planDev(input([...changed('crates/native/src/lib.rs'),...changed('crates/issue-core/src/lib.rs')],'after'));
  assert.deepEqual(p.unitPackages,['akra-issue-core','akra-native','akra-verification-native']);
});
test('manifest lockfile toolchain and unknown inputs broaden to the entire dev tier',()=>{
  for(const file of ['Cargo.lock','crates/native/Cargo.toml','rust-toolchain.toml','unregistered/data.bin','.akra/config.toml']){
    const p=planDev(input(changed(file)));assert.equal(p.globalChange,true);assert.equal(p.rootRequired,true);
    assert.equal(p.unitPackages.length,4);assert.equal(p.nodeScope,'all');
  }
});
test('bootstrap requires the whole after tier even for an empty diff',()=>{
  const p=planDev(input([],'after',{mode:'bootstrap',baseSha:null}));
  assert.equal(p.baseSha,null);assert.equal(p.globalChange,true);assert.equal(p.noChanges,false);
  assert.deepEqual(p.requiredLanes,['node','rust','rust-macos','rust-windows']);
});
test('desktop-only changes avoid Rust while shared protocol changes broaden',()=>{
  const p=planDev(input(changed('desktop/src/renderer/App.tsx')));assert.deepEqual(p.requiredLanes,['node']);assert.equal(p.nodeScope,'desktop');
  assert.equal(planDev(input(changed('desktop/src/shared/protocol/api.ts'))).globalChange,true);
  const packaging=planDev(input(changed('desktop/packaging/package-sbom.mjs')));
  assert.deepEqual(packaging.requiredLanes,['node']);assert.equal(packaging.nodeScope,'all');
});

test('a change to only a test that the Node lane runs selects the lane that runs it',()=>{
  // The desktop scope runs `npm test` with its posttest files. The other tests run only in check_node_surfaces.sh.
  const scopeOf=file=>file.startsWith('npm/')?'npm':file.startsWith('desktop/')&&!file.startsWith('desktop/packaging/')?'desktop':'all';
  const files=execFileSync('git',['ls-files','*.test.mjs','*.test.js','*.test.py','tests/*.py','examples/tech-blog/'],
    {cwd:new URL('..',import.meta.url),encoding:'utf8'}).trim().split('\n').filter(file=>!file.startsWith('docs/competitive/'));
  for(const file of ['tests/test_tech_blog.py','tests/test_tech_blog_studio.py','examples/tech-blog/pr-review-handoff/brief.json',
    'scripts/ci-dev-plan.test.mjs','scripts/sonar-unpack-report.test.py','scripts/agent/guard-tool-use.test.mjs',
    'desktop/scripts/run-e2e.test.mjs','desktop/test/fixtures/gate0Cleanup.test.mjs','desktop/packaging/package-sbom.test.mjs']) {
    assert.ok(files.includes(file),file);
  }
  for(const stage of ['pre','after']) for(const file of files) {
    const p=planDev(input(changed(file),stage));
    assert.ok(p.requiredLanes.includes('node'),file);
    if(p.nodeTestFiles.length) assert.deepEqual(p.nodeTestFiles,[file]);
    else assert.equal(p.nodeScope,scopeOf(file),file);
  }
});

const npmVerificationFiles = [
  'npm/scripts/verify-npm-release-provenance.mjs',
  'npm/test/verify-npm-release-provenance.test.js',
  'npm/test/fixtures/npm-provenance-sigstore-bundle-4.0.0.pem',
];

test('npm verification additions and modifications run the npm suite in both dev stages', () => {
  for (const stage of ['pre', 'after']) {
    for (const status of ['A', 'M']) {
      const changes = npmVerificationFiles.map(path => ({status, path}));
      const plan = planDev(input(changes, stage));
      assert.deepEqual(plan.requiredLanes, ['node']);
      assert.deepEqual(plan.compilePackages, []);
      assert.equal(plan.nodeScope, 'npm');
      const result = runLane(plan, 'node', '/fixture', () => '');
      assert.deepEqual(result.commands, [
        {file: 'npm', args: ['--prefix', 'npm', 'test'], conclusion: 'success'},
      ]);
      assert.equal(result.tests.executed, 1);
    }
  }
});

test('npm verification keeps native and desktop consumers selected in a mixed change', () => {
  const npmChange = changed(npmVerificationFiles[0]);
  const withRust = planDev(input([...npmChange, ...changed('crates/native/src/lib.rs')], 'after'));
  assert.deepEqual(withRust.requiredLanes, ['node', 'rust', 'rust-macos', 'rust-windows']);
  assert.equal(withRust.nodeScope, 'npm');
  const withDesktop = planDev(input([...npmChange, ...changed('desktop/src/renderer/App.tsx')]));
  assert.deepEqual(withDesktop.requiredLanes, ['node']);
  assert.equal(withDesktop.nodeScope, 'all');
  assert.deepEqual(runLane(withDesktop, 'node', '/fixture', () => '').commands, [
    {file: 'bash', args: ['scripts/check_node_surfaces.sh'], conclusion: 'success'},
  ]);
});

test('npm packaging, unclassified inputs and structural changes keep broad dev validation', () => {
  for (const file of [
    'npm/bin/akra.js', 'npm/lib/platform.js', 'npm/package.json', 'npm/scripts/publish-package.mjs',
    'npm/scripts/stage-npm-packages.mjs', 'npm/test/helper.mjs', 'npm/test/fixtures/build.rs',
  ]) {
    assert.equal(planDev(input(changed(file))).globalChange, true);
  }
  const file = npmVerificationFiles[0];
  for (const status of ['D', 'T']) {
    assert.equal(planDev(input([{status, path: file}])).globalChange, true);
  }
  for (const status of ['R100', 'C100']) {
    const change = {status, oldPath: file, path: npmVerificationFiles[1]};
    assert.equal(planDev(input([change])).globalChange, true);
  }
  const configured = { ...policy, globalPaths: [...policy.globalPaths, file] };
  assert.equal(planDev(input(changed(file), 'pre', {policy: configured})).globalChange, true);
});

test('documentation generates a plan with an explicit empty lane list',()=>{
  const p=planDev(input(changed('docs/reference/readme.md')));assert.equal(p.docsOnly,true);assert.deepEqual(p.requiredLanes,[]);
});
const inPlaceNodeSettings = ['scripts/ci-quality-policy.json', '.github/dependabot.yml'];
test('in-place administrative settings use repository Node checks in both stages', () => {
  for (const file of inPlaceNodeSettings) {
    for (const stage of ['pre', 'after']) {
      const plan = planDev(input(changed(file), stage));
      assert.deepEqual(plan.requiredLanes, ['node']);
      assert.equal(plan.nodeScope, 'all');
      assert.equal(plan.globalChange, false);
    }
  }
});
test('administrative settings preserve Rust coverage and full fallback for path changes', () => {
  for (const file of inPlaceNodeSettings) {
    const mixed = planDev(input([...changed(file), ...changed('crates/issue-core/src/issue_work.rs')]));
    assert.deepEqual(mixed.requiredLanes, ['node', 'rust']);
    assert.deepEqual(mixed.unitPackages, ['akra-issue-core']);
    for (const status of ['A', 'D', 'T']) assert.equal(planDev(input([{ status, path: file }])).globalChange, true);
    assert.equal(planDev(input([{ status: 'R100', oldPath: file, path: 'scripts/policy.json' }])).globalChange, true);
    const configured = { ...policy, globalPaths: [...policy.globalPaths, file] };
    assert.equal(planDev(input(changed(file), 'pre', { policy: configured })).globalChange, true);
  }
  assert.equal(planDev(input(changed('.github/workflows/dev-pr-checks.yml'))).globalChange, true);
});
test('in-place jscpd edits run their own Node test in pre-merge and after-merge', () => {
  const script = 'scripts/ci-quality-jscpd.mjs';
  const unit = 'scripts/ci-quality-jscpd.test.mjs';
  const expected = [{file: process.execPath, args: ['--test', unit], conclusion: 'success'}];
  for (const stage of ['pre', 'after']) {
    for (const file of [script, unit]) {
      const plan = planDev(input(changed(file), stage));
      assert.deepEqual(plan.requiredLanes, ['node']);
      assert.deepEqual(plan.compilePackages, []);
      assert.equal(plan.nodeScope, null);
      assert.deepEqual(plan.nodeTestFiles, [unit]);
      const result = runLane(plan, 'node', '/fixture', () => '');
      assert.deepEqual(result.commands, expected);
      assert.deepEqual(result.tests, { selected: 1, executed: 1, unit: 'validation-commands' });
    }
  }
});
test('jscpd scope preserves other lanes and the broad fallback for structural changes', () => {
  const file = 'scripts/ci-quality-jscpd.mjs';
  const mixed = planDev(input([
    ...changed(file), ...changed('crates/issue-core/src/issue_work.rs'), ...changed('desktop/src/renderer/App.tsx'),
  ]));
  assert.deepEqual(mixed.requiredLanes, ['node', 'rust']);
  assert.deepEqual(mixed.unitPackages, ['akra-issue-core']);
  assert.equal(mixed.nodeScope, 'desktop');
  const commands = runLane(mixed, 'node', '/fixture', () => '').commands;
  assert.ok(commands.some(({file, args}) => file === 'npm' && args.includes('build')));
  assert.ok(commands.some(({args}) => args.includes('scripts/ci-quality-jscpd.test.mjs')));
  for (const status of ['A', 'D', 'T']) {
    assert.equal(planDev(input([{ status, path: file }])).globalChange, true);
  }
  assert.equal(planDev(input([{ status: 'R100', oldPath: file, path: 'scripts/new-jscpd.mjs' }])).globalChange, true);
  assert.equal(planDev(input(changed('scripts/ci-quality-cli.mjs'))).globalChange, true);
  const configured = { ...policy, globalPaths: [...policy.globalPaths, file] };
  assert.equal(planDev(input(changed(file), 'pre', { policy: configured })).globalChange, true);
});
test('in-place edits to the local planner run its Node tests and preserve wider selections', () => {
  const cli = 'scripts/agent-plan.mjs';
  const unit = 'scripts/agent-plan.test.mjs';
  for (const stage of ['pre', 'after']) {
    const plan = planDev(input([...changed(cli), ...changed(unit), ...changed('docs/reference/ci-local-validation.md')], stage));
    assert.deepEqual(plan.requiredLanes, ['node']);
    assert.equal(plan.globalChange, false);
    assert.deepEqual(runLane(plan, 'node', '/fixture', () => '').commands, [
      { file: process.execPath, args: ['--test', unit], conclusion: 'success' },
    ]);
    const mixed = planDev(input([...changed(cli), ...changed('crates/native/src/lib.rs')], stage));
    assert.ok(mixed.requiredLanes.includes('rust'));
    if (stage === 'after') assert.deepEqual(mixed.platformPackages, ['akra-native', 'akra-verification-native']);
    const shared = planDev(input([...changed(cli), ...changed('scripts/ci-plan-inputs.mjs')], stage));
    assert.equal(shared.globalChange, true);
    for (const status of ['A', 'D', 'T', 'R100', 'C100']) {
      const source = /^[RC]/.test(status) ? { oldPath: 'scripts/other-plan.mjs' } : {};
      const structural = planDev(input([{ status, path: cli, ...source }], stage));
      assert.equal(structural.globalChange, true, status);
    }
  }
});

test('existing advisory workflow edits run their own contracts without compiling Rust', () => {
  const examples = [
    ['quality-codeql.yml', ['ci-quality-codeql-sarif.test.mjs', 'ci-quality-codeql.test.mjs']],
    ['quality-dependency-review.yml', ['ci-quality-dependency-review.test.mjs']],
    ['quality-mutation.yml', ['ci-quality-cargo-mutants.test.mjs']],
    ['quality-scorecard.yml', ['ci-quality-scorecard.test.mjs']],
    ['sonar-quality.yml', ['sonar-import.test.mjs', 'sonar-observation.test.mjs', 'sonar-quality.test.mjs', 'sonar-report.test.mjs']],
  ];
  for (const [workflow, files] of examples) {
    const tests = files.map(file => 'scripts/' + file);
    const path = '.github/workflows/' + workflow;
    for (const stage of ['pre', 'after']) {
      const plan = planDev(input(changed(path), stage));
      assert.equal(plan.globalChange, false);
      assert.equal(plan.nodeScope, null);
      assert.deepEqual(plan.compilePackages, []);
      assert.deepEqual(plan.requiredLanes, ['node']);
      assert.deepEqual(plan.nodeTestFiles, tests);
      assert.deepEqual(runLane(plan, 'node', '/fixture', () => '').commands, [
        { file: process.execPath, args: ['--test', ...tests], conclusion: 'success' },
      ]);
    }
  }
});
test('advisory workflow scope keeps native coverage and the broad fallback', () => {
  const path = '.github/workflows/quality-codeql.yml';
  const mixed = planDev(input([
    ...changed(path), ...changed('crates/native/src/lib.rs'), ...changed('scripts/ci-quality-jscpd.mjs'),
  ], 'after'));
  assert.deepEqual(mixed.requiredLanes, ['node', 'rust', 'rust-macos', 'rust-windows']);
  assert.equal(mixed.rootRequired, true);
  assert.deepEqual(mixed.nodeTestFiles, [
    'scripts/ci-quality-codeql-sarif.test.mjs', 'scripts/ci-quality-codeql.test.mjs', 'scripts/ci-quality-jscpd.test.mjs',
  ]);

  for (const workflow of [path, '.github/workflows/sonar-quality.yml']) {
    for (const status of ['A', 'D', 'T']) {
      assert.equal(planDev(input([{ status, path: workflow }], 'after')).globalChange, true);
    }
    for (const status of ['R100', 'C100']) {
      assert.equal(planDev(input([{ status, oldPath: '.github/workflows/other.yml', path: workflow }], 'after')).globalChange, true);
    }
  }
  for (const workflow of ['dev-pr-checks.yml', 'dev-after-merge.yml', 'quality-new.yml']) {
    assert.equal(planDev(input(changed('.github/workflows/' + workflow), 'after')).globalChange, true);
  }
  const configured = { ...policy, globalPaths: [...policy.globalPaths, path] };
  assert.equal(planDev(input(changed(path), 'after', { policy: configured })).globalChange, true);
  assert.equal(planDev(input(changed(path), 'after', { mode: 'bootstrap', baseSha: null })).globalChange, true);
});
test('Sonar test edits select the affected Node contracts and keep mixed or structural coverage', () => {
  const workflow = '.github/workflows/sonar-quality.yml';
  const tests = ['import', 'observation', 'quality', 'report'].map(name => `scripts/sonar-${name}.test.mjs`);
  for (const stage of ['pre', 'after']) {
    for (const file of tests) {
      const plan = planDev(input(changed(file), stage));
      assert.deepEqual(plan.requiredLanes, ['node']);
      assert.equal(plan.nodeScope, null);
      assert.deepEqual(plan.nodeTestFiles, [file]);
    }
    const receipt = changed(tests[2]);
    const result = planDev(input([...changed(workflow), ...receipt, ...changed('docs/ci/sonar-runbook.md')], stage));
    assert.deepEqual(result.requiredLanes, ['node']);
    assert.deepEqual(runLane(result, 'node', '/fixture', () => '').commands, [
      { file: process.execPath, args: ['--test', ...tests], conclusion: 'success' },
    ]);
    const mixed = planDev(input([...receipt, ...changed('crates/native/src/lib.rs')], stage));
    assert.ok(mixed.requiredLanes.includes('rust'));
    assert.deepEqual(mixed.nodeTestFiles, [tests[2]]);
    for (const status of ['A', 'D', 'T']) {
      assert.equal(planDev(input([{ status, path: tests[2] }], stage)).globalChange, true);
    }
    const configured = { ...policy, globalPaths: [...policy.globalPaths, tests[2]] };
    assert.equal(planDev(input(receipt, stage, { policy: configured })).globalChange, true);
  }
});
test('root module paths are bounded and wide crate roots use the explicit catalog',()=>{
  assert.equal(rootModule('src/application/service/issue_timeline.rs'),'application::service::issue_timeline::');
  assert.equal(rootModule('src/lib.rs'),null);assert.equal(rootModule('src/core/mod.rs'),'core::');
  const p=planDev(input(changed('src/lib.rs')));assert.deepEqual(p.rootModules,[]);assert.deepEqual(p.rootFilters,[...policy.rootPreFilters].sort());
});
test('input SHA, tree, policy and complete plan are cryptographically bound',()=>{
  const i=input(changed('src/lib.rs')),p=planDev(i);assert.equal(verifyPlan(i,p).planHash,p.planHash);
  assert.throws(()=>verifyPlan({...i,sourceTreeSha:'d'.repeat(40)},p),/mismatch/);
  assert.throws(()=>verifyPlan(i,{...p,requiredLanes:[]}),/mismatch/);
  const forged={...i,policy:{...policy,rootPreFilters:['forged::']}};
  assert.throws(()=>verifyPlan(forged,planDev(forged)),/trusted executor policy/);
});
test('malformed paths SHAs and incomplete graphs fail closed',()=>{
  for(const file of ['../secret','/src/a.rs','src/../x.rs','src\\x.rs'])assert.throws(()=>planDev(input(changed(file))));
  assert.throws(()=>planDev(input(changed('src/a.rs'),'pre',{sourceSha:'dev'})),/SHA/);
  assert.throws(()=>planDev(input(changed('src/a.rs'),'pre',{head:{packages:[{name:'akra-ade',dir:'.',dependencies:['missing'],targets:workspace.packages[0].targets}]}})),/missing workspace dependency/);
});
test('stable digest does not depend on object key order',()=>assert.equal(digest({b:2,a:1}),digest({a:1,b:2})));
test('plan hash is identical under English and Korean host collation',()=>{
  const i=input([...changed('src/domain/zebra.rs'),...changed('src/domain/가나다.rs')]);
  const original=String.prototype.localeCompare;
  const plans=[];
  try {
    for(const locale of ['en','ko']) {
      String.prototype.localeCompare=function(other,locales,options){return original.call(this,other,locales??locale,options);};
      plans.push(planDev(i));
    }
  }finally{String.prototype.localeCompare=original;}
  assert.deepEqual(plans[0],plans[1]);
});

const selectionPlan={rootFilters:['smoke::'],rootModules:['application::service::changed::file::'],rootDeferredFilters:['slow::'],rootModuleMinimumDepth:3,rootMaximumDirectTests:3};
test('root module fallback selects nearest bounded test module and excludes ignored tests',()=>{
  const s=selectRootTests(selectionPlan,['smoke::a','application::service::changed::tests::one','application::service::changed::tests::ignored','other::test'],['application::service::changed::tests::ignored']);
  assert.deepEqual(s.names,['application::service::changed::tests::one','smoke::a']);
});
test('tests inside a changed file do not hide the ones in the tests folder beside it',()=>{
  const module='adapter::inbound::gateway::project_context::',inside=module+'tests::a',beside='adapter::inbound::gateway::tests::project_context::b';
  const other='adapter::inbound::gateway::tests::project_context_more::c',select=(names,limit=3)=>
    selectRootTests({...selectionPlan,rootModules:[module],rootMaximumDirectTests:limit},['smoke::a',...names]);
  assert.deepEqual(select([inside,beside,other]).names,[inside,beside,'smoke::a']);
  assert.deepEqual(select([inside,other]).names,[inside,'smoke::a']);
  // Without a test inside the file, the whole parent module still runs.
  assert.deepEqual(select([beside,other]).names,[beside,other,'smoke::a']);
  assert.deepEqual(select([inside,beside],1).deferred,[{module,reason:'module-exceeds-dev-budget',matchingTests:2}]);
});
test('wide root modules are wholly deferred rather than silently sampled',()=>{
  const names=['smoke::a',...['one','two','three','four'].map(n=>'application::service::changed::'+n)];
  const s=selectRootTests(selectionPlan,names);assert.deepEqual(s.names,['smoke::a']);assert.equal(s.deferred[0].reason,'module-exceeds-dev-budget');
});
test('registered contract with no runnable matches is a failure',()=>{
  assert.throws(()=>selectRootTests(selectionPlan,['unrelated::test']),/zero runnable/);
  assert.throws(()=>selectRootTests(selectionPlan,['smoke::a'],['smoke::a']),/zero runnable/);
});
test('a contract that moves runs under exactly one of its two names',()=>{
  const plan={...selectionPlan,rootFilters:['old::a::'],rootModules:[],rootFilterRenames:{'old::a::':'new::a::'}};
  assert.deepEqual(selectRootTests(plan,['old::a::t','x::y']).names,['old::a::t']);
  assert.deepEqual(selectRootTests(plan,['new::a::t','x::y']).names,['new::a::t']);
  assert.throws(()=>selectRootTests(plan,['new::a::t','old::a::t']),/both names/);
  assert.throws(()=>selectRootTests(plan,['x::y']),/zero runnable/);
  assert.throws(()=>selectRootTests(plan,['new::a::t'],['new::a::t']),/zero runnable/);
  const renames=rootFilterRenames=>planDev({...input(changed('src/lib.rs')),policy:{...policy,rootFilterRenames}});
  const old=policy.rootPreFilters[0];
  assert.deepEqual(renames({[old]:'new::'}).rootFilterRenames,{[old]:'new::'});
  assert.throws(()=>renames({[old]:'-x'}),/invalid test filter/);
});
test('executed count comes from the final libtest summary and rejects ignored or missing results',()=>{
  assert.equal(passedTests('test result: ok. 99 passed; 0 failed; 0 ignored;\ntest result: ok. 2 passed; 0 failed; 0 ignored;'),2);
  assert.throws(()=>passedTests('test result: ok. 0 passed; 0 failed; 1 ignored;'));
  assert.throws(()=>passedTests('not really tested'));
});
test('Rust runner uses exact artifact identity and rejects zero execution despite exit code success',()=>{
  const head={packages:workspace.packages.slice(0,2).map(p=>({...p,dependencies:[]}))};
  const p=planDev(input(changed('crates/issue-core/src/lib.rs'),'pre',{head,base:head}));
  const metadata={workspace_root:'/fixture',workspace_members:['root','issue-id'],
    packages:head.packages.map(pkg=>({id:pkg.dir==='.'?'root':'issue-id',name:pkg.name,dependencies:[],
      manifest_path:'/fixture/'+pkg.dir+'/Cargo.toml',targets:pkg.targets.map(t=>({...t,kind:[t.kind],src_path:'/fixture/'+t.srcPath}))}))};
  let calls=0;
  const fake=(file,args)=>{
    calls++;
    if(args[0]==='check')return '';
    if(args[0]==='metadata')return JSON.stringify(metadata);
    if(file==='cargo')return JSON.stringify({reason:'compiler-artifact',package_id:'issue-id',target:{name:'akra_issue_core',kind:['lib']},profile:{test:true},executable:'/fake/test'});
    if(args.includes('--ignored'))return '';
    if(args.includes('--list'))return 'unit::one: test\n';
    return 'test result: ok. 0 passed; 0 failed; 0 ignored;';
  };
  assert.throws(()=>runLane(p,'rust','/fixture',fake),/count differs/);assert.ok(calls>=6);
  const success=(f,a)=>a.includes('--exact')?'test result: ok. 1 passed; 0 failed; 0 ignored;':fake(f,a);
  const result=runLane(p,'rust','/fixture',success);assert.deepEqual(result.tests,{selected:1,executed:1,unit:'test-cases'});
});
test('a skipped or unplanned lane cannot produce a success report',()=>{
  const p=planDev(input(changed('docs/reference/readme.md')));assert.throws(()=>runLane(p,'rust','/fixture',()=>''),/unexpected or empty lane/);
});

test('Goal policy and advance alone require both sibling suites without relaxing global fallback',()=>{
  const bootstrap=planDev(input([],'after',{mode:'bootstrap',baseSha:null}));
  for (const filter of policy.rootFileContracts[0].filters) assert.ok(bootstrap.rootFilters.includes(filter));
  const domain='domain::goal_orchestration::tests::plan_approval_and_durable_intent_precede_dispatch';
  const application='application::service::goals::tests::acceptance::plan40_acceptance_recovers_on_both_sides_of_intent_and_result_commit';
  for (const stage of ['pre','after']) {
    const smoke=planDev(input(changed('src/lib.rs'),stage)).rootFilters.map(f=>f+'smoke');
    for (const file of ['src/domain/goal_orchestration/policy.rs','src/application/service/goals/advance.rs']) {
      const p=planDev(input(changed(file),stage));
      const names=selectRootTests(p,[...smoke,domain,application]).names;
      assert.deepEqual(names,[...smoke,domain,application].sort());
      for (const missing of [domain,application]) {
        assert.throws(()=>selectRootTests(p,names,[missing]),/zero runnable/);
      }
      assert.equal(p.rootModuleMinimumDepth,policy.rootModuleMinimumDepth);
      assert.equal(p.rootMaximumDirectTests,policy.rootMaximumDirectTests);
    }
  }
});

// #3931: a top-level layer is shallower than the module depth limit, so its tests are a named contract.
test('a kernel protocol change always runs the wire contract tests',()=>{
  const wire=['tests::the_desktop_schema_matches','confirmation::tests::one','task_acceptance::tests::one'].map(n=>'kernel_protocol::'+n);
  for (const stage of ['pre','after']) for (const file of ['tests.rs','confirmation.rs','task_acceptance.rs']) {
    const p=planDev(input(changed('src/kernel_protocol/'+file),stage));
    const others=p.rootFilters.filter(f=>f!=='kernel_protocol::').map(f=>f+'smoke');
    assert.deepEqual(selectRootTests(p,[...others,...wire]).names,[...others,...wire].sort());
    assert.throws(()=>selectRootTests(p,others),/zero runnable/);
  }
});

// Same tests, moved from the root into the member registered for their module prefix.
const extracted=(...names)=>({packages:[
  {...workspace.packages[0],dependencies:[...workspace.packages[0].dependencies,...names]},
  ...workspace.packages.slice(1),
  ...names.map(name=>{const dir='crates/'+name.replace('akra-','');
    return {name,dir,dependencies:[],targets:[{kind:'lib',name:name.replaceAll('-','_'),srcPath:dir+'/src/lib.rs',test:true,doctest:true,requiredFeatures:[]}]};}),
]});
const contracts=p=>[...p.rootFilters,...p.memberContracts.flatMap(c=>c.filters)].sort();
test('a contract follows its module into the registered member without being dropped',()=>{
  const domain=extracted('akra-domain');
  for(const stage of ['pre','after']) {
    const before=planDev(input(changed('src/lib.rs'),stage));
    const after=planDev(input(changed('src/lib.rs'),stage,{base:domain,head:domain}));
    assert.deepEqual(before.memberContracts,[]);
    assert.deepEqual(contracts(after),before.rootFilters);
    assert.deepEqual(after.memberContracts,[{package:'akra-domain',filters:before.rootFilters.filter(f=>f.startsWith('domain::'))}]);
    assert.ok(after.memberContracts[0].filters.length>0);
    assert.ok(after.rootFilters.every(f=>!f.startsWith('domain::')));
    assert.ok(!after.unitPackages.includes('akra-domain'));
  }
});
test('the extraction change itself checks the moved contract in the new member',()=>{
  const p=planDev(input([{status:'M',path:'Cargo.toml'},{status:'R100',oldPath:'src/domain/mod.rs',path:'crates/domain/src/domain/mod.rs'}],'pre',{head:extracted('akra-domain')}));
  assert.ok(p.unitPackages.includes('akra-domain'));assert.equal(p.rootRequired,true);
  const contract=p.memberContracts[0].filters[0];
  assert.deepEqual(selectMemberTests(p,'akra-domain',[contract+'a','domain::other::b']),[contract+'a','domain::other::b']);
  assert.throws(()=>selectMemberTests(p,'akra-domain',['domain::other::b']),/zero runnable/);
  assert.throws(()=>selectMemberTests(p,'akra-domain',[contract+'a','domain::other::b'],[contract+'a']),/zero runnable/);
});
test('an unchanged member runs only its contracts and a changed member skips deferred groups',()=>{
  const services=extracted('akra-domain','akra-services');
  const root=planDev(input(changed('src/lib.rs'),'pre',{base:services,head:services}));
  const contract=root.memberContracts.find(c=>c.package==='akra-domain').filters[0];
  assert.deepEqual(selectMemberTests(root,'akra-domain',['domain::other::b',contract+'a']),[contract+'a']);
  const direct=planDev(input(changed('crates/services/src/lib.rs'),'pre',{base:services,head:services,policy:{...policy,boundedPackages:{}}}));
  assert.deepEqual(direct.unitPackages,['akra-services']);assert.equal(direct.rootRequired,false);
  assert.deepEqual(selectMemberTests(direct,'akra-services',['application::service::one::tests::a','application::service::parallel_mode::tests::slow']),['application::service::one::tests::a']);
});
test('Goal policy keeps both sibling suites after either side becomes a member',()=>{
  const domain=extracted('akra-domain'),both=extracted('akra-domain','akra-services');
  const [goalDomain,goalService]=['domain::goal_orchestration::tests::','application::service::goals::tests::'];
  const filtersOf=(p,name)=>p.memberContracts.find(c=>c.package===name)?.filters??[];
  const inDomain=planDev(input(changed('crates/domain/src/domain/goal_orchestration/policy.rs'),'pre',{base:domain,head:domain}));
  assert.equal(inDomain.rootRequired,true);assert.ok(inDomain.rootFilters.includes(goalService));
  assert.ok(filtersOf(inDomain,'akra-domain').includes(goalDomain));
  for(const file of ['crates/domain/src/domain/goal_orchestration/policy.rs','crates/services/src/application/service/goals/advance.rs']) {
    const p=planDev(input(changed(file),'pre',{base:both,head:both}));
    assert.equal(p.rootRequired,false);
    assert.deepEqual(filtersOf(p,'akra-domain'),[goalDomain]);
    assert.deepEqual(filtersOf(p,'akra-services'),file.startsWith('crates/services/')?policy.boundedPackages['akra-services']:[goalService]);
  }
  const other=planDev(input(changed('crates/domain/src/domain/planning.rs'),'pre',{base:domain,head:domain}));
  assert.equal(other.rootRequired,false);assert.deepEqual(other.memberContracts,[]);
});
test('contract owners must be unambiguous and well formed',()=>{
  const using=contractPackages=>()=>planDev(input(changed('src/lib.rs'),'pre',{policy:{...policy,contractPackages}}));
  assert.throws(using({'domain::':'akra-domain','domain::planning::':'akra-ports'}),/overlapping contract package prefix/);
  assert.throws(using({'domain':'akra-domain'}),/invalid contract package/);
  assert.throws(using({'domain::':'not a package'}),/invalid contract package/);
  assert.throws(using(['akra-domain']),/invalid contract package/);
  const unregistered=planDev(input(changed('src/lib.rs'),'pre',{policy:{...policy,contractPackages:{},boundedPackages:{}}}));
  assert.notEqual(unregistered.policyHash,planDev(input(changed('src/lib.rs'),'pre',{policy:{...policy,boundedPackages:{}}})).policyHash);
});
const outbound=extracted('akra-outbound'),outboundContracts=policy.boundedPackages['akra-outbound'];
const outboundPlan=(changes,stage='pre',extra={})=>planDev(input(changes,stage,{base:outbound,head:outbound,...extra}));
test('a bounded member selects changed modules and contracts instead of its whole package',()=>{
  for(const stage of ['pre','after']) {
    const p=outboundPlan(changed('crates/outbound/src/adapter/outbound/git/history.rs'),stage);
    assert.deepEqual(p.unitPackages,[]);assert.equal(p.rootRequired,stage==='after');
    assert.deepEqual(p.memberModules,[{package:'akra-outbound',modules:['adapter::outbound::git::history::']}]);
    assert.deepEqual(p.memberContracts.find(c=>c.package==='akra-outbound').filters,outboundContracts);
    assert.ok(p.deferred.includes('prerelease-full-member-tests:akra-outbound'));
    assert.ok(p.compilePackages.includes('akra-outbound')&&p.compilePackages.includes('akra-ade'));
  }
  const crateRoot=outboundPlan(changed('crates/outbound/src/lib.rs'));
  assert.deepEqual(crateRoot.memberModules,[{package:'akra-outbound',modules:[]}]);
  assert.equal(outboundPlan(changed('src/lib.rs')).memberModules,undefined);
});
test('a global change runs bounded contracts and keeps the modules that changed with it',()=>{
  const p=outboundPlan(changed('.github/workflows/dev-pr-checks.yml'));
  assert.equal(p.globalChange,true);assert.deepEqual(p.memberModules,[{package:'akra-outbound',modules:[]}]);
  assert.deepEqual(p.memberContracts.find(c=>c.package==='akra-outbound').filters,outboundContracts);
  const mixed=outboundPlan([...changed('Cargo.lock'),...changed('crates/outbound/src/adapter/outbound/git/mod.rs')]);
  assert.deepEqual(mixed.memberModules[0].modules,['adapter::outbound::git::']);
  const bootstrap=outboundPlan([],'after',{mode:'bootstrap',baseSha:null,bootstrapPolicy:outbound});
  assert.deepEqual(bootstrap.memberModules,[{package:'akra-outbound',modules:[]}]);
});
test('a bounded member that a dependency change reaches runs its contracts after merge',()=>{
  const linked={packages:extracted('akra-domain','akra-outbound').packages.map(pkg=>pkg.name==='akra-outbound'?{...pkg,dependencies:['akra-domain']}:pkg)};
  const plan=stage=>outboundPlan(changed('crates/domain/src/domain/planning.rs'),stage,{base:linked,head:linked});
  assert.equal(plan('pre').memberModules,undefined);
  assert.deepEqual(plan('after').memberModules,[{package:'akra-outbound',modules:[]}]);
  assert.deepEqual(plan('after').unitPackages,['akra-domain']);
});
test('bounded members keep their integration targets',()=>{
  const target={kind:'test',name:'wire',srcPath:'crates/outbound/tests/wire.rs',test:true,doctest:false,requiredFeatures:[]};
  const head={packages:outbound.packages.map(pkg=>pkg.name==='akra-outbound'?{...pkg,targets:[...pkg.targets,target]}:pkg)};
  const p=outboundPlan(changed('crates/outbound/src/adapter/outbound/git/history.rs'),'pre',{base:head,head});
  assert.deepEqual(p.integrationTargets.map(t=>[t.package,t.name]),[['akra-outbound','wire']]);
});
test('bounded selection keeps the depth, count and zero-test limits and records what it leaves out',()=>{
  const p=outboundPlan(changed('crates/outbound/src/adapter/outbound/git/history.rs')),member=p.memberModules[0];
  const smoke=outboundContracts.map(f=>f+'case'),own='adapter::outbound::git::history::tests::a',sibling='adapter::outbound::git::tests::b',other='adapter::outbound::jira::tests::c';
  assert.deepEqual(selectBoundedTests(p,member,[...smoke,own,sibling,other]),{names:[...smoke,own].sort(),
    deferred:[{package:'akra-outbound',reason:'bounded-member-tests-left-to-prerelease',unselectedTests:2}]});
  // The nearest parent module is used, but never the whole layer.
  assert.deepEqual(selectBoundedTests(p,member,[...smoke,sibling,other]).names,[...smoke,sibling].sort());
  const none=selectBoundedTests(p,member,[...smoke,other]);
  assert.deepEqual(none.names,smoke.toSorted());assert.equal(none.deferred[0].reason,'no-bounded-module-tests-use-root-catalog');
  const wide=Array.from({length:policy.rootMaximumDirectTests+1},(_,i)=>own+i),tooWide=selectBoundedTests(p,member,[...smoke,...wide]);
  assert.deepEqual(tooWide.names,smoke.toSorted());
  assert.deepEqual(tooWide.deferred[0],{package:'akra-outbound',module:member.modules[0],reason:'module-exceeds-dev-budget',matchingTests:wide.length});
  for(const lost of smoke) {
    assert.throws(()=>selectBoundedTests(p,member,[...smoke,own].filter(n=>n!==lost)),/zero runnable tests in akra-outbound/);
    assert.throws(()=>selectBoundedTests(p,member,[...smoke,own],[lost]),/zero runnable tests in akra-outbound/);
  }
});
test('bounded packages change only policy identity until the member exists',()=>{
  const identity=({policyHash,policyDigest,planHash,...rest})=>rest,unbounded={policy:{...policy,boundedPackages:{}}};
  for(const stage of ['pre','after']) for(const file of ['src/lib.rs','src/adapter/outbound/git/history.rs','crates/native/src/lib.rs','Cargo.lock','docs/a.md']) {
    const now=planDev(input(changed(file),stage)),before=planDev(input(changed(file),stage,unbounded));
    assert.deepEqual(identity(now),identity(before));assert.notEqual(now.policyHash,before.policyHash);
  }
});
test('bounded package rules need their own contracts and cannot weaken root or platform packages',()=>{
  const using=boundedPackages=>()=>planDev(input(changed('src/lib.rs'),'pre',{policy:{...policy,boundedPackages}}));
  for(const invalid of [['akra-outbound'],{'akra-outbound':[]},{'akra-outbound':['domain::planning::']},{'akra-outbound':[...outboundContracts,'unowned::']},
    {'akra-ade':['adapter::outbound::git::']},{'akra-native':['adapter::outbound::git::']}]) assert.throws(using(invalid),/bounded/);
});
test('the Rust lane builds and runs a moved contract for a root-only change',()=>{
  const head=extracted('akra-domain'),p=planDev(input(changed('src/lib.rs'),'pre',{base:head,head}));
  const id=name=>name==='akra-ade'?'root':name;
  const metadata={workspace_root:'/fixture',workspace_members:head.packages.map(x=>id(x.name)),
    packages:head.packages.map(pkg=>({id:id(pkg.name),name:pkg.name,manifest_path:'/fixture/'+pkg.dir+'/Cargo.toml',
      dependencies:pkg.dependencies.map(name=>({name,path:'/fixture/'+head.packages.find(x=>x.name===name).dir})),
      targets:pkg.targets.map(t=>({...t,kind:[t.kind],src_path:'/fixture/'+t.srcPath}))}))};
  const artifact=name=>JSON.stringify({reason:'compiler-artifact',package_id:id(name),target:{name:name.replaceAll('-','_'),kind:['lib']},profile:{test:true},executable:'/fake/'+name});
  const ran=[],lane=member=>runLane(p,'rust','/fixture',(file,args)=>{
    if(args[0]==='metadata')return JSON.stringify(metadata);
    if(file==='cargo')return args.includes('--lib')?args.filter((_,i)=>args[i-1]==='-p').map(artifact).join('\n'):'';
    if(args.includes('--ignored'))return '';
    if(args.includes('--list'))return (file==='/fake/akra-domain'?member:p.rootFilters.map(f=>f+'case')).map(n=>n+': test\n').join('');
    ran.push([file,args.slice(2)]);return 'test result: ok. '+(args.length-2)+' passed; 0 failed; 0 ignored;';
  });
  const contract=p.memberContracts[0].filters[0];
  const result=lane([contract+'case','domain::unrelated::case']);
  assert.deepEqual(ran.find(([file])=>file==='/fake/akra-domain')[1],[contract+'case']);
  assert.equal(result.tests.executed,p.rootFilters.length+1);
  assert.throws(()=>lane(['domain::unrelated::case']),/zero runnable tests in akra-domain/);
});
test('only a global change checks the crate graph and the shipped license notices in the Rust lane',()=>{
  const scripts=file=>{
    const ran=[];
    assert.throws(()=>runLane(planDev(input(changed(file))),'rust','/fixture',(command,args)=>{
      if(args[0]==='metadata')throw new Error('stop');
      if(command===process.execPath)ran.push(args.join(' '));
      return '';
    }),/stop/);
    return ran;
  };
  assert.deepEqual(scripts('Cargo.lock'),['scripts/check_crate_boundaries.mjs','scripts/third-party-notices.mjs --check']);
  assert.deepEqual(scripts('src/lib.rs'),[]);
});
test('the Rust lane runs a bounded member selection and reports the rest as deferred',()=>{
  const p=outboundPlan(changed('crates/outbound/src/adapter/outbound/git/history.rs')),id=name=>name==='akra-ade'?'root':name;
  const metadata={workspace_root:'/fixture',workspace_members:outbound.packages.map(x=>id(x.name)),
    packages:outbound.packages.map(pkg=>({id:id(pkg.name),name:pkg.name,manifest_path:'/fixture/'+pkg.dir+'/Cargo.toml',
      dependencies:pkg.dependencies.map(name=>({name,path:'/fixture/'+outbound.packages.find(x=>x.name===name).dir})),
      targets:pkg.targets.map(t=>({...t,kind:[t.kind],src_path:'/fixture/'+t.srcPath}))}))};
  const smoke=outboundContracts.map(f=>f+'case'),own='adapter::outbound::git::history::tests::a',ran=[],built=[];
  const result=runLane(p,'rust','/fixture',(file,args)=>{
    if(args[0]==='metadata')return JSON.stringify(metadata);
    if(file==='cargo') {
      if(!args.includes('--lib'))return '';
      const names=args.filter((_,i)=>args[i-1]==='-p');built.push(...names);
      return names.map(name=>JSON.stringify({reason:'compiler-artifact',package_id:id(name),target:{name:name.replaceAll('-','_'),kind:['lib']},profile:{test:true},executable:'/fake/'+name})).join('\n');
    }
    if(args.includes('--ignored'))return '';
    if(args.includes('--list'))return [...smoke,own,'adapter::outbound::jira::tests::c'].map(n=>n+': test\n').join('');
    ran.push(...args.slice(2));return 'test result: ok. '+(args.length-2)+' passed; 0 failed; 0 ignored;';
  });
  assert.deepEqual(built,['akra-outbound']);assert.deepEqual(ran,[...smoke,own].sort());
  assert.deepEqual(result.deferred,[{package:'akra-outbound',reason:'bounded-member-tests-left-to-prerelease',unselectedTests:1}]);
});
