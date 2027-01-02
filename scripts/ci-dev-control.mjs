#!/usr/bin/env node
import { execFileSync } from 'node:child_process';
import { appendFileSync, existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  AFTER_WORKFLOW, RECONCILE_WORKFLOW, ACTIVE_STATUSES, RESERVATION_TTL_MS, AFTER_PLAN, LANE_JOBS,
  fullSha, requireCondition, digest, policyDigest, latestAttempt, validateLaneReports, decideRepair,
} from './ci-dev-evidence.mjs';
import { GitHub, publishVerified } from './ci-dev-github.mjs';

const scriptRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const readJson = file => JSON.parse(readFileSync(file, 'utf8'));
const json = value => `${JSON.stringify(value, null, 2)}\n`;

function git(args, cwd) {
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^GIT_/i.test(key)));
  return execFileSync('git', args, { cwd, env, encoding: 'utf8', maxBuffer: 32 * 1024 * 1024 });
}

export function localPolicy(path = scriptRoot) {
  const root = resolve(path);
  const sha = fullSha(git(['rev-parse', 'HEAD'], root).trim(), 'policy SHA');
  requireCondition(git(['status', '--porcelain', '--untracked-files=no'], root).trim() === '', 'trusted policy checkout is modified');
  const entries = git(['ls-tree', '-r', '-z', '--full-tree', sha], root).split('\0').filter(Boolean).map(line => {
    const match = /^(\d+) (\w+) ([a-f0-9]{40})\t(.+)$/s.exec(line);
    requireCondition(match, 'invalid policy tree entry');
    return { mode: match[1], type: match[2], sha: match[3], path: match[4] };
  });
  return { sha, digest: policyDigest(entries) };
}

function outputs(values) {
  if (process.env.GITHUB_OUTPUT) {
    for (const [key, value] of Object.entries(values)) {
      requireCondition(!/[\r\n]/.test(String(value)), 'multiline action output rejected');
      appendFileSync(process.env.GITHUB_OUTPUT, `${key}=${value ?? ''}\n`);
    }
  }
  console.log(json(values));
}

