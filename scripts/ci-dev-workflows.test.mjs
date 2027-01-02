import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const workflow = name => readFileSync(new URL('../.github/workflows/' + name + '.yml', import.meta.url), 'utf8');
const header = text => text.slice(0, text.indexOf('\njobs:'));
const events = text => header(text).match(/^(?:'on'|on):\n([\s\S]*?)(?=^permissions:)/m)?.[1] ?? '';
const job = (text, name) => text.match(new RegExp('^  ' + name + ':\\n([\\s\\S]*?)(?=^  [a-z_]+:|$(?![\\s\\S]))', 'm'))?.[1] ?? '';
const pr = workflow('dev-pr-checks');
const after = workflow('dev-after-merge');
const full = workflow('native-pr-checks');

test('the Node surface gate and CI Scope run every script test', () => {
  const surfaces = readFileSync(new URL('./check_node_surfaces.sh', import.meta.url), 'utf8');
  const globs = [...surfaces.matchAll(/^\s*(?:python3 -I -B )?(scripts\/\S+\.test\.(?:mjs|py))/gm)]
    .map(([, glob]) => new RegExp('^' + glob.replaceAll('.', '\\.').replaceAll('*', '[^/]*') + '$'));
  const tests = execFileSync('git', ['ls-files', 'scripts/*.test.*'], { cwd: new URL('..', import.meta.url), encoding: 'utf8' })
    .trim().split('\n');
  assert.ok(tests.length > 40);
  assert.deepEqual(tests.filter(file => !globs.some(glob => glob.test(file))), []);
  assert.match(job(full, 'scope'), /run: node --test scripts\/\*\.test\.mjs\n/);
  for (const command of ['"${blog_python}" -I -B tests/test_tech_blog.py', '"${blog_python}" -I -B tests/test_tech_blog_studio.py',
    'npm --prefix desktop test', 'npm --prefix desktop/packaging test']) assert.ok(surfaces.includes(`\n${command}\n`), command);
  // Without this install the image tests of the tech blog skip in CI, and the gate still passes.
  assert.match(surfaces, /if \[\[ -n "\$\{CI:-\}" \]\]; then[\s\S]*?--require-hashes --requirement scripts\/ci-python-requirements\.txt\nfi\n/);
  const desktop = JSON.parse(readFileSync(new URL('../desktop/package.json', import.meta.url), 'utf8'));
  assert.match(desktop.scripts.posttest, /"scripts\/\*\.test\.mjs"/);
});

test('jobs that run the script tests install the pinned Rust toolchain first', () => {
  const installed = 'uses: dtolnay/rust-toolchain@';
  for (const [lane, tests] of [
    [job(full, 'scope'), 'run: node --test scripts/*.test.mjs'],
    [job(full, 'node_surfaces'), 'bash scripts/check_node_surfaces.sh'],
    [job(pr, 'node'), '--lane node'],
    [job(after, 'node'), '--lane node'],
  ]) {
    assert.ok(lane.includes(installed) && lane.includes(tests), tests);
    assert.ok(lane.indexOf(installed) < lane.indexOf(tests), tests);
  }
});

test('small dev PR runs cancel only the same PR and always create the required gate', () => {
  assert.match(events(pr), /pull_request:/);
  assert.match(events(pr), /\n    - dev\n/);
  for (const event of ['opened', 'synchronize', 'reopened', 'ready_for_review']) assert.match(events(pr), new RegExp('- ' + event));
  assert.doesNotMatch(events(pr), /paths(?:-ignore)?:|push:|workflow_dispatch:/);
  assert.match(header(pr), /group: dev-pr-\$\{\{ github\.event\.pull_request\.number \}\}/);
  assert.match(header(pr), /cancel-in-progress: true/);
  assert.match(job(pr, 'gate'), /name: Dev Gate\n    if: always\(\)/);
  assert.match(job(pr, 'gate'), /ci-dev-control\.mjs seal --stage pre/);
  // 기획 승인 조건 (plan 44 §5.7): base 의 검사가 PR 의 파일을 본다. 실패하면 Dev Gate 가 실패한다.
  assert.match(job(pr, 'gate'), /node policy\/desktop\/scripts\/check-plan-screens\.mjs --root source\n/);
  assert.doesNotMatch(job(pr, 'gate'), /Check plan screens and approval\n\s+if:|continue-on-error/);
  // 에이전트 문서 검사 (plan 46 §7.1): base 의 검사기가 PR 의 파일을 본다.
  assert.match(job(pr, 'gate'), /node policy\/scripts\/agent\/check-agent-docs\.mjs --root source\n/);
  assert.doesNotMatch(job(pr, 'gate'), /Check agent documents and skills\n\s+if:/);
  assert.doesNotMatch(header(pr), /contents: write|pull_request_target/);
});

