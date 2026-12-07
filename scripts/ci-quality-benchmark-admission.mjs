#!/usr/bin/env node
// Read-only admission for the single benchmark job. Observed history is not an atomic cost ledger.
import { appendFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { pathToFileURL } from "node:url";
import {
  BENCHMARK_ADMISSION_SCHEMA, BENCHMARK_REPOSITORY, BENCHMARK_WORKFLOW,
  benchmarkRequest, policyDigest, readTrustedInputs, resolveSelection, validatePolicy,
} from "./ci-quality-bench.mjs";

const DEFAULT_LIMITS = Object.freeze({
  maxRunsPerDay: 20, maxRunnerMinutesPerDay: 120, maxConcurrentRuns: 1,
  maxPages: 10, maxRequests: 200, maxResponseBytes: 2 * 1024 * 1024,
  maxTotalBytes: 16 * 1024 * 1024, requestTimeoutMs: 10_000, totalTimeoutMs: 120_000,
});
const ACTIVE = new Set(["queued", "in_progress", "waiting", "requested", "pending"]);
const TERMINAL = new Set(["success", "failure", "cancelled", "skipped", "timed_out", "action_required", "neutral", "stale", "startup_failure"]);
const CODES = new Set([
  "admission-input-invalid", "admission-limits-invalid", "api-path-invalid", "api-request-limit",
  "api-time-limit", "api-byte-limit", "api-read-failed", "api-access-denied", "api-rate-limited",
  "api-response-invalid", "history-incomplete", "history-duplicate", "history-identity-mismatch",
  "history-time-invalid", "history-drift", "current-attempt-missing", "current-attempt-invalid",
]);
const fail = (code) => { const error = new Error(code); error.code = code; throw error; };
const requireFact = (condition, code) => { if (!condition) fail(code); };
const reasonOf = (error) => CODES.has(error?.code) ? error.code : "api-read-failed";
const positive = (value) => Number.isSafeInteger(value) && value > 0;
const fullSha = (value) => typeof value === "string" && value.length === 40 && /^[0-9a-f]+$/.test(value);
const decimal = (value) => typeof value === "string" && !/[\r\n]/.test(value) && /^[1-9][0-9]*$/.test(value) && positive(Number(value));
const same = (left, right) => policyDigest(left) === policyDigest(right);
function compareText(left, right) {
  if (left < right) return -1;
  if (left > right) return 1;
  return 0;
}

function checkedLimits(values = {}) {
  const limits = { ...DEFAULT_LIMITS };
  for (const key of Object.keys(DEFAULT_LIMITS)) {
    if (values[key] !== undefined) {
      requireFact(positive(values[key]) && values[key] <= DEFAULT_LIMITS[key], "admission-limits-invalid");
      limits[key] = values[key];
    }
  }
  return limits;
}

function timestamp(value, nullable = false) {
  if (nullable && value === null) return null;
  requireFact(typeof value === "string" && /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{3})?Z$/.test(value)
    && Number.isFinite(Date.parse(value)), "history-time-invalid");
  const normalized = new Date(value).toISOString();
  requireFact(normalized === (value.length === 20 ? value.slice(0, -1) + ".000Z" : value), "history-time-invalid");
  return normalized;
}

