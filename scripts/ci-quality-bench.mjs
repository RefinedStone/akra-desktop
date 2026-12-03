#!/usr/bin/env node
// Common measurement and result contract for CI quality candidates (#3094, Epic #3092).
// Timing reuses ci-performance distribution(); this file adds the policy, the tool status model,
// output protection for sensitive scanners, and paired A/B comparison.
import { createHash } from "node:crypto";
import { appendFileSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { execFileSync, spawn } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";
import { distribution } from "./ci-performance.mjs";

export const RUN_SCHEMA = "akra.ci-quality.run/1";
export const COMPARISON_SCHEMA = "akra.ci-quality.comparison/1";
const MODES = ["disabled", "advisory", "enforced"];
const PLACEMENTS = ["fast", "deep", "scheduled", "release", "settings"];
const OUTCOMES = ["success", "failure", "cancelled", "timeout", "skipped", "missing"];
const BINDING = ["sourceSha", "sourceTree", "baseSha", "harnessRevision", "policyDigest",
  "runnerImage", "runnerImageVersion", "architecture", "toolchain"];
const DEFAULT_POLICY = join(dirname(fileURLToPath(import.meta.url)), "ci-quality-policy.json");

/** Rejects a policy that could enable a tool without a pinned version, exit mapping, or approval. */
export function validatePolicy(policy) {
  if (policy?.schemaVersion !== 1) throw new Error("policy schemaVersion must be 1");
  if (!Array.isArray(policy.scenarios) || !policy.scenarios.length) throw new Error("policy needs scenarios");
  const ids = new Set();
  for (const tool of policy.tools ?? []) {
    if (typeof tool.id !== "string" || !/^[a-z][a-z0-9-]*$/.test(tool.id)) throw new Error(`invalid tool id: ${tool.id}`);
    if (ids.has(tool.id)) throw new Error(`duplicate tool id: ${tool.id}`);
    ids.add(tool.id);
    if (!MODES.includes(tool.mode)) throw new Error(`${tool.id}: mode must be one of ${MODES.join("/")}`);
    if (!PLACEMENTS.includes(tool.placement)) throw new Error(`${tool.id}: invalid placement`);
    if (!["public", "sensitive"].includes(tool.output)) throw new Error(`${tool.id}: output must be public or sensitive`);
    if (tool.benchmark !== undefined && typeof tool.benchmark !== "boolean") throw new Error(`${tool.id}: benchmark must be true or false`);
    if (tool.mode === "disabled") continue;
    if (!tool.approval?.by || !tool.approval?.date || !tool.approval?.reference) {
      throw new Error(`${tool.id}: ${tool.mode} needs an approval record (by, date, reference)`);
    }
    // A settings tool (Dependabot) is a checked-in config read by GitHub, not a binary this harness runs.
    if (tool.placement === "settings") {
      if (typeof tool.config !== "string" || !tool.config) throw new Error(`${tool.id}: settings tools need a config path`);
      // Repository-relative only: no absolute path, no drive letter, no ".." segment.
      if (/^([/\\]|[A-Za-z]:)/.test(tool.config) || tool.config.split(/[/\\]/).includes("..")) {
        throw new Error(`${tool.id}: settings config must be a repository-relative path`);
      }
      // Nothing runs or blocks for a settings tool, so "enforced" would approve a check that does not exist.
      if (tool.mode !== "advisory") throw new Error(`${tool.id}: settings tools can only be advisory`);
      if (tool.benchmark !== false) throw new Error(`${tool.id}: settings tools are not benchmarked (benchmark: false)`);
      continue;
    }
    if (typeof tool.version !== "string" || !tool.version) throw new Error(`${tool.id}: enabled tools need a version`);
    if (!/^(sha256:[0-9a-f]{64}|[0-9a-f]{40})$/.test(tool.pin ?? "")) {
      throw new Error(`${tool.id}: enabled tools need a sha256 checksum or full commit SHA pin`);
    }
    if (!Number.isInteger(tool.timeoutSeconds) || tool.timeoutSeconds <= 0) throw new Error(`${tool.id}: invalid timeoutSeconds`);
    const codes = tool.exitCodes;
    if (!Array.isArray(codes?.clean) || !codes.clean.length || !Array.isArray(codes.findings)
      || codes.clean.some((code) => codes.findings.includes(code))) {
      throw new Error(`${tool.id}: enabled tools need disjoint clean/findings exit codes`);
    }
  }
  return policy;
}

const canonical = (value) => Array.isArray(value) ? `[${value.map(canonical).join(",")}]`
  : value && typeof value === "object"
    ? `{${Object.keys(value).sort().map((key) => `${JSON.stringify(key)}:${canonical(value[key])}`).join(",")}}`
    : JSON.stringify(value);
export const policyDigest = (policy) => `sha256:${createHash("sha256").update(canonical(policy)).digest("hex")}`;

/** Maps one tool exit to independent execution / findings / coverage / publish states. */
export function classifyExit(tool, { exitCode, timedOut = false, cancelled = false, spawnError = null }) {
  const base = { coverage: "unverified", publish: "not-attempted" };
  if (cancelled) return { ...base, execution: "cancelled", findings: "unknown", coverage: "unknown" };
  if (timedOut) return { ...base, execution: "timeout", findings: "unknown", coverage: "unknown" };
  if (spawnError) return { ...base, execution: "failed", findings: "unknown", coverage: "unknown" };
  if (tool.exitCodes.clean.includes(exitCode)) return { ...base, execution: "completed", findings: "none" };
  if (tool.exitCodes.findings.includes(exitCode)) return { ...base, execution: "completed", findings: "present" };
  // An unmapped exit is a tool failure, never a clean result.
  return { ...base, execution: "failed", findings: "unknown", coverage: "unknown" };
}

/** Waits until every stream has closed. Returns false (and destroys them) if that takes longer than <ms>. */
export function drainStreams(streams, ms) {
  const open = streams.filter((stream) => stream && !stream.closed);
  if (!open.length) return Promise.resolve(true);
  return new Promise((resolve) => {
    let left = open.length;
    const timer = setTimeout(() => { open.forEach((stream) => stream.destroy()); resolve(false); }, ms);
    for (const stream of open) {
      stream.once("close", () => { left -= 1; if (!left) { clearTimeout(timer); resolve(true); } });
    }
  });
}

/**
 * Runs one enabled tool with a timeout. Public output is forwarded; sensitive output is never written
 * anywhere, only counted. A disabled tool is not started. The tool runs in its own process group, so a
 * timeout or cancel stops its children too: SIGTERM first, SIGKILL after the grace period.
 */
export async function runTool(tool, command, args, {
  spawnCommand = spawn, stdout = process.stdout, stderr = process.stderr, signalSource = process, killGraceMs = 5000, cwd, env,
  drainMs = 2000,
} = {}) {
  const startedAt = new Date();
  const common = { schema: RUN_SCHEMA, tool: tool.id, version: tool.version, mode: tool.mode, output: tool.output,
    startedAt: startedAt.toISOString() };
  if (tool.mode === "disabled") {
    return { ...common, execution: "disabled", findings: "unknown", coverage: "unknown", publish: "not-attempted",
      exitCode: null, seconds: 0, outputBytes: 0 };
  }
  const clock = performance.now();
  const group = process.platform !== "win32";
  const child = spawnCommand(command, args, { stdio: ["ignore", "pipe", "pipe"], shell: false, detached: group, cwd, env });
  const signalTool = (signal) => {
    if (!child.pid) return;
    try { if (group) process.kill(-child.pid, signal); else child.kill(signal); } catch { /* already gone */ }
  };
  let outputBytes = 0;
  const sink = (target) => (chunk) => {
    outputBytes += chunk.length;
    if (tool.output === "public") target.write(chunk);
  };
  child.stdout.on("data", sink(stdout));
  child.stderr.on("data", sink(stderr));
  let timedOut = false;
  let cancelled = false;
  let spawnError = null;
  let killTimer;
  const stop = () => {
    signalTool("SIGTERM");
    killTimer ??= setTimeout(() => signalTool("SIGKILL"), killGraceMs);
  };
  const timer = setTimeout(() => { timedOut = true; stop(); }, tool.timeoutSeconds * 1000);
  const cancel = () => { cancelled = true; stop(); };
  signalSource.on("SIGINT", cancel);
  signalSource.on("SIGTERM", cancel);
  // Sensitive tools: an error message may quote output, so only the error code is kept.
  // "exit", not "close": a leftover child that holds the pipes must not extend the measurement.
  const code = await new Promise((resolve) => {
    child.on("exit", (exit) => resolve(exit));
    child.on("error", (error) => {
      spawnError = tool.output === "public" ? error.message : error.code ?? "spawn-error";
      resolve(null);
    });
  });
  const seconds = (performance.now() - clock) / 1000;
  clearTimeout(timer);
  clearTimeout(killTimer);
  // The tool has ended; stop any background child it left, then read the rest of the pipes.
  // Output written just before exit can still be in the pipe, so the streams must drain first.
  signalTool("SIGKILL");
  const drained = await drainStreams([child.stdout, child.stderr], drainMs);
  signalSource.removeListener("SIGINT", cancel);
  signalSource.removeListener("SIGTERM", cancel);
  const classified = classifyExit(tool, { exitCode: code, timedOut, cancelled, spawnError });
  const incomplete = drained ? {} : { execution: "failed", findings: "unknown", coverage: "unknown", error: "output not drained" };
  return { ...common, ...classified, ...incomplete, exitCode: code, spawnError, seconds, outputBytes,
    finishedAt: new Date().toISOString() };
}

/** Workflow files and local action metadata that workflow scanners must cover. Symbolic links are not followed. */
export function inventory(root) {
  const files = [];
  const walk = (directory, match) => {
    if (!existsSync(directory)) return;
    for (const name of readdirSync(directory).sort()) {
      const path = join(directory, name);
      const entry = lstatSync(path);
      if (entry.isSymbolicLink()) continue;
      if (entry.isDirectory()) walk(path, match);
      else if (entry.isFile() && match(name)) files.push(relative(root, path).split("\\").join("/"));
    }
  };
  // A start directory that is (or sits under) a link can point outside the checkout: skip it.
  const realDirectory = (...parts) => parts.every((_, index) => {
    const path = join(root, ...parts.slice(0, index + 1));
    return existsSync(path) && !lstatSync(path).isSymbolicLink() && lstatSync(path).isDirectory();
  });
  if (realDirectory(".github", "workflows")) walk(join(root, ".github", "workflows"), (name) => /\.ya?ml$/.test(name));
  if (realDirectory(".github", "actions")) walk(join(root, ".github", "actions"), (name) => /^action\.ya?ml$/.test(name));
  return files;
}

/** Download, digest check and extraction of one pinned release archive. */
export async function installArchive({ url, pin, binary }, directory, { fetchImpl = fetch, extract = extractTar } = {}) {
  const response = await fetchImpl(url);
  if (!response.ok) throw new Error(`download failed (${response.status}): ${url}`);
  const bytes = Buffer.from(await response.arrayBuffer());
  const digest = `sha256:${createHash("sha256").update(bytes).digest("hex")}`;
  if (digest !== pin) throw new Error(`checksum mismatch for ${url}: expected ${pin}, got ${digest}`);
  mkdirSync(directory, { recursive: true });
  const archive = join(directory, `download-${process.pid}.tar.gz`);
  writeFileSync(archive, bytes);
  try { return extract(archive, directory, binary); } finally { rmSync(archive, { force: true }); }
}

function extractTar(archive, directory, binary) {
  execFileSync("tar", ["-xzf", archive, "-C", directory], { stdio: "pipe" });
  const path = join(directory, binary);
  if (!existsSync(path)) throw new Error(`${binary} is not in the archive`);
  return path;
}

/**
 * Prints tool stderr with a prefix on every line, so no line can start a workflow command.
 * A lone CR also ends a line for the Actions runner, so CR, LF and CRLF all split lines here.
 */
export function prefixLines(text, prefix, write) {
  text.split(/\r\n|\r|\n/).filter(Boolean).forEach((line) => write(`${prefix}${line}`));
}

/** One GitHub warning annotation. Escapes workflow command syntax in properties and message. */
export function workflowWarning({ file, line, column, title, message }) {
  const escape = (text) => String(text).replaceAll("%", "%25").replaceAll("\r", "%0D").replaceAll("\n", "%0A");
  const property = (text) => escape(text).replaceAll(":", "%3A").replaceAll(",", "%2C");
  return `::warning file=${property(file)},line=${line},col=${column},title=${property(title)}::${escape(message)}`;
}

const pairKey = (observation) => JSON.stringify([observation.scenario, observation.cacheCohort, observation.tool ?? null]);

/**
 * Validates that both sides of each pair ran on the same source, harness, policy, and runner.
 * A pair with one side only keeps that side and records the other side as missing.
 */
export function validatePairs(observations, { modes = ["A", "B"] } = {}) {
  const pairs = new Map();
  for (const observation of observations) {
    if (typeof observation.pairId !== "string" || !observation.pairId) throw new Error("each observation needs a pairId");
    if (!["A", "B", "C"].includes(observation.mode)) throw new Error(`${observation.pairId}: mode must be A, B or C`);
    if (observation.cacheCohort !== "cold") throw new Error("warm observations require verified shared cache restoration; only cold is supported");
    if (observation.measurementVersion !== 2) throw new Error("legacy measurement; rerun with candidate wall timing (version 2)");
    if (!OUTCOMES.includes(observation.outcome)) throw new Error(`${observation.pairId}: invalid outcome ${observation.outcome}`);
    for (const field of BINDING) {
      if (typeof observation.binding?.[field] !== "string" || !observation.binding[field]) {
        throw new Error(`${observation.pairId}: missing binding.${field}`);
      }
    }
    pairs.set(observation.pairId, [...(pairs.get(observation.pairId) ?? []), observation]);
  }
  return [...pairs.entries()].map(([pairId, sides]) => {
    if (sides.length === 1 && modes.includes(sides[0].mode)) {
      const [present] = sides;
      const missing = { ...present, mode: modes.find((mode) => mode !== present.mode), outcome: "missing", metrics: {}, evidence: null };
      const [baseline, candidate] = [present, missing].sort((a, b) => a.mode.localeCompare(b.mode));
      return { pairId, baseline, candidate };
    }
    if (sides.length !== 2 || sides[0].mode === sides[1].mode) throw new Error(`${pairId}: a pair needs exactly two different modes`);
    const [baseline, candidate] = [...sides].sort((a, b) => a.mode.localeCompare(b.mode));
    if (pairKey(baseline) !== pairKey(candidate)) throw new Error(`${pairId}: scenario, cache cohort and tool must match`);
    const mismatch = BINDING.find((field) => baseline.binding[field] !== candidate.binding[field]);
    if (mismatch) throw new Error(`${pairId}: binding.${mismatch} differs, so this is not a same-source pair`);
    if (baseline.cacheCohort === "cold"
      && (!baseline.cacheNamespace || !candidate.cacheNamespace || baseline.cacheNamespace === candidate.cacheNamespace)) {
      throw new Error(`${pairId}: cold pairs need a separate new cache namespace for each side`);
    }
    if (!["AB", "BA"].includes(baseline.order) || baseline.order !== candidate.order) {
      throw new Error(`${pairId}: both sides need the same order, AB or BA`);
    }
    return { pairId, baseline, candidate };
  });
}

const finite = (value) => Number.isFinite(value) && value >= 0;

/** Paired comparison. Failed, cancelled, skipped and missing pairs stay in the denominator. */
export function comparePairs(observations, { metrics = ["seconds"], minimumPairs = 5, modes } = {}) {
  const groups = new Map();
  for (const pair of validatePairs(observations, { modes })) {
    const key = JSON.stringify([pairKey(pair.baseline), pair.baseline.mode, pair.candidate.mode]);
    groups.set(key, [...(groups.get(key) ?? []), pair]);
  }
  return {
    schema: COMPARISON_SCHEMA,
    groups: [...groups.values()].map((pairs) => {
      const { scenario, cacheCohort, tool = null, mode: baselineMode } = pairs[0].baseline;
      const outcomes = Object.fromEntries(OUTCOMES.map((outcome) => [outcome, 0]));
      for (const { baseline, candidate } of pairs) {
        outcomes[baseline.outcome] += 1;
        outcomes[candidate.outcome] += 1;
      }
      const complete = pairs.filter(({ baseline, candidate }) => baseline.outcome === "success" && candidate.outcome === "success");
      return {
        scenario, cacheCohort, tool, baselineMode, candidateMode: pairs[0].candidate.mode,
        pairs: pairs.length, completePairs: complete.length, outcomes,
        order: { AB: pairs.filter((pair) => pair.baseline.order === "AB").length,
          BA: pairs.filter((pair) => pair.baseline.order === "BA").length },
        insufficient: complete.length < minimumPairs,
        metrics: Object.fromEntries(metrics.map((metric) => {
          const measured = complete.filter(({ baseline, candidate }) => finite(baseline.metrics?.[metric]) && finite(candidate.metrics?.[metric]));
          const deltas = measured.map(({ baseline, candidate }) => candidate.metrics[metric] - baseline.metrics[metric]);
          const baselineValues = measured.map(({ baseline }) => baseline.metrics[metric]);
          const baselineMedian = distribution(baselineValues).median;
          const deltaMedian = distribution(deltas).median;
          return [metric, {
            missingInCompletePairs: complete.length - measured.length,
            baseline: distribution(baselineValues),
            candidate: distribution(measured.map(({ candidate }) => candidate.metrics[metric])),
            delta: { ...distribution(deltas), raw: deltas },
            // A zero baseline has no meaningful relative change.
            relativeMedian: baselineMedian ? deltaMedian / baselineMedian : null,
            smallSample: measured.length < 10,
          }];
        })),
        evidence: pairs.map(({ pairId, baseline, candidate }) => ({ pairId,
          baseline: baseline.evidence ?? null, candidate: candidate.evidence ?? null })),
      };
    }),
  };
}

/** Budget check on the paired delta p90: max(seconds, ratio x baseline p90). The caller also reads group.insufficient. */
export function evaluateBudget(metricResult, { seconds, ratio = 0 }) {
  if (!metricResult.delta.samples || metricResult.baseline.p90 === null) return "insufficient";
  const limit = Math.max(seconds, ratio * metricResult.baseline.p90);
  return metricResult.delta.p90 <= limit ? "within" : "over";
}

export function markdown(comparison) {
  const lines = ["## CI quality comparison", "",
    "| Scenario | Cache | Tool | Modes | Pairs (complete) | Metric | Δ median | Δ p90 | Δ max | Note |",
    "|---|---|---|---|---:|---|---:|---:|---:|---|"];
  const show = (value) => value === null ? "n/a" : value.toFixed(1);
  for (const group of comparison.groups) {
    for (const [metric, result] of Object.entries(group.metrics)) {
      const notes = [group.insufficient && "insufficient pairs", result.smallSample && "n<10: p90 is near max",
        result.missingInCompletePairs && `${result.missingInCompletePairs} missing`].filter(Boolean).join("; ");
      lines.push(`| ${group.scenario} | ${group.cacheCohort} | ${group.tool ?? "-"} | ${group.baselineMode}/${group.candidateMode} | `
        + `${group.pairs} (${group.completePairs}) | ${metric} | ${show(result.delta.median)} | ${show(result.delta.p90)} | `
        + `${show(result.delta.maximum)} | ${notes} |`);
    }
  }
  lines.push("", "Failed, cancelled, timed-out, skipped and missing pairs are counted, never treated as 0 seconds.", "");
  return lines.join("\n");
}

/** Validates a benchmark dispatch against the trusted policy before any source code runs. */
export function validateDispatch(policy, { pairId, mode, scenario, cacheCohort, order, tool, sourceSha, baseSha }) {
  if (!/^[A-Za-z0-9._-]{1,64}$/.test(pairId ?? "")) throw new Error("pair id must be 1-64 characters of [A-Za-z0-9._-]");
  if (!["A", "B"].includes(mode)) throw new Error("dispatch mode must be A or B");
  if (!policy.scenarios.includes(scenario)) throw new Error(`unknown scenario: ${scenario}`);
  if (cacheCohort !== "cold") throw new Error("warm observations require verified shared cache restoration; only cold is supported");
  if (!["AB", "BA"].includes(order)) throw new Error("order must be AB or BA");
  for (const [name, sha] of [["source", sourceSha], ["base", baseSha]]) {
    if (!/^[0-9a-f]{40}$/.test(sha ?? "")) throw new Error(`${name} SHA must be a full 40-character commit SHA`);
  }
  const candidate = (policy.tools ?? []).find((entry) => entry.id === tool);
  if (tool && !candidate) throw new Error(`unknown tool: ${tool}`);
  if (mode === "B" && (!candidate || candidate.mode === "disabled")) throw new Error("mode B needs a tool that the trusted policy enables");
  // A tool that runs only in its own workflow (no candidate step in the benchmark job) is measured from its
  // workflow runs instead. Refuse B here, so the pair does not end as a missing observation.
  if (mode === "B" && candidate.benchmark === false) throw new Error(`${tool} has no candidate step in the benchmark workflow`);
  return candidate ?? null;
}

const outcomeOf = (mode, records) => {
  if (mode === "B" && !records.length) return "missing";
  const executions = records.map((record) => record.execution);
  if (executions.includes("timeout")) return "timeout";
  if (executions.includes("cancelled")) return "cancelled";
  if (executions.some((execution) => !["completed", "disabled"].includes(execution))) return "failure";
  // A completed run without full coverage (for example no ShellCheck) is not a comparable success.
  if (records.some((record) => ["partial", "unknown"].includes(record.coverage))) return "failure";
  return "success";
};

/**
 * Builds one observation from the run records of this job, bound to the exact source and harness.
 * Only records of the requested tool under the current policy count. Mode B without such a record is missing.
 */
export function observe(policy, request, { records, sourceTree, environment = process.env }) {
  validateDispatch(policy, request);
  const digest = policyDigest(policy);
  const own = records.filter((record) => record.tool === request.tool && record.policyDigest === digest);
  // Bracket every candidate-only step; do not double-count wrapper totals.
  const start = environment.BENCH_CANDIDATE_START_MS;
  const end = environment.BENCH_CANDIDATE_END_MS;
  const scanSeconds = own.reduce((sum, record) => sum + record.seconds, 0);
  const timed = /^\d+$/.test(start ?? "") && /^\d+$/.test(end ?? "")
    && Number.isSafeInteger(Number(start)) && Number.isSafeInteger(Number(end))
    && Number(start) > 0 && Number(end) >= Number(start);
  const wallSeconds = request.mode === "A" ? 0 : timed ? (Number(end) - Number(start)) / 1000 : null;
  const comparableTiming = wallSeconds !== null && own.every((record) => finite(record.seconds)) && wallSeconds >= scanSeconds;
  let outcome = outcomeOf(request.mode, own);
  if (outcome === "success" && !comparableTiming) outcome = "failure";
  return {
    measurementVersion: 2,
    pairId: request.pairId, mode: request.mode, scenario: request.scenario, cacheCohort: request.cacheCohort,
    order: request.order, tool: request.tool || null, cacheNamespace: request.cacheNamespace || null,
    outcome,
    binding: { sourceSha: request.sourceSha, sourceTree, baseSha: request.baseSha,
      harnessRevision: environment.GITHUB_SHA, policyDigest: digest,
      runnerImage: environment.ImageOS, runnerImageVersion: environment.ImageVersion,
      architecture: environment.RUNNER_ARCH, toolchain: request.toolchain || "none" },
    // Non-scan wall time includes installation, preparation and step overhead.
    metrics: outcome === "missing" || !comparableTiming ? { seconds: null, scanSeconds: null, prepareSeconds: null } : {
      seconds: wallSeconds, scanSeconds, prepareSeconds: wallSeconds - scanSeconds,
    },
    runs: own.map(({ tool, execution, findings, coverage, publish, seconds, totalSeconds, cache }) => ({ tool, execution, findings, coverage,
      publish, seconds, ...(totalSeconds === undefined ? {} : { totalSeconds }), ...(cache === undefined ? {} : { cache }) })),
    evidence: { runId: environment.GITHUB_RUN_ID, attempt: environment.GITHUB_RUN_ATTEMPT,
      ...(request.mode === "B" && timed ? { candidateStartMs: Number(start), candidateEndMs: Number(end) } : {}) },
  };
}

const dispatchRequest = (environment) => ({
  pairId: environment.BENCH_PAIR_ID, mode: environment.BENCH_MODE, scenario: environment.BENCH_SCENARIO,
  cacheCohort: environment.BENCH_CACHE_COHORT, order: environment.BENCH_ORDER, tool: environment.BENCH_TOOL || "",
  sourceSha: environment.BENCH_SOURCE_SHA, baseSha: environment.BENCH_BASE_SHA,
  cacheNamespace: environment.BENCH_CACHE_NAMESPACE, toolchain: environment.BENCH_TOOLCHAIN,
});

function save(path, data) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, typeof data === "string" ? data : JSON.stringify(data, null, 2) + "\n");
}
const loadPolicy = (path = DEFAULT_POLICY) => validatePolicy(JSON.parse(readFileSync(path, "utf8")));