function summary(text) {
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${text}\n`);
}

export function parseArguments(args) {
  const [command, ...rest] = args;
  requireCondition(command && !command.startsWith('--'), 'command required');
  const options = {};
  for (let index = 0; index < rest.length; index += 2) {
    requireCondition(/^--[a-z-]+$/.test(rest[index] ?? '') && rest[index + 1] !== undefined, 'expected --option value');
    const key = rest[index].slice(2);
    requireCondition(!Object.hasOwn(options, key), `duplicate option: ${key}`);
    options[key] = rest[index + 1];
  }
  return { command, options };
}

async function currentPolicy(api, path) {
  const local = localPolicy(path);
  const repository = await api.request('');
  const head = await api.branch(repository.default_branch);
  requireCondition(await api.ancestor(local.sha, head), 'control policy checkout is outside the default-branch history');
  requireCondition(await api.fingerprint(head) === local.digest, 'default-branch control policy changed during this run; retry with current policy');
  return { ...local, defaultBranch: repository.default_branch, defaultHead: head };
}

export async function headCheck(api, sha, expectedSha = '') {
  fullSha(sha);
  if (expectedSha) requireCondition(fullSha(expectedSha) === sha, 'dispatch source changed before admission');
  const head = await api.branch('dev');
  requireCondition(head === sha, `dev moved from ${sha} to ${head}; this validation is superseded`);
  return head;
}

export async function selectBaseline(api, { headSha, sourcePath, policy }) {
  await headCheck(api, headSha);
  requireCondition(git(['rev-parse', 'HEAD'], sourcePath).trim() === headSha, 'source checkout is not the admitted dev SHA');
  const ancestors = git(['rev-list', '--first-parent', '--max-count=1001', headSha], sourcePath).trim().split('\n').slice(1);
  const [parent] = ancestors;
  let recentRuns;
  let proofsTried = 0;
  for (const ancestor of ancestors) {
    // Most merges follow an already verified dev commit. Read history only when
    // the immediate parent has no current proof under this policy.
    const runs = ancestor === parent ? await api.runs(ancestor) : (recentRuns ??= await api.runs());
    const candidates = runs.filter(run => run.head_sha === ancestor);
    let latest;
    try { latest = latestAttempt(candidates); } catch (error) { console.log(`Baseline rejected: ${error.message}`); continue; }
    if (!latest || latest.status !== 'completed' || latest.conclusion !== 'success') continue;
    // A long history under an obsolete policy must not exhaust the API allowance. Bootstrap
    // is a safe fallback when the bounded recent-certificate search has no usable predecessor.
    if (proofsTried++ >= 12) break;
    try {
      const verified = await api.proof(latest.id, policy.digest);
      return { schemaVersion: 1, mode: 'incremental', validationLevel: 'dev-integrated',
        headSha, baseSha: ancestor, baselineRunId: String(latest.id), baselineRunAttempt: verified.run.run_attempt,
        policySha: policy.sha, policyDigest: policy.digest };
    } catch (error) {
      // A missing, expired, superseded or incompatible certificate cannot advance the baseline.
      console.log(`Baseline ${String(latest.id)} rejected: ${error.message}`);
    }
  }
  return { schemaVersion: 1, mode: 'bootstrap', validationLevel: 'dev-integrated', headSha,
    baseSha: null, baselineRunId: null, baselineRunAttempt: null, policySha: policy.sha, policyDigest: policy.digest,
    reason: 'no-compatible-complete-successful-first-parent-ancestor' };
}

export function readLaneReports(directory, runId, attemptOf) {
  requireCondition(existsSync(directory), 'result directory is missing');
  const reports = [];
  for (const artifact of readdirSync(directory)) {
    const artifactPath = join(directory, artifact);
    requireCondition(lstatSync(artifactPath).isDirectory() && !lstatSync(artifactPath).isSymbolicLink(), 'result artifacts must be directories');
    const files = readdirSync(artifactPath);
    requireCondition(files.length === 1 && files[0].endsWith('.json'), 'each lane artifact must contain exactly one JSON report');
    const file = join(artifactPath, files[0]);
    requireCondition(lstatSync(file).isFile() && !lstatSync(file).isSymbolicLink() && lstatSync(file).size <= 2 * 1024 * 1024,
      'invalid lane result file');
    const report = readJson(file);
    requireCondition(artifact === `ci-dev-result-${report.lane}-${runId}-${attemptOf(report.lane)}`, 'lane artifact name does not match the run/attempt');
    requireCondition(files[0] === `${report.lane}.json`, 'lane report filename mismatch');
    const unsigned = { ...report }; delete unsigned.resultHash;
    requireCondition(report.resultHash === digest(unsigned), 'lane result hash mismatch');
    reports.push(report);
  }
  return reports.sort((a, b) => a.lane.localeCompare(b.lane));
}

export async function sealEvidence(api, options) {
  const stage = options.stage;
  requireCondition(stage === 'pre' || stage === 'after', 'seal stage must be pre or after');
  const input = readJson(options.input);
  const plan = readJson(options.plan);
  const { verifyPlan } = await import('./ci-dev-run.mjs');
  verifyPlan(input, plan);
  requireCondition(plan.stage === stage, 'stage does not match the immutable plan');
  const runId = process.env.GITHUB_RUN_ID;
  const runAttempt = Number(process.env.GITHUB_RUN_ATTEMPT);
  requireCondition(/^[1-9][0-9]*$/.test(runId || '') && Number.isSafeInteger(runAttempt) && runAttempt > 0, 'GitHub run identity required');
  const planAttempt = Number(process.env.PLAN_ATTEMPT || runAttempt);
  requireCondition(Number.isSafeInteger(planAttempt) && planAttempt > 0 && planAttempt <= runAttempt, 'invalid plan artifact attempt');
  const run = stage === 'after' ? await api.request(`actions/runs/${runId}`) : null;
  if (stage === 'after') {
    requireCondition(String(run?.id) === runId && run.head_sha === plan.sourceSha && run.head_branch === 'dev' &&
      run.run_attempt === runAttempt, 'API run identity mismatch');
  }
  const jobResults = JSON.parse(process.env.NEEDS_JSON || '{}');
  // Only after-merge evidence is published, so only that stage proves a reused lane from the job history.
  const retry = stage === 'after' && planAttempt < runAttempt ? await api.retryLaneReports(run, plan, planAttempt) : null;
  const reports = retry ? retry.reports : readLaneReports(options.results, runId,
    lane => Number(jobResults[LANE_JOBS[lane]?.id]?.outputs?.attempt || runAttempt));
  const needs = retry ? Object.fromEntries([
    ['plan', AFTER_PLAN], ...Object.values(LANE_JOBS).map(job => [job.id, job.name]),
  ].map(([id, name]) => [id, { result: retry.producers[name].conclusion }]))
    : jobResults;
  validateLaneReports(plan, reports, needs, stage);
  requireCondition(git(['rev-parse', 'HEAD'], options['source-path']).trim() === plan.sourceSha, 'gate source SHA mismatch');
  requireCondition(git(['rev-parse', 'HEAD^{tree}'], options['source-path']).trim() === plan.sourceTreeSha, 'gate source tree mismatch');
  let evidence = { schemaVersion: retry ? 2 : 1, validationLevel: stage === 'after' ? 'dev-integrated' : 'dev-pre-merge',
    repository: api.repository, sourceSha: plan.sourceSha, sourceTreeSha: plan.sourceTreeSha,
    policyDigest: plan.policyDigest, planHash: plan.planHash, runId, runAttempt,
    createdAt: new Date().toISOString(), input, plan, reports, needs };
  if (retry) evidence.producers = retry.producers;
  if (stage === 'after') {
    const policy = await currentPolicy(api, options['policy-path']);
    requireCondition(policy.digest === plan.policyDigest, 'plan does not use the trusted control policy');
    const baseline = readJson(options.baseline || join(dirname(options.input), 'baseline.json'));
    requireCondition(baseline.headSha === plan.sourceSha && baseline.policyDigest === plan.policyDigest && baseline.baseSha === plan.baseSha,
      'plan and baseline identity mismatch');
    requireCondition(baseline.mode === plan.mode, 'baseline mode mismatch');
    if (baseline.mode === 'incremental') {
      const predecessor = await api.proof(baseline.baselineRunId, policy.digest);
      requireCondition(predecessor.run.head_sha === baseline.baseSha && predecessor.run.run_attempt === baseline.baselineRunAttempt,
        'baseline changed while tests were running');
    }
    const headAtSeal = await headCheck(api, plan.sourceSha);
    const sourceWorkflowBlobSha = fullSha(git(['rev-parse', `HEAD:.github/workflows/${AFTER_WORKFLOW}`], options['source-path']).trim());
    // Merged dev workflow definitions are part of the reviewed source trust boundary. Record
    // their exact blob for audit; requiring equality with prerelease would deadlock CI updates.
    evidence = { ...evidence, policySha: policy.sha, sourceWorkflowBlobSha, workflowId: String(run.workflow_id), baseline, headAtSeal };
  }
  evidence.evidenceHash = digest(evidence);
  mkdirSync(dirname(resolve(options.out)), { recursive: true });
  writeFileSync(options.out, json(evidence));
  outputs({ source_sha: plan.sourceSha, plan_hash: plan.planHash, policy_digest: plan.policyDigest,
    required_lanes: plan.requiredLanes.join(','), evidence_path: options.out });
  summary(`### ${stage === 'after' ? 'Post-Merge Gate' : 'Dev Gate'}\n\n- SHA: \`${plan.sourceSha}\`\n- 계획: \`${plan.planHash}\`\n- 필수 검사: ${plan.requiredLanes.join(', ') || '문서 변경: 실행 검사 없음'}\n- 모든 필수 job과 결과 파일을 대조했습니다.`);
  return evidence;
}

