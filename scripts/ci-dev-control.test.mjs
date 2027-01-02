import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync, rmSync, existsSync } from 'node:fs';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { workspaceFixture } from './ci-dev-workspace.fixture.mjs';
import { planDev } from './ci-dev-plan.mjs';
import {
  digest, latestAttempt, validateLaneReports, validateEvidenceShape, publicationDecision, decideRepair,
  policyDigest, afterRetryProducers, AFTER_PLAN, AFTER_GATE, LANE_JOBS, EVIDENCE_AGE_MS,
} from './ci-dev-evidence.mjs';
import { headCheck, parseArguments, readLaneReports, sealEvidence, failedUnderOlderPolicy, promotionIdentity, verifyCandidate, selectBaseline } from './ci-dev-control.mjs';
import { pushArguments, publishRef, publishVerified, GitHub } from './ci-dev-github.mjs';

const sha = letter => letter.repeat(40);
const head = sha('b'), tree = sha('c'), main = sha('a'), policySha = sha('d'), fingerprint = 'f'.repeat(64);
const repository = 'test/repository';
const now = Date.parse('2026-12-01T03:00:00Z');
const policy = JSON.parse(readFileSync(new URL('./ci-dev-policy.json', import.meta.url), 'utf8'));
const workspace = workspaceFixture(policy);

function fixture({ docsOnly = false } = {}) {
  const input = { schemaVersion: 1, stage: 'after', mode: docsOnly ? 'incremental' : 'bootstrap',
    baseSha: docsOnly ? main : null, sourceSha: head, sourceTreeSha: tree, policyDigest: fingerprint,
    base: workspace, head: workspace, bootstrapPolicy: workspace, policy, changes: docsOnly ? [{ status: 'M', path: 'docs/reference/ci.md' }] : [] };
  const plan = planDev(input);
  const reports = plan.requiredLanes.map(lane => {
    const result = { schemaVersion: 1, validationLevel: 'dev-integrated', lane, sourceSha: head,
      sourceTreeSha: tree, policyDigest: fingerprint, planHash: plan.planHash,
      status: 'success', conclusion: 'success', tests: { selected: 2, executed: 2,
        unit: lane === 'node' ? 'validation-commands' : 'test-cases' }, commands: [{ conclusion: 'success' }] };
    return { ...result, resultHash: digest(result) };
  });
  const needs = { plan: { result: 'success' } };
  for (const [lane, job] of Object.entries(LANE_JOBS)) needs[job.id] = { result: plan.requiredLanes.includes(lane) ? 'success' : 'skipped' };
  const run = { id: 100, workflow_id: 7, run_attempt: 1, head_sha: head, head_branch: 'dev', event: 'push',
    path: '.github/workflows/dev-after-merge.yml', status: 'completed', conclusion: 'success',
    repository: { full_name: repository }, head_repository: { full_name: repository },
    created_at: '2026-12-01T02:00:00Z', run_started_at: '2026-12-01T02:00:00Z' };
  const jobs = ['Dev After-Merge Plan', AFTER_GATE, ...Object.values(LANE_JOBS).map(x => x.name)].map(name => ({
    name, status: 'completed', conclusion: name === 'Dev After-Merge Plan' || name === AFTER_GATE ||
      plan.requiredLanes.some(lane => LANE_JOBS[lane].name === name) ? 'success' : 'skipped',
    head_sha: head, run_attempt: 1, completed_at: '2026-12-01T02:55:00Z',
  }));
  const evidence = { schemaVersion: 1, validationLevel: 'dev-integrated', repository, runId: '100', runAttempt: 1,
    workflowId: '7', sourceSha: head, sourceTreeSha: tree, sourceWorkflowBlobSha: sha('e'), policySha, policyDigest: fingerprint, headAtSeal: head,
    planHash: plan.planHash, input, plan, reports, needs,
    baseline: { mode: input.mode, baseSha: input.baseSha, headSha: head, policyDigest: fingerprint,
      baselineRunId: docsOnly ? '99' : null } };
  evidence.evidenceHash = digest(evidence);
  const expected = { repository, sourceTreeSha: tree, sourceWorkflowBlobSha: sha('e'), policyDigest: fingerprint };
  return { input, plan, reports, needs, run, jobs, evidence, expected };
}