test('a partial PR rerun reads the plan and each lane report from the attempt that made them', () => {
  assert.match(job(pr, 'plan'), /plan_attempt: \$\{\{ github\.run_attempt \}\}/);
  for (const name of ['rust', 'node', 'gate']) {
    assert.match(job(pr, name), /name: ci-dev-plan-\$\{\{ github\.run_id \}\}-\$\{\{ needs\.plan\.outputs\.plan_attempt \}\}/, name);
  }
  for (const lane of ['rust', 'node']) {
    assert.match(job(pr, lane), /\n      attempt: \$\{\{ github\.run_attempt \}\}/);
    const artifact = `ci-dev-result-${lane}-\${{ github.run_id }}-\${{ needs.${lane}.outputs.attempt }}`;
    const step = job(pr, 'gate').split(/(?=^    - )/m).find(step => step.includes(`name: ${artifact}`));
    assert.ok(step, lane);
    assert.ok(step.includes(`path: results/${artifact}`), lane);
    assert.ok(step.includes(`if: needs.${lane}.result == 'success'`), lane);
    assert.doesNotMatch(step, /pattern:|merge-multiple:|continue-on-error/);
  }
  assert.match(job(pr, 'gate'), /PLAN_ATTEMPT: \$\{\{ needs\.plan\.outputs\.plan_attempt \}\}/);
});

test('after-merge cancellation groups the branch rather than commit or run', () => {
  assert.match(events(after), /push:[\s\S]*?- dev/);
  assert.match(events(after), /workflow_dispatch:/);
  assert.match(events(after), /expected_sha:/);
  assert.match(events(after), /repair_key:/);
  assert.match(header(after), /group: dev-after-refs\/heads\/dev\n  cancel-in-progress: true/);
  assert.doesNotMatch(header(after), /group:.*(?:github\.sha|run_id|run_attempt)/);
  assert.match(job(after, 'plan'), /test "\$GITHUB_REF" = refs\/heads\/dev/);
  assert.match(job(after, 'plan'), /head-check --sha "\$GITHUB_SHA" --expected-sha "\$EXPECTED_SHA"/);
});

test('after-merge selects a proven ancestor and a distinct source snapshot', () => {
  const plan = job(after, 'plan');
  assert.match(plan, /ref: \$\{\{ github\.event\.repository\.default_branch \}\}/);
  assert.match(plan, /ref: \$\{\{ github\.sha \}\}[\s\S]*?path: source/);
  assert.match(plan, /ci-dev-control\.mjs baseline --source-path source --policy-path policy/);
  assert.match(plan, /ref: \$\{\{ steps\.baseline\.outputs\.base_sha \}\}[\s\S]*?path: baseline/);
  assert.match(plan, /--base-path baseline[\s\S]*?--stage after[\s\S]*?--bootstrap "\$BOOTSTRAP" --policy-digest "\$POLICY_DIGEST"/);
  assert.match(plan, /plan_attempt: \$\{\{ github\.run_attempt \}\}/);
  assert.match(plan, /name: ci-dev-plan-\$\{\{ github\.run_id \}\}-\$\{\{ github\.run_attempt \}\}/);
  assert.doesNotMatch(after, /github\.event\.before/);
});

