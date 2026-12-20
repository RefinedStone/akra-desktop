import { createHash } from 'node:crypto';

export const AFTER_WORKFLOW = 'dev-after-merge.yml';
export const PUBLISH_WORKFLOW = 'main-confirm.yml';
export const RECONCILE_WORKFLOW = 'dev-ci-reconcile.yml';
export const AFTER_PLAN = 'Dev After-Merge Plan';
export const AFTER_GATE = 'Post-Merge Gate';
export const EVIDENCE_AGE_MS = 7 * 24 * 60 * 60 * 1000;
export const RESERVATION_TTL_MS = 3 * 60 * 1000;
export const REPAIR_BUDGET = 2;
export const LANE_JOBS = Object.freeze({
  rust: { id: 'rust', name: 'Dev Rust' },
  node: { id: 'node', name: 'Dev Node' },
  'rust-windows': { id: 'platform_windows', name: 'Dev Windows' },
  'rust-macos': { id: 'platform_macos', name: 'Dev macOS' },
});
export const ACTIVE_STATUSES = new Set(['queued', 'in_progress', 'waiting', 'pending', 'requested']);

export function requireCondition(condition, message) {
  if (!condition) throw new Error(message);
}

export function fullSha(value, label = 'SHA') {
  requireCondition(typeof value === 'string' && /^[a-f0-9]{40}$/.test(value), `${label}: full lowercase SHA required`);
  return value;
}

export function stable(value) {
  if (Array.isArray(value)) return value.map(stable);
  if (value && typeof value === 'object') return Object.fromEntries(Object.keys(value).sort().map(key => [key, stable(value[key])]));
  return value;
}

export function digest(value) {
  return createHash('sha256').update(JSON.stringify(stable(value))).digest('hex');
}

export function isPolicyPath(path) {
  return path.startsWith('scripts/') || path.startsWith('.github/workflows/') || path === 'rust-toolchain.toml';
}

export function policyDigest(entries) {
  const selected = entries.filter(entry => entry.type === 'blob' && isPolicyPath(entry.path))
    .map(({ path, mode, type, sha }) => ({ path, mode, type, sha })).sort((a, b) => a.path.localeCompare(b.path, 'en'));
  for (const required of ['scripts/ci-dev-control.mjs', 'scripts/ci-dev-evidence.mjs',
    'scripts/ci-dev-plan.mjs', 'scripts/ci-dev-run.mjs', 'scripts/ci-dev-policy.json', `.github/workflows/${AFTER_WORKFLOW}`]) {
    requireCondition(selected.some(entry => entry.path === required), `missing trusted policy input: ${required}`);
  }
  return digest(selected);
}

export function inAfterScope(run, repository, workflowId) {
  return String(run.workflow_id) === String(workflowId) && run.head_branch === 'dev' &&
    ['push', 'workflow_dispatch'].includes(run.event) && run.path === `.github/workflows/${AFTER_WORKFLOW}` &&
    run.repository?.full_name === repository && run.head_repository?.full_name === repository;
}

export function latestAttempt(runs) {
  if (runs.length === 0) return null;
  // A rerun of an older run can be the newest authority. Never sort only by run ID.
  const sorted = [...runs].sort((a, b) => Date.parse(b.run_started_at || b.created_at) - Date.parse(a.run_started_at || a.created_at));
  for (const run of sorted) requireCondition(Number.isFinite(Date.parse(run.run_started_at || run.created_at)), 'invalid run generation time');
  if (sorted.length > 1) {
    const first = sorted[0];
    const second = sorted[1];
    requireCondition((first.run_started_at || first.created_at) !== (second.run_started_at || second.created_at) ||
      (String(first.id) === String(second.id) && first.run_attempt === second.run_attempt), 'ambiguous latest attempt generation');
  }
  return sorted[0];
}