test('complete bootstrap evidence binds source, policy, plan, all lanes and API jobs', () => {
  const f = fixture();
  assert.equal(validateEvidenceShape(f.evidence, f.run, f.jobs, f.expected, now), f.evidence);
});

function partialRerun() {
  const f = fixture();
  f.run.run_attempt = 3;
  f.jobs = f.jobs.map((job, index) => ({ ...job, id: index + 1, run_id: f.run.id }));
  f.jobs.find(job => job.name === LANE_JOBS.node.name).run_attempt = 2;
  for (const name of [LANE_JOBS['rust-macos'].name, AFTER_GATE]) {
    const job = f.jobs.find(job => job.name === name);
    f.jobs.push({ ...job, id: job.id + 10, conclusion: 'failure' });
    job.run_attempt = 3;
  }
  f.evidence.schemaVersion = 2;
  f.evidence.runAttempt = 3;
  f.evidence.producers = afterRetryProducers(f.plan, f.run, f.jobs);
  return f;
}

test('partial rerun selects live job origins from the same run and seals with the current gate', () => {
  const f = partialRerun();
  assert.equal(f.evidence.producers[AFTER_PLAN].attempt, 1);
  assert.equal(f.evidence.producers[LANE_JOBS.node.name].attempt, 2);
  assert.equal(f.evidence.producers[LANE_JOBS['rust-macos'].name].attempt, 3);
  delete f.evidence.evidenceHash;
  f.evidence.evidenceHash = digest(f.evidence);
  assert.equal(validateEvidenceShape(f.evidence, f.run, f.jobs, f.expected, now), f.evidence);
});

test('partial rerun reads only the attempt-specific artifacts of the verified lane jobs', async () => {
  const f = partialRerun();
  const api = new GitHub(repository, { token: 'test-token' });
  api.workflow = async () => ({ id: f.run.workflow_id });
  api.pages = async (path, field) => {
    assert.equal(path, 'actions/runs/100/jobs?filter=all');
    assert.equal(field, 'jobs');
    return f.jobs;
  };
  const requested = [];
  api.artifactJson = async (run, name, filename) => {
    assert.equal(run, f.run);
    requested.push(name);
    return f.reports.find(report => filename === `${report.lane}.json`);
  };
  const result = await api.retryLaneReports(f.run, f.plan, 1);
  assert.deepEqual(result.reports, f.reports);
  assert.deepEqual(result.producers, f.evidence.producers);
  assert.deepEqual(requested.sort(), [
    'ci-dev-result-node-100-2', 'ci-dev-result-rust-100-1',
    'ci-dev-result-rust-macos-100-3', 'ci-dev-result-rust-windows-100-1',
  ]);
  await assert.rejects(() => api.retryLaneReports(f.run, f.plan, 2), /plan artifact attempt/);
  api.artifactJson = async () => f.reports[0];
  await assert.rejects(() => api.retryLaneReports(f.run, f.plan, 1), /artifact does not match lane/);
});

test('publisher checks the complete job history only for evidence sealed by a partial rerun', async () => {
  for (const f of [fixture(), partialRerun()]) {
    delete f.evidence.evidenceHash;
    f.evidence.evidenceHash = digest(f.evidence);
    const api = new GitHub(repository, { token: 'test-token' });
    api.request = async path => {
      if (path === 'actions/runs/100') return f.run;
      assert.equal(path, `contents/.github/workflows/dev-after-merge.yml?ref=${head}`);
      return { type: 'file', sha: f.expected.sourceWorkflowBlobSha };
    };
    api.workflow = async () => ({ id: f.run.workflow_id });
    api.currentAttempt = async () => f.run;
    api.commit = async () => ({ tree: { sha: tree } });
    api.fingerprint = async () => fingerprint;
    api.artifactJson = async (_run, name) => {
      assert.equal(name, `dev-after-evidence-100-${f.run.run_attempt}`);
      return f.evidence;
    };
    api.pages = async (path, field) => {
      const suffix = f.evidence.schemaVersion === 2 ? 'jobs?filter=all' : 'attempts/1/jobs';
      assert.equal(path, `actions/runs/100/${suffix}`);
      assert.equal(field, 'jobs');
      return f.jobs;
    };
    assert.equal((await api.proof(100, fingerprint, { nowMs: now })).evidence, f.evidence);
  }
});

