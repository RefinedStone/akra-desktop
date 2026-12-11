import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import {
  AFTER_WORKFLOW, AFTER_PLAN, LANE_JOBS, PUBLISH_WORKFLOW, fullSha, requireCondition, policyDigest,
  inAfterScope, latestAttempt, afterRetryProducers, validateEvidenceShape, publicationDecision,
} from './ci-dev-evidence.mjs';

const MAX_JSON_BYTES = 4 * 1024 * 1024;
const MAIN_REF_READBACK_DELAYS_MS = [500, 1_000, 2_000, 4_000, 8_000];

export class GitHub {
  constructor(repository, { token = process.env.GH_TOKEN || process.env.GITHUB_TOKEN, fetchImpl = fetch } = {}) {
    requireCondition(/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(repository), 'repository must be owner/name');
    requireCondition(token, 'GH_TOKEN or GITHUB_TOKEN is required');
    this.repository = repository;
    this.token = token;
    this.fetch = fetchImpl;
    this.workflowCache = new Map();
    this.commitCache = new Map();
    this.policyCache = new Map();
  }

  async request(path, { method = 'GET', body, raw = false } = {}) {
    const endpoint = path.startsWith('/') ? path : `/repos/${this.repository}${path ? `/${path}` : ''}`;
    const url = `https://api.github.com${endpoint}`;
    const response = await this.fetch(url, {
      method,
      headers: { Accept: 'application/vnd.github+json', Authorization: `Bearer ${this.token}`,
        'X-GitHub-Api-Version': '2022-11-28', 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(60_000),
    });
    if (!response.ok) {
      const detail = (await response.text()).slice(0, 1200);
      const error = new Error(`GitHub ${method} ${endpoint}: HTTP ${response.status}: ${detail}`);
      error.status = response.status;
      throw error;
    }
    if (raw) return response;
    if (response.status === 204) return null;
    const content = await response.text();
    return content ? JSON.parse(content) : null;
  }

  async pages(path, field, maxPages = 10, { allowTruncated = false } = {}) {
    const all = [];
    for (let page = 1; page <= maxPages; page += 1) {
      const response = await this.request(`${path}${path.includes('?') ? '&' : '?'}per_page=100&page=${page}`);
      const items = field ? response[field] : response;
      requireCondition(Array.isArray(items), `invalid GitHub list: ${path}`);
      all.push(...items);
      if (items.length < 100 || (Number.isSafeInteger(response.total_count) && response.total_count <= all.length)) return all;
    }
    // Bounded scans fail closed where completeness matters. Recent-run baseline selection can
    // always fall back to bootstrap instead of inventing a missing predecessor.
    requireCondition(allowTruncated, `GitHub list exceeded the bounded complete scan: ${path}`);
    return all;
  }

  async branch(name) {
    const data = await this.request(`git/ref/heads/${encodeURIComponent(name)}`);
    return fullSha(data.object.sha, `${name} ref`);
  }

  async commit(sha) {
    fullSha(sha);
    if (!this.commitCache.has(sha)) this.commitCache.set(sha, await this.request(`git/commits/${sha}`));
    return this.commitCache.get(sha);
  }

  async compare(base, head) {
    if (base === head) return 'identical';
    return (await this.request(`compare/${fullSha(base)}...${fullSha(head)}`)).status;
  }

  async ancestor(base, head) {
    return ['identical', 'ahead'].includes(await this.compare(base, head));
  }

  async workflow(file = AFTER_WORKFLOW) {
    if (!this.workflowCache.has(file)) this.workflowCache.set(file, await this.request(`actions/workflows/${encodeURIComponent(file)}`));
    return this.workflowCache.get(file);
  }

  async runs(sha) {
    const workflow = await this.workflow();
    const values = await this.pages(`actions/workflows/${workflow.id}/runs?branch=dev${sha ? `&head_sha=${fullSha(sha)}` : ''}`, 'workflow_runs', 10, { allowTruncated: !sha });
    return values.filter(run => inAfterScope(run, this.repository, workflow.id));
  }

  async currentAttempt(sha) { return latestAttempt(await this.runs(sha)); }

  async fingerprint(sha) {
    if (this.policyCache.has(sha)) return this.policyCache.get(sha);
    const commit = await this.commit(sha);
    const tree = await this.request(`git/trees/${commit.tree.sha}?recursive=1`);
    requireCondition(tree.truncated === false, 'trusted policy tree response was truncated');
    const value = policyDigest(tree.tree);
    this.policyCache.set(sha, value);
    return value;
  }

  async artifactJson(run, name, expectedFile, allowedFiles = [expectedFile]) {
    const artifacts = await this.pages(`actions/runs/${run.id}/artifacts`, 'artifacts', 2);
    const matches = artifacts.filter(item => item.name === name && !item.expired);
    requireCondition(matches.length === 1, `expected exactly one live artifact: ${name}`);
    const artifact = matches[0];
    requireCondition(artifact.size_in_bytes > 0 && artifact.size_in_bytes <= MAX_JSON_BYTES, 'artifact archive exceeds allowed size');
    requireCondition(String(artifact.workflow_run?.id) === String(run.id) && artifact.workflow_run?.head_sha === run.head_sha,
      'artifact origin mismatch');
    const response = await this.request(`actions/artifacts/${artifact.id}/zip`, { raw: true });
    const archive = Buffer.from(await response.arrayBuffer());
    requireCondition(archive.length > 0 && archive.length <= MAX_JSON_BYTES, 'downloaded artifact exceeds allowed size');
    const temporary = mkdtempSync(join(tmpdir(), 'akra-ci-evidence-'));
    try {
      const path = join(temporary, 'evidence.zip');
      writeFileSync(path, archive);
      const names = execFileSync('unzip', ['-Z1', path], { encoding: 'utf8', maxBuffer: 64 * 1024 }).trim().split('\n');
      requireCondition(names.includes(expectedFile) && new Set(names).size === names.length &&
        names.length <= allowedFiles.length && names.every(file => allowedFiles.includes(file)),
      'artifact contains missing, duplicate or unexpected JSON files');
      // Read one known entry to stdout. Never extract paths or execute artifact content.
      const json = execFileSync('unzip', ['-p', path, expectedFile], { encoding: 'utf8', maxBuffer: MAX_JSON_BYTES });
      return JSON.parse(json);
    } finally {
      rmSync(temporary, { recursive: true, force: true });
    }
  }

  async retryLaneReports(run, plan, planAttempt) {
    const workflow = await this.workflow();
    requireCondition(inAfterScope(run, this.repository, workflow.id), 'retry is outside the trusted after-merge workflow context');
    const jobs = await this.pages(`actions/runs/${run.id}/jobs?filter=all`, 'jobs');
    const producers = afterRetryProducers(plan, run, jobs);
    requireCondition(producers[AFTER_PLAN].attempt === planAttempt, 'plan artifact attempt does not match the plan job');
    const reports = await Promise.all(plan.requiredLanes.map(async lane => {
      const { attempt } = producers[LANE_JOBS[lane].name];
      const report = await this.artifactJson(run, `ci-dev-result-${lane}-${run.id}-${attempt}`, `${lane}.json`);
      requireCondition(report?.lane === lane, `retry artifact does not match lane: ${lane}`);
      return report;
    }));
    return { reports, producers };
  }

  async proof(runId, expectedPolicyDigest, { assertLatest = true, nowMs = Date.now() } = {}) {
    requireCondition(/^[1-9][0-9]*$/.test(String(runId)), 'run ID must be a positive integer');
    const run = await this.request(`actions/runs/${runId}`);
    const workflow = await this.workflow();
    requireCondition(inAfterScope(run, this.repository, workflow.id), 'run is outside the trusted after-merge workflow context');
    requireCondition(run.status === 'completed' && run.conclusion === 'success', 'run is not a completed success');
    if (assertLatest) {
      const latest = await this.currentAttempt(run.head_sha);
      requireCondition(latest && String(latest.id) === String(run.id) && latest.run_attempt === run.run_attempt,
        'a newer after-merge attempt superseded this success');
    }
    const evidence = await this.artifactJson(run, `dev-after-evidence-${run.id}-${run.run_attempt}`, 'evidence.json');
    const jobsPath = evidence.schemaVersion === 2 ? `actions/runs/${run.id}/jobs?filter=all`
      : `actions/runs/${run.id}/attempts/${run.run_attempt}/jobs`;
    const jobs = await this.pages(jobsPath, 'jobs');
    const source = await this.commit(run.head_sha);
    const definition = await this.request(`contents/.github/workflows/${AFTER_WORKFLOW}?ref=${run.head_sha}`);
    requireCondition(definition.type === 'file', 'source workflow is not a file');
    validateEvidenceShape(evidence, run, jobs, {
      repository: this.repository, sourceTreeSha: source.tree.sha, sourceWorkflowBlobSha: definition.sha,
      policyDigest: expectedPolicyDigest,
    }, nowMs);
    requireCondition(await this.fingerprint(evidence.policySha) === expectedPolicyDigest, 'policy commit does not match the declared fingerprint');
    const { verifyPlan } = await import('./ci-dev-run.mjs');
    verifyPlan(evidence.input, evidence.plan);
    if (evidence.baseline.mode === 'incremental') {
      requireCondition(evidence.baseline.baseSha !== run.head_sha && await this.ancestor(evidence.baseline.baseSha, run.head_sha),
        'incremental baseline is not a strict ancestor');
      // The trusted baseline job already verified its predecessor before planning this run.
      // Recheck the immediate predecessor's GitHub authority here; no artifact boolean stands
      // in for a workflow result, and any rerun failure invalidates a claimed predecessor.
      const previous = await this.request(`actions/runs/${evidence.baseline.baselineRunId}`);
      requireCondition(inAfterScope(previous, this.repository, workflow.id) && previous.head_sha === evidence.baseline.baseSha &&
        previous.status === 'completed' && previous.conclusion === 'success', 'baseline run is no longer a successful authority');
      const latest = await this.currentAttempt(previous.head_sha);
      requireCondition(latest && String(latest.id) === String(previous.id) && latest.run_attempt === previous.run_attempt,
        'baseline success was superseded by another attempt');
    }
    return { run, evidence, jobs };
  }

  async confirmDispatch(runId) {
    requireCondition(/^[1-9][0-9]*$/.test(String(runId)), 'publisher source run ID is invalid');
    const workflow = await this.workflow(PUBLISH_WORKFLOW);
    const statuses = ['queued', 'in_progress', 'waiting', 'pending', 'requested'];
    const active = (await Promise.all(statuses.map(status =>
      this.pages(`actions/workflows/${workflow.id}/runs?status=${status}`, 'workflow_runs', 2)))).flat();
    if (active.length > 0) return { action: 'noop', reason: 'publisher-already-active' };
    const source = await this.request(`actions/runs/${runId}`);
    const date = String(source.created_at).slice(0, 10);
    requireCondition(/^\d{4}-\d{2}-\d{2}$/.test(date), 'invalid source run creation date');
    const recent = await this.pages(`actions/workflows/${workflow.id}/runs?created=${encodeURIComponent(`>=${date}`)}`, 'workflow_runs');
    const title = `Confirm main from after run ${runId}`;
    const attempts = recent.filter(run => run.display_title === title).reduce((sum, run) => sum + (run.run_attempt || 1), 0);
    if (attempts >= 3) return { action: 'noop', reason: 'publisher-retry-budget-exhausted', attempts };
    const repository = await this.request('');
    await this.request(`actions/workflows/${workflow.id}/dispatches`, {
      method: 'POST', body: { ref: repository.default_branch, inputs: { run_id: String(runId) } },
    });
    return { action: 'dispatched', attempts: attempts + 1 };
  }
}

export function pushArguments(expectedMain, confirmedHead) {
  return ['push', '--porcelain', `--force-with-lease=refs/heads/main:${fullSha(expectedMain)}`,
    'origin', `${fullSha(confirmedHead)}:refs/heads/main`];
}

export async function publishRef(api, expectedMain, confirmedHead, { privateKey = process.env.MAIN_PUBLISH_DEPLOY_KEY,
  exec = execFileSync } = {}) {
  fullSha(expectedMain); fullSha(confirmedHead);
  requireCondition(await api.ancestor(expectedMain, confirmedHead), 'publisher refuses a non-fast-forward update');
  requireCondition(typeof privateKey === 'string' && privateKey.includes('PRIVATE KEY'), 'MAIN_PUBLISH_DEPLOY_KEY environment secret is required');
  const temporary = mkdtempSync(join(tmpdir(), 'akra-main-publisher-'));
  const quote = value => `'${value.replaceAll("'", "'\\''")}'`;
  try {
    const keyPath = join(temporary, 'publisher.key');
    const knownHostsPath = join(temporary, 'known_hosts');
    writeFileSync(keyPath, privateKey.endsWith('\n') ? privateKey : `${privateKey}\n`, { mode: 0o600 });
    const meta = await api.request('/meta');
    requireCondition(Array.isArray(meta.ssh_keys) && meta.ssh_keys.length > 0, 'GitHub host keys are unavailable');
    for (const key of meta.ssh_keys) requireCondition(/^(?:ssh-ed25519|ssh-rsa|ecdsa-sha2-nistp256) [A-Za-z0-9+/=]+$/.test(key), 'invalid GitHub host key');
    writeFileSync(knownHostsPath, meta.ssh_keys.map(key => `github.com ${key}`).join('\n') + '\n', { mode: 0o600 });
    const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith('GIT_') &&
      !['GH_TOKEN', 'GITHUB_TOKEN', 'MAIN_PUBLISH_DEPLOY_KEY'].includes(key)));
    env.GIT_CONFIG_NOSYSTEM = '1';
    env.GIT_CONFIG_GLOBAL = process.platform === 'win32' ? 'NUL' : '/dev/null';
    env.GIT_TERMINAL_PROMPT = '0';
    env.GIT_SSH_COMMAND = `ssh -i ${quote(keyPath)} -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=${quote(knownHostsPath)}`;
    const options = { cwd: temporary, env, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], timeout: 120_000, maxBuffer: 2 * 1024 * 1024 };
    exec('git', ['init', '--bare', '.'], options);
    exec('git', ['remote', 'add', 'origin', `git@github.com:${api.repository}.git`], options);
    // Bare, filtered objects only: the privileged publisher never checks out product files.
    exec('git', ['fetch', '--no-tags', '--filter=blob:none', '--depth=1', 'origin', confirmedHead], options);
    // --force-with-lease is used only as CAS. API ancestry verification above and the server's
    // separate non_fast_forward ruleset are both required and remain enforced for the deploy key.
    exec('git', pushArguments(expectedMain, confirmedHead), options);
  } finally {
    rmSync(temporary, { recursive: true, force: true });
  }
}