/** Only this repository's required GET endpoints are reachable. Neither API bodies nor tokens enter errors. */
export function createAdmissionGet({ token, fetchImpl = fetch, limits: values = {}, monotonicNow = () => performance.now() } = {}) {
  const limits = checkedLimits(values);
  const began = monotonicNow();
  let requests = 0, totalBytes = 0;
  return async (path) => {
    const prefix = "/repos/" + BENCHMARK_REPOSITORY.name;
    const route = path.startsWith(prefix) ? path.slice(prefix.length) : null;
    requireFact(route !== null && /^(?:\/actions\/workflows\/(?:quality-benchmark\.yml|[1-9][0-9]*)(?:\/runs)?|\/actions\/runs\/[1-9][0-9]*(?:\/attempts\/[1-9][0-9]*(?:\/jobs)?)?)?(?:\?per_page=100&page=[1-9][0-9]*)?$/.test(route)
      && !/[\r\n]/.test(path), "api-path-invalid");
    requireFact(++requests <= limits.maxRequests, "api-request-limit");
    const remaining = limits.totalTimeoutMs - (monotonicNow() - began);
    requireFact(remaining > 0, "api-time-limit");
    let response;
    try {
      response = await fetchImpl("https://api.github.com" + path, {
        method: "GET", redirect: "error",
        headers: { Accept: "application/vnd.github+json", "X-GitHub-Api-Version": "2026-03-10",
          ...(token ? { Authorization: "Bearer " + token } : {}) },
        signal: AbortSignal.timeout(Math.max(1, Math.min(limits.requestTimeoutMs, Math.floor(remaining)))),
      });
    } catch { fail("api-read-failed"); }
    if (!response.ok) {
      await response.body?.cancel().catch(() => {});
      fail(response.status === 401 || response.status === 403 ? "api-access-denied"
        : response.status === 429 ? "api-rate-limited" : "api-read-failed");
    }
    const declared = response.headers.get("content-length");
    if (declared !== null && (!/^\d+$/.test(declared) || Number(declared) > limits.maxResponseBytes)) {
      await response.body?.cancel().catch(() => {});
      fail("api-byte-limit");
    }
    const chunks = [];
    let bytes = 0;
    try {
      const reader = response.body?.getReader();
      requireFact(reader, "api-response-invalid");
      for (;;) {
        const next = await reader.read();
        if (next.done) break;
        bytes += next.value.byteLength; totalBytes += next.value.byteLength;
        if (bytes > limits.maxResponseBytes || totalBytes > limits.maxTotalBytes) {
          await reader.cancel().catch(() => {});
          fail("api-byte-limit");
        }
        chunks.push(Buffer.from(next.value));
      }
    } catch (error) { fail(reasonOf(error)); }
    try {
      return { data: JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(Buffer.concat(chunks))),
        link: response.headers.get("link") };
    } catch { fail("api-response-invalid"); }
  };
}

function hasNext(link, path, page) {
  if (link === null || link === undefined || link === "") return false;
  requireFact(typeof link === "string" && link.length <= 4096, "history-incomplete");
  const parts = link.split(",");
  let found = false;
  for (const part of parts) {
    const match = /^\s*<([^>]+)>;\s*rel="(next|prev|first|last)"\s*$/.exec(part);
    requireFact(match, "history-incomplete");
    let url;
    try { url = new URL(match[1]); } catch { fail("history-incomplete"); }
    requireFact(url.origin === "https://api.github.com" && !url.username && !url.password && !url.hash
      && url.pathname === path && url.searchParams.get("per_page") === "100"
      && [...url.searchParams.keys()].every((key) => ["per_page", "page"].includes(key)), "history-incomplete");
    if (match[2] === "next") {
      requireFact(!found && url.searchParams.get("page") === String(page + 1), "history-incomplete");
      found = true;
    }
  }
  return found;
}

function runIdentity(value, repositoryId, workflowId) {
  requireFact(value && positive(value.id) && value.repository?.id === repositoryId
    && value.head_repository?.id === repositoryId && value.workflow_id === workflowId
    && fullSha(value.head_sha) && positive(value.run_attempt)
    && value.event === "workflow_dispatch", "history-identity-mismatch");
  requireFact((ACTIVE.has(value.status) && value.conclusion === null)
    || (value.status === "completed" && TERMINAL.has(value.conclusion)), "history-incomplete");
  return {
    runId: String(value.id), attempt: value.run_attempt, headSha: value.head_sha,
    status: value.status, conclusion: value.conclusion,
    createdAt: timestamp(value.created_at), startedAt: timestamp(value.run_started_at, true),
    updatedAt: timestamp(value.updated_at),
  };
}

function jobIdentity(value, run, attempt) {
  requireFact(value && positive(value.id) && String(value.run_id) === run.runId
    && value.run_attempt === attempt && value.head_sha === run.headSha, "history-identity-mismatch");
  requireFact(["queued", "in_progress", "completed", "waiting"].includes(value.status), "history-incomplete");
  requireFact(value.status === "completed" ? TERMINAL.has(value.conclusion) : value.conclusion === null, "history-incomplete");
  return {
    id: value.id, runId: run.runId, attempt, headSha: run.headSha,
    status: value.status, conclusion: value.conclusion,
    startedAt: timestamp(value.started_at, true), completedAt: timestamp(value.completed_at, true),
  };
}

function runFingerprint(run, currentRunId) {
  return run.runId === currentRunId
    ? { runId: run.runId, attempt: run.attempt, headSha: run.headSha, active: ACTIVE.has(run.status) }
    : run;
}