function reservationArtifact(headSha, fingerprint) { return `dev-after-repair-${headSha}-${fingerprint.slice(0, 16)}`; }

export async function readReservations(api, headSha, fingerprint) {
  const name = reservationArtifact(headSha, fingerprint);
  const artifacts = await api.pages(`actions/artifacts?name=${encodeURIComponent(name)}`, 'artifacts', 2);
  const reservations = [];
  const workflow = await api.workflow(RECONCILE_WORKFLOW);
  for (const artifact of artifacts.filter(item => item.name === name && !item.expired)) {
    const run = await api.request(`actions/runs/${artifact.workflow_run.id}`);
    if (String(run.workflow_id) !== String(workflow.id) || run.repository?.full_name !== api.repository ||
      !['workflow_run', 'workflow_dispatch', 'schedule'].includes(run.event)) continue;
    try {
      const reservation = await api.artifactJson(run, name, 'repair-reservation.json');
      requireCondition(reservation.schemaVersion === 1 && reservation.repository === api.repository &&
        reservation.headSha === headSha && reservation.policyDigest === fingerprint &&
        String(reservation.runId) === String(run.id) && Number.isSafeInteger(reservation.runAttempt) &&
        reservation.runAttempt > 0 && reservation.runAttempt <= run.run_attempt,
      'invalid dispatch reservation origin');
      requireCondition(Number.isSafeInteger(reservation.createdAt) && Number.isSafeInteger(reservation.expiresAt) &&
        reservation.expiresAt === reservation.createdAt + RESERVATION_TTL_MS, 'invalid reservation TTL');
      const attempt = await api.request(`actions/runs/${run.id}/attempts/${reservation.runAttempt}`);
      requireCondition(String(attempt.workflow_id) === String(workflow.id) && attempt.run_attempt === reservation.runAttempt &&
        attempt.repository?.full_name === api.repository, 'reservation attempt does not belong to the controller workflow');
      reservations.push(reservation);
    } catch (error) {
      // A malformed matching reservation is not silently ignored: that could duplicate admission.
      throw new Error(`Cannot verify dispatch reservation: ${error.message}`);
    }
  }
  return reservations;
}