test('every after-merge lane uses frozen source and policy SHAs with stale guards', () => {
  for (const name of ['rust', 'node', 'platform_windows', 'platform_macos']) {
    const lane = job(after, name);
    assert.match(lane, /ref: \$\{\{ needs\.plan\.outputs\.source_sha \}\}/, name);
    assert.match(lane, /ref: \$\{\{ needs\.plan\.outputs\.policy_sha \}\}/, name);
    assert.match(lane, /name: ci-dev-plan-\$\{\{ github\.run_id \}\}-\$\{\{ needs\.plan\.outputs\.plan_attempt \}\}/, name);
    assert.equal((lane.match(/ci-dev-control\.mjs head-check/g) ?? []).length, 2, name);
    assert.match(lane, /node policy\/scripts\/ci-dev-run\.mjs --base-path baseline/);
    assert.doesNotMatch(lane, /ref: dev\n|ref: refs\/heads\/dev/);
  }
  const gate = job(after, 'gate');
  assert.match(gate, /name: Post-Merge Gate\n    if: always\(\)/);
  for (const name of ['plan', 'rust', 'node', 'platform_windows', 'platform_macos']) assert.match(gate, new RegExp('    - ' + name + '\\n'));
  // Independent named downloads keep the artifact directory when exactly one lane succeeds.
  for (const [lane, producer] of [['rust', 'rust'], ['node', 'node'], ['rust-windows', 'platform_windows'], ['rust-macos', 'platform_macos']]) {
    const artifact = `ci-dev-result-${lane}-\${{ github.run_id }}-\${{ github.run_attempt }}`;
    const step = gate.split(/(?=^    - )/m).find(step => step.includes(`name: ${artifact}`));
    assert.ok(step, lane);
    assert.ok(step.includes(`path: results/${artifact}`), lane);
    assert.ok(step.includes(`needs.${producer}.result == 'success'`), lane);
    assert.match(step, /needs\.plan\.result == 'success' && needs\.plan\.outputs\.plan_attempt == github\.run_attempt/);
    assert.doesNotMatch(step, /pattern:|merge-multiple:|continue-on-error/);
  }
  assert.match(gate, /name: ci-dev-plan-\$\{\{ github\.run_id \}\}-\$\{\{ needs\.plan\.outputs\.plan_attempt \}\}/);
  assert.match(gate, /needs\.plan\.outputs\.plan_attempt == github\.run_attempt/);
  assert.match(gate, /PLAN_ATTEMPT: \$\{\{ needs\.plan\.outputs\.plan_attempt \}\}/);
  assert.match(gate, /NEEDS_JSON: \$\{\{ toJSON\(needs\) \}\}/);
  assert.match(gate, /--baseline ci-state\/baseline\.json/);
  assert.match(gate, /name: dev-after-evidence-\$\{\{ github\.run_id \}\}-\$\{\{ github\.run_attempt \}\}/);
  assert.match(gate, /path: ci-state\/evidence\.json\n        if-no-files-found: error/);
});

test('Windows native validation retains the trusted image Node instead of the shared toolcache', () => {
  const windows = job(after, 'platform_windows');
  const installs = windows.split(/(?=^    - )/m).filter(step => step.includes('uses: actions/setup-node@'));
  assert.equal(installs.length, 1);
  for (const install of installs) assert.match(install, /if: runner\.os != 'Windows'/);
  assert.match(job(full, 'portable_native'), /if: runner\.os != 'Windows'/);
  assert.match(job(full, 'selected_rust'), /if: runner\.os != 'Windows'/);
  assert.match(windows, /--lane rust-windows --result results\/rust-windows\.json/);
  assert.doesNotMatch(windows, /icacls|Set-Acl|--skip/);
});

test('PR caches are read-only and successful after-merge lanes produce compatible snapshots', () => {
  assert.doesNotMatch(pr, /actions\/cache\/save@/);
  for (const name of ['rust', 'platform_windows', 'platform_macos']) {
    const lane = job(after, name);
    assert.match(lane, /actions\/cache\/restore@/);
    assert.match(lane, /actions\/cache\/save@/);
    assert.match(lane, /steps\.seal_cache\.outputs\.sealed == 'true'/);
    assert.match(lane, /node \.\.\/policy\/scripts\/ci-cache-inputs\.mjs seal/);
  }
  assert.match(job(pr, 'rust'), /AKRA_CI_CACHE_LANE: dev-rust/);
  assert.match(job(after, 'rust'), /AKRA_CI_CACHE_LANE: dev-rust/);
});

test('main publication is a short isolated writer and never runs product code', () => {
  const publisher = workflow('main-confirm');
  assert.ok(publisher.includes('run-name: Confirm main from after run ${{ inputs.run_id || github.event.workflow_run.id }}'));
  assert.match(events(publisher), /workflow_run:[\s\S]*?- Dev After-Merge/);
  assert.match(header(publisher), /group: main-confirm-publisher\n  cancel-in-progress: false/);
  assert.match(publisher, /environment: main-confirm/);
  assert.match(publisher, /MAIN_PUBLISH_DEPLOY_KEY: \$\{\{ secrets\.MAIN_PUBLISH_DEPLOY_KEY \}\}/);
  assert.match(publisher, /RUN_ID: \$\{\{ inputs\.run_id \|\| github\.event\.workflow_run\.id \}\}/);
  assert.match(publisher, /ci-dev-control\.mjs publish --run-id "\$RUN_ID" --policy-path policy/);
  assert.doesNotMatch(publisher, /cargo |npm |ci-dev-run|download-artifact|path: source/);
  for (const text of [pr, after, full, workflow('dev-ci-reconcile')]) assert.doesNotMatch(text, /MAIN_PUBLISH_DEPLOY_KEY/);
});