/** Bounded complete inventory, every attempt, then an inventory/current re-read. No remote mutations or retry. */
export async function collectAdmissionSnapshot({
  readGet, repositoryId = BENCHMARK_REPOSITORY.id, repository = BENCHMARK_REPOSITORY.name,
  workflowPath = BENCHMARK_WORKFLOW, currentRunId, currentAttempt, harnessRevision,
}, values = {}) {
  const limits = checkedLimits(values), began = performance.now();
  requireFact(repositoryId === BENCHMARK_REPOSITORY.id && repository === BENCHMARK_REPOSITORY.name
    && workflowPath === BENCHMARK_WORKFLOW && decimal(currentRunId)
    && positive(currentAttempt) && fullSha(harnessRevision) && typeof readGet === "function", "admission-input-invalid");
  let requests = 0;
  const get = async (path) => {
    requireFact(++requests <= limits.maxRequests, "api-request-limit");
    requireFact(performance.now() - began <= limits.totalTimeoutMs, "api-time-limit");
    try {
      const response = await readGet(path);
      requireFact(response && Object.hasOwn(response, "data"), "api-response-invalid");
      return response;
    } catch (error) { fail(reasonOf(error)); }
  };
  const prefix = "/repos/" + repository;
  const repo = (await get(prefix)).data;
  requireFact(repo?.id === repositoryId && repo.full_name === repository, "history-identity-mismatch");
  const workflow = (await get(prefix + "/actions/workflows/quality-benchmark.yml")).data;
  requireFact(positive(workflow?.id) && workflow.path === workflowPath && workflow.state === "active", "history-identity-mismatch");
  const list = async (path, field) => {
    const rows = [], ids = new Set();
    let expected = null;
    for (let page = 1; page <= limits.maxPages; page++) {
      const response = await get(path + "?per_page=100&page=" + page);
      const data = response.data;
      requireFact(data && Number.isSafeInteger(data.total_count) && data.total_count >= 0
        && Array.isArray(data[field]) && data[field].length <= 100, "history-incomplete");
      if (expected === null) expected = data.total_count;
      requireFact(expected === data.total_count, "history-drift");
      for (const row of data[field]) {
        requireFact(positive(row?.id), "history-identity-mismatch");
        requireFact(!ids.has(row.id), "history-duplicate");
        ids.add(row.id); rows.push(row);
      }
      const next = hasNext(response.link, path, page);
      if (!next) {
        requireFact(rows.length === expected, "history-incomplete");
        return rows;
      }
      requireFact(data[field].length > 0 && rows.length < expected, "history-incomplete");
    }
    fail("history-incomplete");
  };
  const inventoryPath = prefix + "/actions/workflows/" + workflow.id + "/runs";
  const inventory = async () => (await list(inventoryPath, "workflow_runs"))
    .map((row) => runIdentity(row, repositoryId, workflow.id))
    .sort((a, b) => Number(a.runId) - Number(b.runId));
  const before = await inventory();
  const current = before.find((row) => row.runId === currentRunId);
  requireFact(current && current.attempt === currentAttempt && current.headSha === harnessRevision
    && ACTIVE.has(current.status), "current-attempt-invalid");
  const attempts = [];
  for (const run of before) {
    requireFact(run.attempt <= limits.maxRequests, "api-request-limit");
    for (let attempt = 1; attempt <= run.attempt; attempt++) {
      const path = prefix + "/actions/runs/" + run.runId + "/attempts/" + attempt;
      const detail = runIdentity((await get(path)).data, repositoryId, workflow.id);
      requireFact(detail.runId === run.runId && detail.attempt === attempt && detail.headSha === run.headSha, "history-identity-mismatch");
      const jobs = (await list(path + "/jobs", "jobs")).map((job) => jobIdentity(job, run, attempt));
      attempts.push({ ...detail, jobsComplete: true, jobs });
    }
  }
  const after = await inventory();
  requireFact(same(before.map((run) => runFingerprint(run, currentRunId)),
    after.map((run) => runFingerprint(run, currentRunId))), "history-drift");
  const currentPath = prefix + "/actions/runs/" + currentRunId + "/attempts/" + currentAttempt;
  const currentAfter = runIdentity((await get(currentPath)).data, repositoryId, workflow.id);
  const self = attempts.find((row) => row.runId === currentRunId && row.attempt === currentAttempt);
  const jobsAfter = (await list(currentPath + "/jobs", "jobs")).map((job) => jobIdentity(job, current, currentAttempt));
  requireFact(self && currentAfter.runId === currentRunId && currentAfter.attempt === currentAttempt
    && currentAfter.headSha === harnessRevision && ACTIVE.has(currentAfter.status)
    && self.jobs.length === 1 && jobsAfter.length === 1 && self.jobs[0].id === jobsAfter[0].id
    && self.jobs[0].status === "in_progress" && jobsAfter[0].status === "in_progress", "current-attempt-invalid");
  return {
    schema: "akra.ci-quality.admission-snapshot/1", complete: true,
    repository: { id: repositoryId, name: repository }, workflow: { id: workflow.id, path: workflowPath },
    current: { runId: currentRunId, attempt: currentAttempt, harnessRevision }, attempts,
  };
}