async function repairPublication(api, runs, policy, devHead) {
  const main = await api.branch('main');
  summary(`### 확인 브랜치 상태\n\n- dev: \`${devHead}\`\n- main: \`${main}\`\n- 확인 대기: ${main === devHead ? '없음' : '있음'}`);
  if (main === devHead) return '';
  const seen = new Set();
  const candidates = [...runs].sort((a, b) => Date.parse(b.run_started_at || b.created_at) - Date.parse(a.run_started_at || a.created_at));
  let candidatesTried = 0;
  for (const run of candidates) {
    if (seen.has(run.head_sha)) continue;
    seen.add(run.head_sha);
    if (run.status !== 'completed' || run.conclusion !== 'success' || run.head_sha === main) continue;
    if (candidatesTried++ >= 20) break;
    if (!(await api.ancestor(main, run.head_sha)) || !(await api.ancestor(run.head_sha, devHead))) continue;
    try { await api.proof(run.id, policy.digest); } catch (error) { console.log(`Publication candidate ${run.id} rejected: ${error.message}`); continue; }
    const admission = await api.confirmDispatch(run.id);
    console.log(`Publisher repair for ${run.id}: ${admission.reason || admission.action}`);
    if (admission.reason === 'publisher-retry-budget-exhausted')
      summary(`main 게시 자동 재시도 한도에 도달했습니다. 검증 run ${run.id}의 Confirm Main 로그를 확인하고 원인을 고친 뒤 게시만 수동 실행하세요.`);
    return String(run.id);
  }
  return '';
}

export async function failedUnderOlderPolicy(api, run, policy) {
  if (run?.conclusion !== 'failure') return false;
  try {
    const baseline = await api.artifactJson(run, `ci-dev-plan-${run.id}-${run.run_attempt}`, 'baseline.json',
      ['baseline.json', 'input.json', 'plan.json']);
    if (baseline.headSha !== run.head_sha || baseline.policyDigest === policy.digest) return false;
    fullSha(baseline.policySha, 'previous policy SHA');
    if (!(await api.ancestor(baseline.policySha, policy.defaultHead))) return false;
    return await api.fingerprint(baseline.policySha) === baseline.policyDigest;
  } catch (error) {
    console.log(`Prior-policy classification unavailable: ${error.message}`);
    return false;
  }
}