export async function publishVerified(api, runId, expectedPolicyDigest, options = {}) {
  const proof = await api.proof(runId, expectedPolicyDigest);
  const candidate = proof.run.head_sha;
  const dev = await api.branch('dev');
  requireCondition(await api.ancestor(candidate, dev), 'verified SHA is no longer in dev history');
  const main = await api.branch('main');
  const decision = publicationDecision(await api.compare(main, candidate));
  if (decision !== 'advance') return { action: decision, sourceSha: candidate, mainSha: main };
  const latest = await api.currentAttempt(candidate);
  requireCondition(String(latest?.id) === String(proof.run.id) && latest?.run_attempt === proof.run.run_attempt && latest?.conclusion === 'success',
    'verification changed before publication');
  const repository = await api.request('');
  const defaultHead = await api.branch(repository.default_branch);
  requireCondition(await api.fingerprint(defaultHead) === expectedPolicyDigest, 'control policy changed before publication');
  try {
    await publishRef(api, main, candidate, options);
  } catch (error) {
    // A timeout can happen after GitHub committed the ref update. Read the ref before deciding
    // whether publication failed. Never rerun product tests or force over another writer.
    const observed = await api.branch('main');
    if (observed === candidate || await api.ancestor(candidate, observed)) return { action: 'published-after-uncertain-response', sourceSha: candidate, mainSha: observed };
    throw error;
  }
  // The REST ref can still show the old head after Git acknowledged the push.
  // Retry that read only. Any other head must pass the original ancestry proof.
  const waitForMainVisibility = options.waitForMainVisibility ?? delay;
  let observed = await api.branch('main');
  for (const delayMs of MAIN_REF_READBACK_DELAYS_MS) {
    if (observed !== main) break;
    await waitForMainVisibility(delayMs);
    observed = await api.branch('main');
  }
  requireCondition(observed === candidate || await api.ancestor(candidate, observed), 'main did not reach the verified commit');
  return { action: 'published', sourceSha: candidate, mainSha: observed };
}