for (const [title, change, error] of [
  ['newly cancelled lane', f => f.jobs.push({ ...f.jobs.find(job => job.name === 'Dev Rust'),
    id: 41, run_attempt: 3, conclusion: 'cancelled' }), /latest GitHub job/],
  ['old lane with a new plan', f => { f.jobs[0].run_attempt = 2; }, /lane predates the selected plan/],
  ['unrelated lane source', f => { f.jobs.find(job => job.name === 'Dev Rust').head_sha = sha('a'); }, /job history/],
  ['unrelated lane run', f => { f.jobs.find(job => job.name === 'Dev Rust').run_id = 99; }, /job history/],
  ['changed producer identity', f => { f.evidence.producers['Dev Rust'].id = 41; }, /retry job origin mismatch/],
  ['stale final gate', f => { f.jobs.find(job => job.name === AFTER_GATE && job.run_attempt === 3).run_attempt = 2; }, /job must succeed/],
  ['mismatched plan in a reused artifact', f => { f.evidence.reports[0].planHash = sha('f'); }, /planHash mismatch/],
]) {
  test(`partial rerun rejects ${title}`, () => {
    const f = partialRerun();
    change(f);
    assert.throws(() => validateEvidenceShape(f.evidence, f.run, f.jobs, f.expected, now), error);
  });
}

test('documentation evidence may skip all lanes only when the plan explicitly requires none', () => {
  const f = fixture({ docsOnly: true });
  assert.deepEqual(f.plan.requiredLanes, []);
  assert.equal(validateEvidenceShape(f.evidence, f.run, f.jobs, f.expected, now), f.evidence);
  f.needs.rust.result = 'success';
  assert.throws(() => validateLaneReports(f.plan, [], f.needs, 'after'), /expected skipped/);
});

for (const mutation of [
  ['wrong source', f => { f.evidence.sourceSha = sha('e'); }],
  ['wrong tree', f => { f.evidence.sourceTreeSha = sha('e'); }],
  ['policy change', f => { f.expected.policyDigest = 'e'.repeat(64); }],
  ['new attempt', f => { f.run.run_attempt = 2; }],
  ['cancelled run', f => { f.run.conclusion = 'cancelled'; }],
  ['failed gate', f => { f.jobs.find(x => x.name === AFTER_GATE).conclusion = 'failure'; }],
  ['skipped required lane', f => { f.needs.rust.result = 'skipped'; }],
  ['missing lane', f => { f.evidence.reports.pop(); }],
  ['duplicated lane', f => { f.evidence.reports.push(f.evidence.reports[0]); }],
  ['zero tests', f => { f.evidence.reports[0].tests.selected = 0; }],
  ['incomplete tests', f => { f.evidence.reports[0].tests.executed = 1; }],
  ['wrong plan hash', f => { f.evidence.planHash = '0'.repeat(64); }],
  ['wrong API job attempt', f => { f.jobs[0].run_attempt = 2; }],
  ['duplicate API gate', f => { f.jobs.push({ ...f.jobs.find(x => x.name === AFTER_GATE) }); }],
  ['self baseline', f => { f.evidence.baseline = { mode: 'incremental', baseSha: head, headSha: head, policyDigest: fingerprint, baselineRunId: '100' }; }],
]) {
  test(`evidence rejects ${mutation[0]}`, () => {
    const f = fixture(); mutation[1](f);
    assert.throws(() => validateEvidenceShape(f.evidence, f.run, f.jobs, f.expected, now));
  });
}

test('evidence expires independently of a cached success label', () => {
  const f = fixture();
  assert.throws(() => validateEvidenceShape(f.evidence, f.run, f.jobs, f.expected, now + EVIDENCE_AGE_MS), /expired/);
});

test('later rerun failure of an older run takes precedence over a newer run ID', () => {
  const old = { id: 10, run_attempt: 2, run_started_at: '2026-12-01T02:59:00Z', conclusion: 'failure' };
  const recent = { id: 11, run_attempt: 1, run_started_at: '2026-12-01T02:58:00Z', conclusion: 'success' };
  assert.equal(latestAttempt([recent, old]), old);
  assert.throws(() => latestAttempt([recent, { ...old, run_started_at: recent.run_started_at }]), /ambiguous/);
});