export async function reconcile(api, policy, outDirectory) {
  const headSha = await api.branch('dev');
  const runs = await api.runs();
  const current = await api.currentAttempt(headSha);
  // GitHub concurrency admission is not FIFO. Stop a delayed old admission, then the repair
  // reservation ensures the current HEAD receives a replacement without a dispatch storm.
  for (const run of runs.filter(item => ACTIVE_STATUSES.has(item.status) && item.head_sha !== headSha)) {
    try { await api.request(`actions/runs/${run.id}/cancel`, { method: 'POST' }); }
    catch (error) { if (error.status !== 409) throw error; }
  }
  let verified = false;
  if (current?.status === 'completed' && current.conclusion === 'success') {
    try { await api.proof(current.id, policy.digest); verified = true; }
    catch (error) { console.log(`Current evidence is not valid: ${error.message}`); }
  }
  const publishRunId = await repairPublication(api, runs, policy, headSha);
  const reservations = await readReservations(api, headSha, policy.digest);
  const nowMs = Date.now();
  const policyChanged = await failedUnderOlderPolicy(api, current, policy);
  const decision = decideRepair({ latest: current, verified, policyChanged, reservations, nowMs, policyDigest: policy.digest, headSha });
  if (decision.action === 'noop') {
    outputs({ action: 'noop', reason: decision.reason, source_sha: headSha, publish_run_id: publishRunId });
    summary(`### dev CI 보정\n\n- HEAD: \`${headSha}\`\n- 결과: ${decision.reason}`);
    return decision;
  }
  requireCondition(await api.branch('dev') === headSha, 'dev changed before repair reservation');
  const runId = process.env.GITHUB_RUN_ID;
  const runAttempt = Number(process.env.GITHUB_RUN_ATTEMPT);
  requireCondition(/^[1-9][0-9]*$/.test(runId || '') && Number.isSafeInteger(runAttempt) && runAttempt > 0, 'controller run identity required');
  const reservation = { schemaVersion: 1, repository: api.repository, headSha, policyDigest: policy.digest,
    policySha: policy.sha, runId, runAttempt, createdAt: nowMs, expiresAt: nowMs + RESERVATION_TTL_MS,
    key: digest([api.repository, AFTER_WORKFLOW, headSha, policy.digest, runId, runAttempt]) };
  mkdirSync(outDirectory, { recursive: true });
  const file = join(outDirectory, 'repair-reservation.json');
  writeFileSync(file, json(reservation));
  outputs({ action: 'dispatch', reason: decision.reason, source_sha: headSha,
    reservation_path: file, reservation_artifact: reservationArtifact(headSha, policy.digest), publish_run_id: publishRunId });
  return { ...decision, reservation };
}

export async function dispatchRepair(api, policy, path) {
  const reservation = readJson(path);
  requireCondition(reservation.repository === api.repository && reservation.policyDigest === policy.digest &&
    reservation.runId === process.env.GITHUB_RUN_ID && reservation.runAttempt === Number(process.env.GITHUB_RUN_ATTEMPT),
  'repair reservation does not belong to this controller attempt');
  requireCondition(reservation.expiresAt > Date.now(), 'repair reservation expired before dispatch');
  const head = await api.branch('dev');
  if (head !== reservation.headSha) return outputs({ action: 'noop', reason: 'head-changed-before-dispatch' });
  const latest = await api.currentAttempt(head);
  if (latest && ACTIVE_STATUSES.has(latest.status)) return outputs({ action: 'noop', reason: 'current-head-already-active' });
  if (latest?.conclusion === 'failure' && !(await failedUnderOlderPolicy(api, latest, policy)))
    return outputs({ action: 'noop', reason: 'current-head-failed-requires-fix-or-manual-rerun' });
  const persisted = await readReservations(api, head, policy.digest);
  requireCondition(persisted.some(item => item.key === reservation.key), 'repair reservation must be uploaded before dispatch');
  const workflow = await api.workflow();
  await api.request(`actions/workflows/${workflow.id}/dispatches`, { method: 'POST', body: {
    ref: 'dev', inputs: { expected_sha: head, repair_key: reservation.key },
  } });
  outputs({ action: 'dispatched', source_sha: head, reservation_key: reservation.key });
}

export function promotionIdentity(branch) {
  const match = /^promote\/prerelease-([a-f0-9]{40})-([a-f0-9]{40})-([a-f0-9]{40})$/.exec(branch);
  requireCondition(match, 'promotion branch must bind complete confirmed, base and candidate SHAs');
  return { sourceSha: match[1], baseSha: match[2], candidateSha: match[3] };
}

export async function verifyCandidate(api, identity) {
  const { sourceSha, baseSha, candidateSha } = identity;
  fullSha(sourceSha); fullSha(baseSha); fullSha(candidateSha);
  const commit = await api.commit(candidateSha);
  const source = candidateSha === sourceSha ? commit : await api.commit(sourceSha);
  if (candidateSha === sourceSha) {
    requireCondition(await api.ancestor(baseSha, sourceSha), 'fast-forward candidate must include the frozen prerelease base');
  } else {
    requireCondition(commit.parents?.length === 2 && commit.parents[0].sha === baseSha && commit.parents[1].sha === sourceSha,
      'candidate must merge exactly the frozen prerelease base and confirmed source');
  }
  requireCondition(commit.tree.sha === source.tree.sha,
    'candidate product tree differs from confirmed source; absorb independent prerelease changes through dev first');
  return commit;
}