export function validateLaneReports(plan, reports, needs, stage) {
  requireCondition(Array.isArray(plan.requiredLanes), 'plan.requiredLanes must be an array');
  requireCondition(new Set(plan.requiredLanes).size === plan.requiredLanes.length, 'duplicate required lane');
  requireCondition(Array.isArray(reports), 'lane reports must be an array');
  requireCondition(reports.length === plan.requiredLanes.length, 'missing or unexpected lane report');
  requireCondition(needs?.plan?.result === 'success', 'plan job must succeed');
  for (const [lane, job] of Object.entries(LANE_JOBS)) {
    const required = plan.requiredLanes.includes(lane);
    const expected = required ? 'success' : 'skipped';
    if (stage === 'pre' && lane.startsWith('rust-')) {
      requireCondition(!required, `pre-merge cannot require ${lane}`);
      continue;
    }
    requireCondition(needs?.[job.id]?.result === expected, `${job.id}: expected ${expected}, got ${needs?.[job.id]?.result}`);
  }
  for (const lane of plan.requiredLanes) {
    requireCondition(Object.hasOwn(LANE_JOBS, lane), `unknown required lane: ${lane}`);
    const matches = reports.filter(report => report.lane === lane);
    requireCondition(matches.length === 1, `expected one report for ${lane}`);
    const report = matches[0];
    for (const field of ['sourceSha', 'sourceTreeSha', 'policyDigest', 'planHash']) {
      requireCondition(report[field] === plan[field], `${lane}: ${field} mismatch`);
    }
    requireCondition(report.status === 'success' && report.conclusion === 'success', `${lane}: failed/incomplete report`);
    const unsigned = { ...report }; delete unsigned.resultHash;
    requireCondition(report.resultHash === digest(unsigned), `${lane}: report hash mismatch`);
    requireCondition(Array.isArray(report.commands) && report.commands.length > 0 &&
      report.commands.every(command => command.conclusion === 'success'), `${lane}: incomplete commands`);
    requireCondition(Number.isSafeInteger(report.tests?.selected) && report.tests.selected > 0, `${lane}: no selected checks/tests`);
    requireCondition(Number.isSafeInteger(report.tests?.executed) && report.tests.executed === report.tests.selected,
      `${lane}: selected/executed checks differ`);
    requireCondition(report.tests.unit === (lane === 'node' ? 'validation-commands' : 'test-cases'), `${lane}: invalid count unit`);
  }
  return true;
}

// A partial rerun inherits GitHub job outputs from the original plan. Select the
// latest execution of each named job before looking at its conclusion.
export function afterRetryProducers(plan, run, jobs) {
  const expected = [[AFTER_PLAN, 'success'], ...Object.entries(LANE_JOBS).map(([lane, job]) =>
    [job.name, plan.requiredLanes.includes(lane) ? 'success' : 'skipped'])];
  const producers = Object.fromEntries(expected.map(([name, conclusion]) => {
    const executions = jobs.filter(job => job.name === name);
    requireCondition(executions.length > 0 && executions.every(job =>
      String(job.run_id) === String(run.id) && job.head_sha === run.head_sha &&
      Number.isSafeInteger(job.id) && job.id > 0 &&
      Number.isSafeInteger(job.run_attempt) && job.run_attempt > 0 && job.run_attempt <= run.run_attempt),
    `invalid GitHub job history: ${name}`);
    const attempt = Math.max(...executions.map(job => job.run_attempt));
    const latest = executions.filter(job => job.run_attempt === attempt);
    requireCondition(latest.length === 1 && latest[0].status === 'completed' && latest[0].conclusion === conclusion,
      `latest GitHub job must be ${conclusion} exactly once: ${name}`);
    return [name, { id: latest[0].id, attempt, conclusion }];
  }));
  const planAttempt = producers[AFTER_PLAN].attempt;
  requireCondition(planAttempt < run.run_attempt, 'partial rerun must reuse a prior plan');
  requireCondition(Object.values(producers).every(job => job.attempt >= planAttempt), 'lane predates the selected plan');
  return producers;
}