export async function main(args) {
  const [command, ...rest] = args;
  if (command === "validate-policy") {
    const policy = loadPolicy(rest[0]);
    console.log(JSON.stringify({ digest: policyDigest(policy), enabled: policy.tools.filter((tool) => tool.mode !== "disabled").map((tool) => tool.id) }));
  } else if (command === "run") {
    const divider = rest.indexOf("--");
    if (divider !== 1) throw new Error("usage: run <tool-id> -- <command> [args...]");
    const policy = loadPolicy(process.env.AKRA_CI_QUALITY_POLICY);
    const tool = policy.tools.find((candidate) => candidate.id === rest[0]);
    if (!tool) throw new Error(`unknown tool: ${rest[0]}`);
    const record = { ...await runTool(tool, rest[2], rest.slice(3)), policyDigest: policyDigest(policy),
      commit: process.env.GITHUB_SHA, runId: process.env.GITHUB_RUN_ID, attempt: process.env.GITHUB_RUN_ATTEMPT };
    const directory = process.env.AKRA_CI_QUALITY_RESULTS || "artifacts/ci-quality";
    mkdirSync(directory, { recursive: true });
    appendFileSync(join(directory, "runs.jsonl"), JSON.stringify(record) + "\n");
    // Advisory: findings do not fail the step. Tool failure is never hidden.
    process.exitCode = ["completed", "disabled"].includes(record.execution)
      ? (tool.mode === "enforced" && record.findings === "present" ? 1 : 0) : 1;
  } else if (command === "validate-dispatch") {
    validateDispatch(loadPolicy(process.env.AKRA_CI_QUALITY_POLICY), dispatchRequest(process.env));
  } else if (command === "observe") {
    const [sourceDirectory, output] = rest;
    if (!sourceDirectory || !output) throw new Error("usage: observe <source-dir> <observation.json>");
    const policy = loadPolicy(process.env.AKRA_CI_QUALITY_POLICY);
    const request = dispatchRequest(process.env);
    const head = execFileSync("git", ["-C", sourceDirectory, "rev-parse", "HEAD"], { encoding: "utf8" }).trim();
    if (head !== request.sourceSha) throw new Error(`source checkout ${head} is not the requested ${request.sourceSha}`);
    const sourceTree = execFileSync("git", ["-C", sourceDirectory, "rev-parse", "HEAD^{tree}"], { encoding: "utf8" }).trim();
    const runsPath = join(process.env.AKRA_CI_QUALITY_RESULTS || "artifacts/ci-quality", "runs.jsonl");
    // Mode A has no tool run, so no records file. A corrupt file still fails.
    const records = existsSync(runsPath) ? readFileSync(runsPath, "utf8").split(/\r?\n/).filter(Boolean).map(JSON.parse) : [];
    save(output, observe(policy, request, { records, sourceTree }));
  } else if (command === "compare") {
    const [input, output, markdownOutput] = rest;
    if (!input || !output) throw new Error("usage: compare <observations.json> <comparison.json> [summary.md]");
    const policy = loadPolicy(process.env.AKRA_CI_QUALITY_POLICY);
    const observations = JSON.parse(readFileSync(input, "utf8"));
    const metrics = [...new Set(observations.flatMap((observation) => Object.keys(observation.metrics ?? {})))];
    const comparison = comparePairs(observations, { metrics, minimumPairs: policy.experiment.minimumPairs });
    save(output, comparison);
    if (markdownOutput) save(markdownOutput, markdown(comparison));
  } else {
    throw new Error("usage: ci-quality-bench.mjs <validate-policy|validate-dispatch|run|observe|compare>");
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await main(process.argv.slice(2));
}