test('repair avoids active work, valid evidence, code failures, live reservations and exhausted budgets', () => {
  const base = { nowMs: now, policyDigest: fingerprint, headSha: head, reservations: [] };
  assert.equal(decideRepair({ ...base }).action, 'dispatch');
  assert.equal(decideRepair({ ...base, latest: { status: 'queued' } }).action, 'noop');
  assert.equal(decideRepair({ ...base, verified: true }).action, 'noop');
  assert.match(decideRepair({ ...base, latest: { conclusion: 'failure' } }).reason, /requires-fix/);
  assert.equal(decideRepair({ ...base, latest: { conclusion: 'failure' }, policyChanged: true }).action, 'dispatch');
  assert.equal(decideRepair({ ...base, latest: { conclusion: 'cancelled' } }).action, 'dispatch');
  const reservation = { headSha: head, policyDigest: fingerprint, expiresAt: now + 1 };
  assert.equal(decideRepair({ ...base, reservations: [reservation] }).reason, 'dispatch-reserved');
  assert.equal(decideRepair({ ...base, reservations: [{ ...reservation, expiresAt: now - 1 }, { ...reservation, expiresAt: now - 2 }] }).reason, 'automatic-repair-budget-exhausted');
  assert.equal(decideRepair({ ...base, reservations: [{ ...reservation, headSha: main }] }).action, 'dispatch');
});

test('head admission rejects stale runs and dispatch ref races', async () => {
  const api = { branch: async () => head };
  assert.equal(await headCheck(api, head, ''), head);
  await assert.rejects(() => headCheck(api, main), /superseded/);
  await assert.rejects(() => headCheck(api, head, main), /dispatch source changed/);
});

test('publication is monotonically fast-forward, including old out-of-order completion', () => {
  assert.equal(publicationDecision('ahead'), 'advance');
  assert.equal(publicationDecision('identical'), 'already-published');
  assert.equal(publicationDecision('behind'), 'obsolete');
  assert.throws(() => publicationDecision('diverged'), /force update is forbidden/);
  assert.deepEqual(pushArguments(main, head), ['push', '--porcelain', `--force-with-lease=refs/heads/main:${main}`, 'origin', `${head}:refs/heads/main`]);
});

test('SSH publisher verifies ancestry before creating a key and never checks out product code', async () => {
  let commands = [], keyPath;
  const api = { repository, ancestor: async () => true, request: async () => ({ ssh_keys: ['ssh-ed25519 AAAA'] }) };
  await publishRef(api, main, head, { privateKey: '-----BEGIN OPENSSH PRIVATE KEY-----\nTEST\n-----END OPENSSH PRIVATE KEY-----',
    exec: (file, args, options) => {
      commands.push([file, args]);
      assert.equal(options.env.MAIN_PUBLISH_DEPLOY_KEY, undefined);
      const match = /-i '([^']+)'/.exec(options.env.GIT_SSH_COMMAND); keyPath = match[1];
      assert.ok(existsSync(keyPath)); assert.ok(options.env.GIT_SSH_COMMAND.includes('StrictHostKeyChecking=yes'));
      return '';
    } });
  assert.ok(commands.some(([, args]) => args[0] === 'fetch' && args.includes('--filter=blob:none')));
  assert.ok(commands.every(([, args]) => !args.includes('checkout')));
  assert.equal(existsSync(keyPath), false);
  commands = [];
  await assert.rejects(() => publishRef({ ...api, ancestor: async () => false }, main, head, { privateKey: 'PRIVATE KEY', exec: () => commands.push(1) }), /non-fast-forward/);
  assert.deepEqual(commands, []);
});

test('successful H can publish after dev advanced; unrelated or reversed history cannot', async () => {
  const f = fixture();
  const api = { repository, proof: async () => ({ run: f.run, evidence: f.evidence }),
    branch: async name => name === 'dev' ? sha('e') : main, ancestor: async () => true,
    compare: async () => 'behind' };
  const result = await publishVerified(api, '100', fingerprint);
  assert.equal(result.action, 'obsolete');
  await assert.rejects(() => publishVerified({ ...api, ancestor: async () => false }, '100', fingerprint), /no longer in dev history/);
});