export async function verifyPromotion(api, policy, number, expectedHead = '', expectedBase = '') {
  requireCondition(/^[1-9][0-9]*$/.test(String(number)), 'PR number required');
  const pr = await api.request(`pulls/${number}`);
  requireCondition(pr.state === 'open' && pr.base.ref === 'prerelease' && pr.base.repo?.full_name === api.repository &&
    pr.head.repo?.full_name === api.repository, 'prerelease accepts only a frozen same-repository promote/* candidate');
  const identity = promotionIdentity(pr.head.ref);
  requireCondition(pr.head.sha === identity.candidateSha, 'frozen candidate branch was modified');
  requireCondition(pr.base.sha === identity.baseSha, 'prerelease advanced: create a new frozen candidate for the new base');
  if (expectedHead) requireCondition(pr.head.sha === fullSha(expectedHead), 'promotion head changed since this CI run started');
  if (expectedBase) requireCondition(pr.base.sha === fullSha(expectedBase), 'prerelease base changed since this CI run started');
  const main = await api.branch('main');
  const dev = await api.branch('dev');
  requireCondition(await api.ancestor(identity.sourceSha, main) && await api.ancestor(identity.sourceSha, dev),
    'confirmed source must remain in main and current dev history');
  const candidate = await verifyCandidate(api, identity);
  const open = await api.pages('pulls?state=open&base=prerelease', null, 3);
  requireCondition(open.filter(item => item.head.repo?.full_name === api.repository && item.head.ref.startsWith('promote/')).length === 1,
    'only one frozen prerelease promotion may be open at a time');
  const run = await api.currentAttempt(identity.sourceSha);
  requireCondition(run, 'promotion source has no after-merge evidence');
  const proof = await api.proof(run.id, policy.digest);
  return { ...identity, candidateTreeSha: candidate.tree.sha, sourceTreeSha: proof.evidence.sourceTreeSha,
    runId: String(run.id), runAttempt: run.run_attempt, policyDigest: policy.digest, prUrl: pr.html_url };
}

async function createExactRef(api, branch, sha) {
  try { await api.request('git/refs', { method: 'POST', body: { ref: `refs/heads/${branch}`, sha } }); }
  catch (error) {
    if (error.status !== 422) throw error;
    requireCondition(await api.branch(branch) === sha, 'existing generated branch points to a different commit');
  }
}

export async function promote(api, policy, requestedSha) {
  const main = await api.branch('main');
  const sourceSha = requestedSha ? fullSha(requestedSha) : main;
  const dev = await api.branch('dev');
  requireCondition(await api.ancestor(sourceSha, main) && await api.ancestor(sourceSha, dev), 'source is not a confirmed dev commit');
  const run = await api.currentAttempt(sourceSha);
  requireCondition(run, 'main bootstrap has not yet received valid after-merge evidence');
  const proof = await api.proof(run.id, policy.digest);
  const baseSha = await api.branch('prerelease');
  if (await api.ancestor(sourceSha, baseSha)) return { action: 'already-in-prerelease', sourceSha, candidateSha: sourceSha };
  const open = await api.pages('pulls?state=open&base=prerelease', null, 3);
  const existing = open.find(pr => pr.head.repo?.full_name === api.repository && pr.head.ref.startsWith('promote/'));
  if (existing) return { action: 'existing-frozen-candidate', candidateSha: existing.head.sha, prUrl: existing.html_url };
  let candidateSha = sourceSha;
  let builder;
  if (!(await api.ancestor(baseSha, sourceSha))) {
    builder = `candidate-build/prerelease-${sourceSha}-${baseSha}`;
    let buildHead;
    try { buildHead = await api.branch(builder); }
    catch (error) { if (error.status !== 404) throw error; }
    if (!buildHead) { await createExactRef(api, builder, baseSha); buildHead = baseSha; }
    if (buildHead === baseSha) {
      const merged = await api.request('merges', { method: 'POST', body: {
        base: builder, head: sourceSha, commit_message: `Freeze prerelease candidate from ${sourceSha} on ${baseSha}`,
      } });
      requireCondition(merged?.sha, 'candidate merge produced no new commit');
      candidateSha = fullSha(merged.sha);
    } else candidateSha = buildHead;
  }
  const identity = { sourceSha, baseSha, candidateSha };
  const candidate = await verifyCandidate(api, identity);
  requireCondition(await api.branch('prerelease') === baseSha, 'prerelease changed while the candidate was being frozen');
  const branch = `promote/prerelease-${sourceSha}-${baseSha}-${candidateSha}`;
  await createExactRef(api, branch, candidateSha);
  if (builder && await api.branch(builder) === candidateSha) {
    await api.request(`git/refs/heads/${encodeURIComponent(builder)}`, { method: 'DELETE' });
  }
  const body = [
    '## 고정 승격 후보', '',
    `- 확인된 dev SHA P: \`${sourceSha}\``,
    `- 생성 시 prerelease B: \`${baseSha}\``,
    `- 전체 검증 후보 C: \`${candidateSha}\``,
    `- 후보 tree: \`${candidate.tree.sha}\``,
    `- 확인된 소스 tree: \`${proof.evidence.sourceTreeSha}\``,
    `- after-merge 검증: ${run.html_url} (attempt ${run.run_attempt})`,
    `- 정책 digest: \`${policy.digest}\``, '',
    '여러 작은 dev PR을 한 번에 전체 플랫폼 CI로 검증하는 승격 PR입니다. 후보 C는 현재 prerelease B와 확인된 main P를 한 번 결합한 고정 커밋입니다.',
    'main이 전진해도 이 후보는 자동 갱신하지 않습니다. main 자체는 계속 after-merge가 검증한 dev SHA를 그대로 가리킵니다.',
    '현재 prerelease base에 대한 전체 CI Gate를 확인한 뒤 일반 merge commit으로 통합합니다. 후보의 수정은 dev에서 검증한 뒤 새 승격 PR로 만듭니다.',
    'GitHub가 GITHUB_TOKEN으로 생성한 PR 실행 승인을 요구하면 이 PR의 Actions 실행을 승인해야 합니다.',
  ].join('\n');
  const pr = await api.request('pulls', { method: 'POST', body: {
    title: `승격: 확인된 dev ${sourceSha.slice(0, 12)}`, head: branch, base: 'prerelease', body, draft: false,
  } });
  return { action: 'created-frozen-candidate', ...identity, candidateTreeSha: candidate.tree.sha, prUrl: pr.html_url, branch };
}