export function validateEvidenceShape(evidence, run, jobs, expected, nowMs = Date.now()) {
  requireCondition([1, 2].includes(evidence?.schemaVersion) && evidence.validationLevel === 'dev-integrated', 'unsupported evidence schema/level');
  const partialRerun = evidence.schemaVersion === 2;
  requireCondition(evidence.repository === expected.repository, 'evidence repository mismatch');
  requireCondition(String(evidence.runId) === String(run.id) && evidence.runAttempt === run.run_attempt, 'evidence attempt mismatch');
  requireCondition(String(evidence.workflowId) === String(run.workflow_id), 'evidence workflow mismatch');
  requireCondition(run.status === 'completed' && run.conclusion === 'success', 'after-merge run is not completely successful');
  fullSha(evidence.sourceSha, 'sourceSha');
  requireCondition(evidence.sourceSha === run.head_sha && evidence.sourceTreeSha === expected.sourceTreeSha, 'evidence source/tree mismatch');
  fullSha(evidence.sourceWorkflowBlobSha, 'sourceWorkflowBlobSha');
  requireCondition(evidence.sourceWorkflowBlobSha === expected.sourceWorkflowBlobSha, 'source workflow definition mismatch');
  requireCondition(evidence.policyDigest === expected.policyDigest, 'evidence policy has changed');
  requireCondition(evidence.headAtSeal === evidence.sourceSha, 'evidence was not sealed for the then-current dev head');
  fullSha(evidence.policySha, 'policySha');
  for (const field of ['sourceSha', 'sourceTreeSha', 'policyDigest']) requireCondition(evidence.plan?.[field] === evidence[field], `plan ${field} mismatch`);
  requireCondition(evidence.planHash === evidence.plan.planHash, 'plan hash mismatch');
  validateLaneReports(evidence.plan, evidence.reports, evidence.needs, 'after');
  const expectedNames = partialRerun ? [AFTER_GATE] : [
    AFTER_PLAN, AFTER_GATE, ...evidence.plan.requiredLanes.map(lane => LANE_JOBS[lane].name),
  ];
  const currentJobs = partialRerun ? jobs.filter(job => job.run_attempt === run.run_attempt) : jobs;
  for (const name of expectedNames) {
    const matches = currentJobs.filter(job => job.name === name);
    requireCondition(matches.length === 1 && matches[0].status === 'completed' && matches[0].conclusion === 'success',
      `required GitHub job must succeed exactly once: ${name}`);
    requireCondition(matches[0].head_sha === evidence.sourceSha && matches[0].run_attempt === run.run_attempt &&
      (!partialRerun || String(matches[0].run_id) === String(run.id)),
      `required GitHub job has wrong source/attempt: ${name}`);
  }
  if (partialRerun) {
    const producers = afterRetryProducers(evidence.plan, run, jobs);
    requireCondition(evidence.producers && digest(evidence.producers) === digest(producers), 'retry job origin mismatch');
  } else {
    for (const [lane, job] of Object.entries(LANE_JOBS)) {
      if (evidence.plan.requiredLanes.includes(lane)) continue;
      const matches = jobs.filter(item => item.name === job.name);
      requireCondition(matches.length === 1 && matches[0].conclusion === 'skipped', `unexpected non-skipped lane: ${lane}`);
    }
  }
  const gate = currentJobs.find(job => job.name === AFTER_GATE);
  const finished = Date.parse(gate.completed_at);
  requireCondition(Number.isFinite(finished) && finished <= nowMs + 60_000 && nowMs - finished <= EVIDENCE_AGE_MS, 'evidence expired or has invalid finish time');
  requireCondition(evidence.baseline?.headSha === evidence.sourceSha && evidence.baseline.policyDigest === evidence.policyDigest,
    'baseline identity mismatch');
  if (evidence.baseline.mode === 'bootstrap') {
    requireCondition(evidence.baseline.baseSha === null && evidence.baseline.baselineRunId === null && evidence.plan.mode === 'bootstrap',
      'bootstrap must cover the complete after-merge tier');
    requireCondition(evidence.plan.baseSha === null, 'bootstrap plan cannot claim an incremental base');
  } else {
    requireCondition(evidence.baseline.mode === 'incremental', 'unknown baseline mode');
    fullSha(evidence.baseline.baseSha, 'baseline SHA');
    requireCondition(evidence.baseline.baseSha === evidence.plan.baseSha && /^[1-9][0-9]*$/.test(String(evidence.baseline.baselineRunId)), 'invalid cumulative baseline');
    requireCondition(String(evidence.baseline.baselineRunId) !== String(run.id), 'run cannot be its own baseline');
  }
  const unsigned = { ...evidence };
  delete unsigned.evidenceHash;
  requireCondition(evidence.evidenceHash === digest(unsigned), 'evidence hash mismatch');
  return evidence;
}

export function publicationDecision(relation) {
  if (relation === 'identical') return 'already-published';
  if (relation === 'behind') return 'obsolete';
  requireCondition(relation === 'ahead', 'main and verified dev commit have diverged; automatic force update is forbidden');
  return 'advance';
}

export function decideRepair({ latest, verified = false, policyChanged = false, reservations = [], nowMs, policyDigest: currentPolicy, headSha }) {
  if (latest && ACTIVE_STATUSES.has(latest.status)) return { action: 'noop', reason: 'current-head-active' };
  if (verified) return { action: 'noop', reason: 'current-head-verified' };
  // A product/test failure is never retried by an automatic loop. Infrastructure timeouts and
  // missing/cancelled admissions have a separate, finite recovery budget.
  if (latest?.conclusion === 'failure' && !policyChanged) return { action: 'noop', reason: 'current-head-failed-requires-fix-or-manual-rerun' };
  const scoped = reservations.filter(item => item.headSha === headSha && item.policyDigest === currentPolicy);
  if (scoped.some(item => item.expiresAt > nowMs)) return { action: 'noop', reason: 'dispatch-reserved' };
  if (scoped.length >= REPAIR_BUDGET) return { action: 'noop', reason: 'automatic-repair-budget-exhausted' };
  return { action: 'dispatch', reason: policyChanged ? 'previous-policy-requires-fresh-validation' : latest ? 'current-head-cancelled-or-incomplete' : 'current-head-validation-missing' };
}