export function evaluateAdmission(snapshot, { now = new Date().toISOString(), limits: values = {}, currentReservationMinutes = 45 } = {}) {
  const limits = checkedLimits(values);
  requireFact(currentReservationMinutes === 45, "admission-limits-invalid");
  const end = Date.parse(timestamp(now)), start = end - 24 * 60 * 60 * 1000;
  const reasons = new Set();
  requireFact(snapshot?.complete === true && snapshot.schema === "akra.ci-quality.admission-snapshot/1"
    && snapshot.repository?.id === BENCHMARK_REPOSITORY.id && snapshot.repository.name === BENCHMARK_REPOSITORY.name
    && positive(snapshot.workflow?.id) && snapshot.workflow.path === BENCHMARK_WORKFLOW
    && Array.isArray(snapshot.attempts) && decimal(snapshot.current?.runId)
    && positive(snapshot.current?.attempt) && fullSha(snapshot.current?.harnessRevision), "history-incomplete");
  const keys = new Set();
  let selfCount = 0, observedAttempts = 0, chargedMinutes = 0;
  const normalized = [];
  for (const attempt of snapshot.attempts) {
    requireFact(decimal(attempt.runId) && positive(attempt.attempt) && fullSha(attempt.headSha)
      && attempt.jobsComplete === true && Array.isArray(attempt.jobs), "history-identity-mismatch");
    const key = attempt.runId + "/" + attempt.attempt;
    requireFact(!keys.has(key), "history-duplicate"); keys.add(key);
    if (attempt.runId === snapshot.current.runId && attempt.attempt === snapshot.current.attempt) {
      selfCount++;
      requireFact(attempt.headSha === snapshot.current.harnessRevision && ACTIVE.has(attempt.status)
        && attempt.jobs.length === 1 && attempt.jobs[0].status === "in_progress"
        && positive(attempt.jobs[0].id) && attempt.jobs[0].runId === attempt.runId
        && attempt.jobs[0].attempt === attempt.attempt && attempt.jobs[0].headSha === attempt.headSha, "current-attempt-invalid");
      normalized.push({ runId: attempt.runId, attempt: attempt.attempt, headSha: attempt.headSha, currentJobId: attempt.jobs[0].id });
      continue;
    }
    if (ACTIVE.has(attempt.status)) reasons.add("other-attempt-active");
    else requireFact(attempt.status === "completed" && TERMINAL.has(attempt.conclusion), "history-incomplete");
    let overlaps = false;
    let minutes = 0;
    const jobIds = new Set();
    for (const job of attempt.jobs) {
      requireFact(positive(job.id) && !jobIds.has(job.id) && job.runId === attempt.runId
        && job.attempt === attempt.attempt && job.headSha === attempt.headSha, "history-identity-mismatch");
      jobIds.add(job.id);
      if (job.status !== "completed") { reasons.add("other-attempt-active"); continue; }
      const from = Date.parse(timestamp(job.startedAt)), to = Date.parse(timestamp(job.completedAt));
      requireFact(to >= from && to <= end + 60_000 && TERMINAL.has(job.conclusion), "history-time-invalid");
      if (to >= start && from <= end) { overlaps = true; minutes += Math.ceil((to - from) / 60_000); }
    }
    if (attempt.status === "completed" && attempt.jobs.length === 0) {
      // A complete API response can contain no jobs for an attempt stopped before runner allocation.
      // Count the attempt and zero observed job minutes, without claiming its total platform cost is zero.
      requireFact(["cancelled", "skipped", "action_required", "startup_failure"].includes(attempt.conclusion), "history-incomplete");
      const completed = Date.parse(timestamp(attempt.updatedAt));
      requireFact(completed <= end + 60_000, "history-time-invalid");
      overlaps = completed >= start && completed <= end;
    }
    const began = attempt.startedAt === null ? null : Date.parse(timestamp(attempt.startedAt));
    if (began !== null) requireFact(began <= end + 60_000, "history-time-invalid");
    if (overlaps || (began !== null && began >= start && began <= end)) {
      observedAttempts++; chargedMinutes += minutes;
    }
    normalized.push(attempt);
  }
  requireFact(selfCount === 1, "current-attempt-missing");
  const totalAttempts = observedAttempts + 1, reservedMinutes = 45, totalMinutes = chargedMinutes + reservedMinutes;
  if (totalAttempts > limits.maxRunsPerDay) reasons.add("run-cap-exceeded");
  if (totalMinutes > limits.maxRunnerMinutesPerDay) reasons.add("runner-minute-cap-exceeded");
  return {
    status: reasons.size ? "blocked" : "admitted", reasons: [...reasons].sort(compareText),
    window: { start: new Date(start).toISOString(), end: new Date(end).toISOString() },
    usage: { observedAttempts, currentAttemptReservations: 1, totalAttempts, chargedMinutes, reservedMinutes, totalMinutes },
    snapshotDigest: policyDigest({ repository: snapshot.repository, workflow: snapshot.workflow, current: snapshot.current, attempts: normalized, now: new Date(end).toISOString() }),
  };
}