export async function main(args = process.argv.slice(2)) {
  const { command, options } = parseArguments(args);
  const api = new GitHub(options.repo || process.env.GITHUB_REPOSITORY || '');
  if (command === 'head-check') {
    const head = await headCheck(api, options.sha, options['expected-sha']);
    return outputs({ source_sha: head });
  }
  if (command === 'seal') return sealEvidence(api, options);
  const policy = await currentPolicy(api, options['policy-path'] || scriptRoot);
  if (command === 'baseline') {
    const head = fullSha(options.head);
    const source = resolve(options['source-path']);
    const out = resolve(options['out-dir']);
    const baseline = await selectBaseline(api, { headSha: head, sourcePath: source, policy });
    mkdirSync(out, { recursive: true });
    writeFileSync(join(out, 'baseline.json'), json(baseline));
    return outputs({ source_sha: head, source_tree_sha: git(['rev-parse', `${head}^{tree}`], source).trim(),
      base_sha: baseline.baseSha || head, bootstrap: baseline.mode === 'bootstrap',
      policy_sha: policy.sha, policy_digest: policy.digest, baseline_run_id: baseline.baselineRunId || '' });
  }
  if (command === 'publish') {
    const result = await publishVerified(api, options['run-id'], policy.digest);
    outputs(result); summary(`### main 확인 게시\n\n- 결과: ${result.action}\n- 검증 SHA: \`${result.sourceSha}\`\n- 현재 main: \`${result.mainSha}\``);
    return result;
  }
  if (command === 'reconcile') return reconcile(api, policy, resolve(options['out-dir'] || 'ci-state'));
  if (command === 'dispatch-repair') return dispatchRepair(api, policy, options.reservation);
  if (command === 'verify-promotion') {
    const result = await verifyPromotion(api, policy, options.pr, options['head-sha'], options['base-sha']); outputs(result); return result;
  }
  if (command === 'promote') {
    const result = await promote(api, policy, options.sha); outputs(result);
    summary(`### prerelease 승격 후보\n\n- 결과: ${result.action}\n- SHA: \`${result.candidateSha}\`${result.prUrl ? `\n- PR: ${result.prUrl}` : ''}`);
    return result;
  }
  throw new Error(`Unknown CI control command: ${command}`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch(error => { console.error(`CI control failed: ${error.message}`); process.exitCode = 1; });
}