test('reconciliation reserves a bounded repair before dispatch and can recover publisher lag', () => {
  const repair = workflow('dev-ci-reconcile');
  assert.match(header(repair), /group: dev-after-reconcile\n  cancel-in-progress: false/);
  assert.match(events(repair), /- Dev After-Merge/);
  assert.match(events(repair), /- Confirm Main/);
  assert.match(events(repair), /schedule:/);
  assert.match(events(repair), /workflow_dispatch:/);
  assert.ok(repair.indexOf('path: ci-state/repair-reservation.json') < repair.indexOf('ci-dev-control.mjs dispatch-repair'));
  assert.match(repair, /steps\.reconcile\.outputs\.action == 'dispatch'/);
  assert.doesNotMatch(repair, /contents: write|MAIN_PUBLISH_DEPLOY_KEY/);
});

test('prerelease full validation is tied to its candidate PR and includes real Linux boundaries', () => {
  assert.match(events(full), /branches: \[prerelease\]/);
  assert.doesNotMatch(events(full), /^  push:/m);
  assert.match(header(full), /group: prerelease-full-\$\{\{ github\.event\.pull_request\.number \|\| github\.ref \}\}/);
  assert.match(job(full, 'promotion_guard'), /ci-dev-control\.mjs verify-promotion/);
  assert.equal((full.match(/--head-sha \"\$CANDIDATE_SHA\" --base-sha \"\$BASE_SHA\"/g) ?? []).length, 2);
  assert.match(job(full, 'ci_gate'), /node ci-policy\/scripts\/ci-dev-control\.mjs verify-promotion/);
  assert.match(job(full, 'scope'), /needs: promotion_guard/);
  assert.equal((full.match(/AKRA_CI_REQUESTED_SCOPE: full/g) ?? []).length, 2);
  assert.match(job(full, 'linux_validator'), /uses: \.\/\.github\/workflows\/linux-validator-native\.yml/);
  assert.match(job(full, 'ci_gate'), /test "\$CANDIDATE_RESULT" = success/);
  assert.match(job(full, 'ci_gate'), /test "\$LINUX_RESULT" = success/);
  const linux = workflow('linux-validator-native');
  assert.match(events(linux), /workflow_call:/);
  assert.doesNotMatch(events(linux), /pull_request:|push:/);
  assert.match(linux, /-- --ignored --test-threads=1 --nocapture/);
  assert.doesNotMatch(linux, /lifecycle_only/);
});

test('prerelease warmers do not repeat tests and promotion freezes one explicitly requested SHA', () => {
  const warm = workflow('prerelease-cache-warm');
  assert.match(events(warm), /push:[\s\S]*?- prerelease/);
  assert.doesNotMatch(events(warm), /- dev\n|- main\n/);
  for (const command of warm.split('\n').filter(line => /run:.*cargo test/.test(line))) assert.match(command, /--no-run/);
  assert.doesNotMatch(warm, /run_native_rust_contracts|npm run e2e|check_native_confirmation_process/);
  const promote = workflow('promote-prerelease');
  assert.match(events(promote), /workflow_dispatch:/);
  assert.doesNotMatch(events(promote), /push:|workflow_run:/);
  assert.match(promote, /ci-dev-control\.mjs promote --policy-path policy --sha "\$CANDIDATE_SHA"/);
  assert.match(header(promote), /cancel-in-progress: false/);
});

test('only a planned transfer requests full policy history in the Rust lane',()=>{
  for(const workflow of [pr,after]) {
    assert.ok(job(workflow,'plan').includes('transfer_inventory: ${{ steps.plan.outputs.transfer_inventory }}'));
    const rust=job(workflow,'rust');
    assert.match(rust,/ref: \$\{\{ needs\.plan\.outputs\.policy_sha \}\}\s+path: policy/);
    const conditional="fetch-depth: ${{ needs.plan.outputs.transfer_inventory == 'true' && '0' || '1' }}";
    assert.ok(rust.includes(conditional+'\n        persist-credentials: false'));
    assert.equal(workflow.split(conditional).length,2);
  }
});