test('lane artifacts reject duplicate or misleading identities before reading proof', () => {
  const root = mkdtempSync(join(tmpdir(), 'akra-control-test-'));
  try {
    const f = fixture(); const report = f.reports[0];
    const artifact = join(root, `ci-dev-result-${report.lane}-100-1`); mkdirSync(artifact);
    writeFileSync(join(artifact, `${report.lane}.json`), JSON.stringify(report));
    assert.equal(readLaneReports(root, '100', () => 1).length, 1);
    assert.throws(() => readLaneReports(root, '101', () => 1), /name/);
    writeFileSync(join(artifact, 'unexpected.json'), '{}');
    assert.throws(() => readLaneReports(root, '100', () => 1), /exactly one/);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test('single and multiple exact lane downloads preserve the required layout and proof hashes', () => {
  for (const stage of ['pre', 'after']) {
    for (const lanes of [['node'], ['rust'], ['node', 'rust']]) {
      const root = mkdtempSync(join(tmpdir(), 'akra-control-layout-'));
      try {
        const files = { node: 'desktop/src/renderer/App.tsx', rust: 'crates/issue-core/src/issue_work.rs' };
        const input = { ...fixture().input, stage, mode: 'incremental', baseSha: main,
          changes: lanes.map(lane => ({ status: 'M', path: files[lane] })) };
        const plan = planDev(input);
        assert.deepEqual(plan.requiredLanes, lanes);
        const needs = { plan: { result: 'success' } };
        for (const [lane, job] of Object.entries(LANE_JOBS)) needs[job.id] = {
          result: lanes.includes(lane) ? 'success' : 'skipped',
        };
        const reports = lanes.map(lane => {
          const result = { schemaVersion: 1, lane, sourceSha: plan.sourceSha, sourceTreeSha: plan.sourceTreeSha,
            policyDigest: plan.policyDigest, planHash: plan.planHash, status: 'success', conclusion: 'success',
            tests: { selected: 1, executed: 1, unit: lane === 'node' ? 'validation-commands' : 'test-cases' },
            commands: [{ conclusion: 'success' }] };
          return { ...result, resultHash: digest(result) };
        });
        const flat = join(root, reports[0].lane + '.json');
        writeFileSync(flat, JSON.stringify(reports[0]));
        assert.throws(() => readLaneReports(root, '100', () => 1), /result artifacts must be directories/);
        rmSync(flat);
        for (const report of reports) {
          const artifact = join(root, `ci-dev-result-${report.lane}-100-1`);
          mkdirSync(artifact);
          writeFileSync(join(artifact, report.lane + '.json'), JSON.stringify(report));
        }
        const read = readLaneReports(root, '100', () => 1);
        assert.deepEqual(read, reports);
        assert.doesNotThrow(() => validateLaneReports(plan, read, needs, stage));
        const corrupt = { ...reports[0], resultHash: '0'.repeat(64) };
        writeFileSync(join(root, `ci-dev-result-${corrupt.lane}-100-1`, corrupt.lane + '.json'), JSON.stringify(corrupt));
        assert.throws(() => readLaneReports(root, '100', () => 1), /lane result hash mismatch/);
      } finally { rmSync(root, { recursive: true, force: true }); }
    }
  }
});

test('a partial PR rerun seals the lane that passed in an earlier attempt', async () => {
  const root = mkdtempSync(join(tmpdir(), 'akra-control-test-'));
  const names = ['GITHUB_RUN_ID', 'GITHUB_RUN_ATTEMPT', 'PLAN_ATTEMPT', 'NEEDS_JSON', 'GITHUB_OUTPUT', 'GITHUB_STEP_SUMMARY'];
  const saved = Object.fromEntries(names.map(name => [name, process.env[name]]));
  try {
    const git = args => execFileSync('git', args, { cwd: root, encoding: 'utf8' }).trim();
    git(['init', '--quiet']);
    git(['-c', 'user.name=CI fixture', '-c', 'user.email=fixture@localhost.invalid', 'commit', '--quiet', '--allow-empty', '-m', 'source']);
    const input = { ...fixture().input, stage: 'pre', mode: 'incremental', baseSha: main, bootstrapPolicy: undefined,
      sourceSha: git(['rev-parse', 'HEAD']), sourceTreeSha: git(['rev-parse', 'HEAD^{tree}']), changes: [{ status: 'M', path: 'Cargo.lock' }] };
    const plan = planDev(input);
    assert.deepEqual(plan.requiredLanes, ['node', 'rust']);
    const attempts = { rust: 1, node: 2 };
    for (const lane of plan.requiredLanes) {
      const report = { schemaVersion: 1, lane, sourceSha: plan.sourceSha, sourceTreeSha: plan.sourceTreeSha,
        policyDigest: plan.policyDigest, planHash: plan.planHash, status: 'success', conclusion: 'success',
        tests: { selected: 1, executed: 1, unit: lane === 'node' ? 'validation-commands' : 'test-cases' }, commands: [{ conclusion: 'success' }] };
      const artifact = join(root, 'results', `ci-dev-result-${lane}-100-${attempts[lane]}`); mkdirSync(artifact, { recursive: true });
      writeFileSync(join(artifact, `${lane}.json`), JSON.stringify({ ...report, resultHash: digest(report) }));
    }
    writeFileSync(join(root, 'input.json'), JSON.stringify(input)); writeFileSync(join(root, 'plan.json'), JSON.stringify(plan));
    const seal = rust => {
      const lane = attempt => ({ result: 'success', outputs: { attempt: String(attempt) } });
      delete process.env.GITHUB_OUTPUT; delete process.env.GITHUB_STEP_SUMMARY;
      Object.assign(process.env, { GITHUB_RUN_ID: '100', GITHUB_RUN_ATTEMPT: '2', PLAN_ATTEMPT: '1',
        NEEDS_JSON: JSON.stringify({ plan: { result: 'success' }, rust: lane(rust), node: lane(attempts.node) }) });
      return sealEvidence({ repository }, { stage: 'pre', input: join(root, 'input.json'), plan: join(root, 'plan.json'),
        results: join(root, 'results'), out: join(root, 'evidence.json'), 'source-path': root });
    };
    assert.equal((await seal(1)).reports.length, 2);
    await assert.rejects(() => seal(2), /artifact name does not match/);
  } finally {
    for (const name of names) if (saved[name] === undefined) delete process.env[name]; else process.env[name] = saved[name];
    rmSync(root, { recursive: true, force: true });
  }
});

test('publisher proof rejects a newer failed attempt before trusting an old success artifact', async () => {
  const f = fixture(); const api = new GitHub(repository, { token: 'TEST' });
  api.request = async () => f.run;
  api.workflow = async () => ({ id: 7 });
  api.currentAttempt = async () => ({ ...f.run, id: 101, conclusion: 'failure' });
  api.artifactJson = async () => { throw new Error('artifact must not be trusted'); };
  await assert.rejects(() => api.proof(100, fingerprint), /superseded/);
});

test('policy fingerprint cannot omit the control or worker definition', () => {
  assert.throws(() => policyDigest([]), /missing trusted policy input/);
});

test('CLI rejects repeated arguments and accepts explicit empty optional expected SHA', () => {
  assert.deepEqual(parseArguments(['head-check', '--sha', head, '--expected-sha', '']).options, { sha: head, 'expected-sha': '' });
  assert.throws(() => parseArguments(['head-check', '--sha', head, '--sha', main]), /duplicate/);
});

test('GitHub request preserves exact repository-root, nested and global API endpoints', async () => {
  const calls = [];
  const api = new GitHub(repository, { token: 'TEST', fetchImpl: async (url, options) => {
    calls.push({ url, method: options.method });
    return new Response(JSON.stringify({ default_branch: 'prerelease' }), { status: 200 });
  } });
  assert.equal((await api.request('')).default_branch, 'prerelease');
  await api.request('git/ref/heads/dev');
  await api.request('actions/runs?branch=dev&per_page=100');
  await api.request('/meta');
  assert.deepEqual(calls, [
    { url: 'https://api.github.com/repos/test/repository', method: 'GET' },
    { url: 'https://api.github.com/repos/test/repository/git/ref/heads/dev', method: 'GET' },
    { url: 'https://api.github.com/repos/test/repository/actions/runs?branch=dev&per_page=100', method: 'GET' },
    { url: 'https://api.github.com/meta', method: 'GET' },
  ]);
});

test('prior-policy failure permits bounded revalidation only with verified policy origin', async () => {
  const run = { id: 100, run_attempt: 1, head_sha: head, conclusion: 'failure' };
  const previous = { headSha: head, policyDigest: 'e'.repeat(64), policySha };
  const api = { artifactJson: async () => previous, ancestor: async () => true, fingerprint: async () => previous.policyDigest };
  assert.equal(await failedUnderOlderPolicy(api, run, { digest: fingerprint, defaultHead: head }), true);
  assert.equal(await failedUnderOlderPolicy({ ...api, fingerprint: async () => fingerprint }, run, { digest: fingerprint, defaultHead: head }), false);
  assert.equal(await failedUnderOlderPolicy(api, { ...run, conclusion: 'success' }, { digest: fingerprint }), false);
});

test('latest-attempt scans reject truncated API lists rather than overlooking a rerun', async () => {
  const api = new GitHub(repository, { token: 'TEST' });
  api.request = async () => ({ total_count: 101, values: Array.from({ length: 100 }, (_, id) => ({ id })) });
  await assert.rejects(() => api.pages('items', 'values', 1), /bounded complete scan/);
  assert.equal((await api.pages('items', 'values', 1, { allowTruncated: true })).length, 100);
});

test('automatic publisher repair stops after three attempts and avoids recursive failure storms', async () => {
  const api = new GitHub(repository, { token: 'TEST' });
  api.workflow = async () => ({ id: 10 });
  api.pages = async path => path.includes('status=') ? [] : [
    { display_title: 'Confirm main from after run 100', run_attempt: 1 },
    { display_title: 'Confirm main from after run 100', run_attempt: 2 },
    { display_title: 'Confirm main from after run 99', run_attempt: 10 },
  ];
  api.request = async (path, options) => {
    assert.notEqual(options?.method, 'POST', 'exhausted publisher must not dispatch');
    assert.equal(path, 'actions/runs/100');
    return { created_at: '2026-12-01T02:00:00Z' };
  };
  assert.deepEqual(await api.confirmDispatch('100'), { action: 'noop', reason: 'publisher-retry-budget-exhausted', attempts: 3 });
});

test('fixed promotion names bind confirmed source, prerelease base and exact candidate', () => {
  const candidate = sha('e');
  assert.deepEqual(promotionIdentity(`promote/prerelease-${head}-${main}-${candidate}`),
    { sourceSha: head, baseSha: main, candidateSha: candidate });
  assert.throws(() => promotionIdentity('promote/prerelease-floating'), /complete/);
});

test('combined candidate preserves the confirmed product tree and exact parent order', async () => {
  const candidate = sha('e');
  const merge = { tree: { sha: tree }, parents: [{ sha: main }, { sha: head }] };
  const source = { tree: { sha: tree } };
  const api = { commit: async id => id === candidate ? merge : source, ancestor: async () => true };
  const identity = { sourceSha: head, baseSha: main, candidateSha: candidate };
  assert.equal(await verifyCandidate(api, identity), merge);
  await assert.rejects(() => verifyCandidate({ ...api, commit: async id => id === candidate ? { ...merge, tree: { sha: sha('f') } } : source }, identity), /product tree differs/);
  await assert.rejects(() => verifyCandidate({ ...api, commit: async id => id === candidate ? { ...merge, parents: [{ sha: head }, { sha: main }] } : source }, identity), /merge exactly/);
  assert.equal(await verifyCandidate(api, { ...identity, candidateSha: head }), source);
});

test('real Git baseline checks its immediate parent and spans cancelled intermediate commits', async () => {
  const root = mkdtempSync(join(tmpdir(), 'akra-cumulative-baseline-'));
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^GIT_/i.test(key)));
  const git = args => execFileSync('git', ['-c', 'core.hooksPath=/dev/null', ...args], { cwd: root, env, encoding: 'utf8' }).trim();
  try {
    git(['init', '-q']); git(['config', 'user.name', 'CI fixture']); git(['config', 'user.email', 'fixture@example.invalid']);
    writeFileSync(join(root, 'baseline.txt'), 'baseline'); git(['add', '.']); git(['commit', '-qm', 'baseline']); const verified = git(['rev-parse', 'HEAD']);
    writeFileSync(join(root, 'native.txt'), 'change A'); git(['add', '.']); git(['commit', '-qm', 'cancelled change A']); const cancelled = git(['rev-parse', 'HEAD']);
    writeFileSync(join(root, 'issue-core.txt'), 'change B'); git(['add', '.']); git(['commit', '-qm', 'current change B']); const current = git(['rev-parse', 'HEAD']);
    let history = [
      { id: 100, run_attempt: 1, head_sha: verified, status: 'completed', conclusion: 'success', run_started_at: '2026-12-01T01:00:00Z' },
      { id: 101, run_attempt: 1, head_sha: cancelled, status: 'completed', conclusion: 'success', run_started_at: '2026-12-01T02:00:00Z' },
    ];
    const lookups = [];
    const proofs = [];
    const api = {
      branch: async () => current,
      runs: async sha => {
        lookups.push(sha);
        return history.filter(run => !sha || run.head_sha === sha);
      },
      proof: async (id, digest) => {
        assert.equal(digest, fingerprint);
        proofs.push(id);
        return { run: history.find(run => run.id === id) };
      },
    };
    const options = { headSha: current, sourcePath: root, policy: { sha: policySha, digest: fingerprint } };
    const parent = await selectBaseline(api, options);
    assert.equal(parent.baseSha, cancelled);
    assert.equal(parent.baselineRunId, '101');
    assert.deepEqual(lookups.splice(0), [cancelled]);
    assert.deepEqual(proofs.splice(0), [101]);

    history[1].conclusion = 'cancelled';
    const baseline = await selectBaseline(api, options);
    assert.equal(baseline.baseSha, verified);
    assert.equal(baseline.baselineRunId, '100');
    assert.deepEqual(lookups.splice(0), [cancelled, undefined]);
    assert.deepEqual(proofs.splice(0), [100]);
    assert.deepEqual(git(['diff', '--name-only', baseline.baseSha, current]).split('\n').sort(), ['issue-core.txt', 'native.txt']);

    history = [...history, { ...history[0], id: 102, conclusion: 'failure', run_started_at: '2026-12-01T02:30:00Z' }];
    const bootstrap = await selectBaseline(api, options);
    assert.deepEqual(lookups, [cancelled, undefined]);
    assert.deepEqual(proofs, []);
    assert.equal(bootstrap.mode, 'bootstrap'); assert.equal(bootstrap.baseSha, null);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test('publication recovers an ambiguous push response by reading main without rerunning tests', async () => {
  const f = fixture(); let observed = main; let pushes = 0;
  const api = { repository, proof: async () => ({ run: f.run, evidence: f.evidence }),
    branch: async name => name === 'main' ? observed : name === 'dev' ? sha('e') : main,
    ancestor: async () => true, compare: async () => 'ahead', currentAttempt: async () => f.run,
    fingerprint: async () => fingerprint,
    request: async path => path === '/meta' ? { ssh_keys: ['ssh-ed25519 AAAA'] } : { default_branch: 'prerelease' } };
  const result = await publishVerified(api, '100', fingerprint, { privateKey: '-----BEGIN PRIVATE KEY-----\nTEST',
    exec: (file, args) => {
      if (args[0] === 'push') { pushes += 1; observed = head; throw new Error('simulated transport timeout after server update'); }
      return '';
    } });
  assert.equal(result.action, 'published-after-uncertain-response'); assert.equal(result.mainSha, head); assert.equal(pushes, 1);
});

test('an accepted publication rechecks the old ref and still requires proof of the new head', async () => {
  const { run } = fixture();
  const unrelated = sha('f');
  const cases = [
    { readbacks: [main, main, head], delays: [500, 1_000], published: true },
    { readbacks: [main], delays: [500, 1_000, 2_000, 4_000, 8_000], published: false },
    { readbacks: [unrelated], delays: [], published: false },
  ];
  for (const { readbacks, delays, published } of cases) {
    let pushes = 0;
    let reads = 0;
    const waits = [];
    const api = { repository, proof: async () => ({ run }),
      branch: async name => {
        if (name === 'dev') return head;
        if (name === 'prerelease') return policySha;
        if (pushes === 0) return main;
        return readbacks[reads++] ?? readbacks.at(-1);
      },
      ancestor: async (base, tip) => tip === head && [main, head].includes(base),
      compare: async () => 'ahead', currentAttempt: async () => run,
      fingerprint: async () => fingerprint,
      request: async path => path === '/meta' ? { ssh_keys: ['ssh-ed25519 AAAA'] } : { default_branch: 'prerelease' } };
    const result = publishVerified(api, '100', fingerprint, {
      privateKey: '-----BEGIN PRIVATE KEY-----\nTEST',
      exec: (_file, args) => { if (args[0] === 'push') pushes += 1; return ''; },
      waitForMainVisibility: async delayMs => { waits.push(delayMs); },
    });
    if (published) {
      assert.deepEqual(await result, { action: 'published', sourceSha: head, mainSha: head });
    } else {
      await assert.rejects(result, /main did not reach the verified commit/);
    }
    assert.equal(pushes, 1);
    assert.equal(reads, delays.length + 1);
    assert.deepEqual(waits, delays);
  }
});