export async function main(args, environment = process.env) {
  const [command, harnessRoot, output] = args;
  if (command !== "admit" || !harnessRoot || !output || args.length !== 3) throw new Error("usage: admit <harness-dir> <admission.json>");
  let identity = null, receipt;
  try {
    const policy = validatePolicy(JSON.parse(readFileSync(environment.AKRA_CI_QUALITY_POLICY, "utf8")));
    const request = benchmarkRequest(environment);
    const selection = resolveSelection(policy, request, readTrustedInputs(harnessRoot));
    requireFact(environment.GITHUB_REPOSITORY === BENCHMARK_REPOSITORY.name
      && Number(environment.GITHUB_REPOSITORY_ID) === BENCHMARK_REPOSITORY.id
      && decimal(environment.GITHUB_RUN_ID) && positive(Number(environment.GITHUB_RUN_ATTEMPT))
      && fullSha(environment.GITHUB_SHA), "admission-input-invalid");
    identity = {
      repository: BENCHMARK_REPOSITORY.name, repositoryId: BENCHMARK_REPOSITORY.id,
      workflowId: null, workflowPath: BENCHMARK_WORKFLOW,
      runId: environment.GITHUB_RUN_ID, attempt: Number(environment.GITHUB_RUN_ATTEMPT),
      harnessRevision: environment.GITHUB_SHA, sourceSha: request.sourceSha,
      policyDigest: policyDigest(policy), candidateSetDigest: selection.candidateSetDigest,
      pairId: request.pairId, mode: request.mode, order: request.order,
    };
    const snapshot = await collectAdmissionSnapshot({
      readGet: createAdmissionGet({ token: environment.GH_TOKEN, limits: policy.experiment }),
      currentRunId: identity.runId, currentAttempt: identity.attempt, harnessRevision: identity.harnessRevision,
    }, policy.experiment);
    identity.workflowId = snapshot.workflow.id;
    receipt = { schema: BENCHMARK_ADMISSION_SCHEMA, identity, ...evaluateAdmission(snapshot, { limits: policy.experiment }) };
  } catch (error) {
    receipt = { schema: BENCHMARK_ADMISSION_SCHEMA, identity, status: "blocked", reasons: [reasonOf(error)],
      window: null, usage: null, snapshotDigest: null };
  }
  mkdirSync(dirname(output), { recursive: true });
  writeFileSync(output, JSON.stringify(receipt, null, 2) + "\n");
  if (environment.GITHUB_OUTPUT) appendFileSync(environment.GITHUB_OUTPUT, "admitted=" + (receipt.status === "admitted") + "\n");
  console.log(JSON.stringify({ status: receipt.status, reasons: receipt.reasons }));
  return receipt;
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main(process.argv.slice(2)).catch(() => { console.error("benchmark admission could not write a complete receipt"); process.exitCode = 1; });
}
