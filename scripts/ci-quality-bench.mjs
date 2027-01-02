#!/usr/bin/env node
// Common measurement and result contract for CI quality candidates (#3094, Epic #3092).
// Timing reuses ci-performance distribution(); this file adds the policy, the tool status model,
// output protection for sensitive scanners, and paired A/B comparison.
import { createHash } from "node:crypto";
import { appendFileSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, posix, relative, win32 } from "node:path";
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
    ? `{${Object.keys(value).sort(compareText).map((key) => `${JSON.stringify(key)}:${canonical(value[key])}`).join(",")}}`
    : JSON.stringify(value);
export const policyDigest = (policy) => `sha256:${createHash("sha256").update(canonical(policy)).digest("hex")}`;


export const BENCHMARK_RUNNER_SCHEMA = "akra.ci-quality.benchmark-runner/1";
export const BENCHMARK_ADMISSION_SCHEMA = "akra.ci-quality.benchmark-admission/1";
export const BENCHMARK_REPOSITORY = Object.freeze({ name: "RefinedStone/akra-desktop", id: 1201646585 });
export const BENCHMARK_WORKFLOW = ".github/workflows/quality-benchmark.yml";
const HEX40 = /^[0-9a-f]{40}$/;
const HEX64 = /^[0-9a-f]{64}$/;
const SHA256 = /^sha256:[0-9a-f]{64}$/;
const exact = (pattern, value) => typeof value === "string" && !/[\r\n]/.test(value) && pattern.test(value);
const same = (left, right) => canonical(left) === canonical(right);
const checked = (condition, reason) => { if (!condition) throw new Error(reason); };
const hashBytes = (bytes) => createHash("sha256").update(bytes).digest("hex");
/** UTF-16 code-unit ordering preserves existing canonical digests across locales. */
export function compareText(left, right) {
  const a = String(left), b = String(right);
  if (a < b) return -1;
  if (a > b) return 1;
  return 0;
}
const LOCKFILES = ["Cargo.lock", "package-lock.json", "desktop/package-lock.json", "npm/package-lock.json"];
const CATALOG = {
  actionlint: { configFiles: [], coverage: "complete" },
  "cargo-deny": { configFiles: ["deny.toml", "rust-toolchain.toml"], coverage: "complete" },
  gitleaks: { configFiles: ["scripts/ci-quality-gitleaks.toml", "scripts/ci-quality-gitleaks-exceptions.json"], coverage: "complete" },
  jscpd: { configFiles: [], coverage: "complete" },
  sbom: { configFiles: [], coverage: "source-inventory" },
  zizmor: { configFiles: [], coverage: "offline" },
};
const fixedPhases = (id) => {
  const install = { phase: "install", program: "node", args: ["$wrapper", "install", "$bin"] };
  const scan = { phase: "scan", program: "node", args: ["$wrapper", "scan", "$bin", "$source"] };
  if (id === "cargo-deny") scan.args.push("--database-revision", "$advisoryRevision");
  if (id === "gitleaks") return [install,
    { phase: "history", program: "git", condition: "if-shallow", args: ["-C", "$source", "fetch", "--quiet", "--unshallow", "origin"] },
    { ...scan, args: [...scan.args, "--base", "$baseSha", "--head", "$sourceSha"] }];
  if (id === "jscpd") return [
    { phase: "history", program: "git", args: ["-C", "$source", "fetch", "--no-tags", "--depth=1", "origin", "$baseSha"] },
    install, { ...scan, args: [...scan.args, "$baseSha"] }];
  if (id === "sbom") scan.args.push("$sbomOutput");
  return [install, scan];
};

export function benchmarkRequest(environment = process.env) {
  return {
    measurementVersion: environment.BENCH_MEASUREMENT_VERSION === "3" ? 3 : 2,
    pairId: environment.BENCH_PAIR_ID, mode: environment.BENCH_MODE, scenario: environment.BENCH_SCENARIO,
    cacheCohort: environment.BENCH_CACHE_COHORT, order: environment.BENCH_ORDER,
    tool: environment.BENCH_TOOL || "", candidateSet: environment.BENCH_CANDIDATE_SET || "",
    sourceSha: environment.BENCH_SOURCE_SHA, baseSha: environment.BENCH_BASE_SHA,
    cacheNamespace: environment.BENCH_CACHE_NAMESPACE, toolchain: environment.BENCH_TOOLCHAIN,
  };
}

function checkBenchmarkRequest(policy, request) {
  checked(exact(/^[A-Za-z0-9._-]{1,64}$/, request.pairId), "invalid benchmark pair id");
  checked(["AB", "BA", "AC", "CA"].includes(request.order)
    && request.order.includes(request.mode) && ["A", "B", "C"].includes(request.mode), "invalid benchmark mode/order");
  checked(policy.scenarios.includes(request.scenario), "unknown benchmark scenario");
  checked(request.cacheCohort === "cold", "warm observations require verified shared cache restoration; only cold is supported");
  checked(exact(HEX40, request.sourceSha) && exact(HEX40, request.baseSha), "benchmark source/base need full commit SHAs");
  checked(!(request.tool && request.candidateSet), "tool and candidate set are mutually exclusive");
}

function trustedFile(path) {
  checked(lstatSync(path).isFile() && !lstatSync(path).isSymbolicLink(), "benchmark input must be a regular file");
  const bytes = readFileSync(path);
  checked(bytes.length <= 4 * 1024 * 1024, "benchmark input exceeds byte limit");
  return bytes;
}

function pinnedRustToolchain(text) {
  for (const line of text.split(/[\r\n\u2028\u2029]/)) {
    const separator = line.indexOf("=");
    if (separator < 0 || line.slice(0, separator).trim() !== "channel") continue;
    const quoted = line.slice(separator + 1).trim();
    if (!quoted.startsWith('"') || !quoted.endsWith('"')) continue;
    const version = quoted.slice(1, -1);
    if (exact(/^[0-9]+\.[0-9]+\.[0-9]+$/, version)) return version;
  }
  return null;
}

export function readTrustedInputs(harnessRoot) {
  const paths = [...new Set([
    ...Object.keys(CATALOG).map((id) => "scripts/ci-quality-" + id + ".mjs"),
    ...Object.values(CATALOG).flatMap((entry) => entry.configFiles),
    "scripts/ci-quality-bench.mjs", "scripts/ci-quality-cli.mjs", "scripts/is-main.mjs",
    "scripts/ci-quality-benchmark-runner.mjs", "scripts/ci-quality-benchmark-admission.mjs",
  ])].sort(compareText);
  const files = paths.map((path) => ({ path, sha256: hashBytes(trustedFile(join(harnessRoot, path))) }));
  const text = trustedFile(join(harnessRoot, "rust-toolchain.toml")).toString("utf8");
  const rustToolchain = pinnedRustToolchain(text);
  checked(rustToolchain, "trusted Rust toolchain is not pinned");
  return { files, rustToolchain };
}

/** Only the fixed wrapper catalog can turn a policy selection into executable phases. */
export function resolveSelection(policy, request, trustedInputs) {
  validatePolicy(policy);
  checkBenchmarkRequest(policy, request);
  const pairKind = request.order.includes("C") ? "set" : "single";
  let ids, id;
  if (pairKind === "set") {
    checked(!request.tool && exact(/^[a-z][a-z0-9-]{0,63}$/, request.candidateSet), "a C pair needs a candidate set");
    id = request.candidateSet;
    ids = policy.experiment?.candidateSets?.[id];
    checked(Array.isArray(ids) && ids.length > 0 && ids.length <= Object.keys(CATALOG).length, "unknown or empty candidate set");
    checked(ids.every((tool) => typeof tool === "string" && Object.hasOwn(CATALOG, tool))
      && new Set(ids).size === ids.length, "candidate set must contain unique supported tools");
  } else {
    checked(!request.candidateSet, "an A/B pair cannot select a candidate set");
    id = request.tool || null;
    const tool = policy.tools.find((entry) => entry.id === id);
    if (request.mode === "A" && (!id || tool?.benchmark === false || tool?.mode === "disabled")) {
      return { kind: "unbound-baseline", id, orderedCandidates: [], candidateSetDigest: null, descriptors: [] };
    }
    checked(id && Object.hasOwn(CATALOG, id), "unknown benchmark tool");
    ids = [id];
  }
  checked(Array.isArray(trustedInputs?.files), "trusted benchmark file hashes are required");
  const byPath = new Map();
  for (const file of trustedInputs.files) {
    checked(typeof file.path === "string" && exact(HEX64, file.sha256) && !byPath.has(file.path), "invalid trusted input hash");
    byPath.set(file.path, file.sha256);
  }
  const descriptors = ids.map((toolId) => {
    const tool = policy.tools.find((entry) => entry.id === toolId);
    checked(tool && tool.mode !== "disabled" && tool.benchmark !== false, "candidate is not enabled for benchmark");
    const wrapper = "scripts/ci-quality-" + toolId + ".mjs";
    checked(byPath.has(wrapper), "candidate wrapper hash is missing");
    const configFiles = CATALOG[toolId].configFiles.map((path) => {
      checked(byPath.has(path), "candidate configuration hash is missing");
      return { path, sha256: byPath.get(path) };
    });
    let externalInputs = { kind: "not-applicable" };
    if (toolId === "cargo-deny") {
      const snapshot = policy.experiment?.cargoDenySnapshot;
      checked(exact(HEX40, snapshot?.advisoryRevision), "cargo-deny benchmark needs a pinned advisory revision");
      checked(snapshot.registryIdentity === null || exact(SHA256, snapshot.registryIdentity), "invalid expected registry identity");
      externalInputs = { kind: "cargo-deny", advisoryRevision: snapshot.advisoryRevision, registryIdentity: snapshot.registryIdentity };
    }
    const descriptor = {
      id: toolId, version: tool.version, pin: tool.pin, dependencies: tool.dependencies ?? [],
      wrapper, wrapperSha256: byPath.get(wrapper), configFiles, phases: fixedPhases(toolId), externalInputs,
      expectedCoverage: CATALOG[toolId].coverage,
    };
    return { ...descriptor, digest: policyDigest(descriptor) };
  });
  return { kind: pairKind, id, orderedCandidates: [...ids], candidateSetDigest: policyDigest(descriptors), descriptors };
}

function checkedRunnerFacts(facts) {
  checked(exact(/^[1-9][0-9]{0,19}$/, facts.runId) && Number.isSafeInteger(facts.attempt) && facts.attempt > 0, "invalid benchmark run identity");
  checked(facts.platform === "linux" && facts.architecture === "x64", "benchmark requires Linux x64");
  for (const key of ["runnerImage", "runnerImageVersion", "nodeVersion"]) {
    checked(typeof facts[key] === "string" && facts[key].length > 0 && facts[key].length <= 128
      && !/[\x00-\x1f\x7f]/.test(facts[key]), "missing or invalid runner fact");
  }
  return facts;
}

export function bindExecutionContext(selection, sourceFacts, harnessFacts, runnerFacts) {
  checkedRunnerFacts(runnerFacts);
  checked(exact(HEX40, sourceFacts.sourceSha) && exact(HEX40, sourceFacts.sourceTree) && exact(HEX40, sourceFacts.baseSha), "invalid source facts");
  checked(exact(HEX40, harnessFacts.harnessRevision) && exact(SHA256, harnessFacts.policyDigest), "invalid harness facts");
  checked(Array.isArray(sourceFacts.lockfiles) && same(sourceFacts.lockfiles.map((file) => file.path), LOCKFILES), "incomplete lockfile scope");
  checked(sourceFacts.lockfiles.every((file) => file.sha256 === null || exact(HEX64, file.sha256)), "invalid lockfile hash");
  const expectedToolchains = selection.orderedCandidates.includes("cargo-deny")
    ? { rust: harnessFacts.trustedInputs.rustToolchain } : {};
  const binding = {
    sourceSha: sourceFacts.sourceSha, sourceTree: sourceFacts.sourceTree, baseSha: sourceFacts.baseSha,
    harnessRevision: harnessFacts.harnessRevision, policyDigest: harnessFacts.policyDigest,
    runnerImage: runnerFacts.runnerImage, runnerImageVersion: runnerFacts.runnerImageVersion,
    architecture: runnerFacts.architecture, platform: runnerFacts.platform, nodeVersion: runnerFacts.nodeVersion,
    toolchain: expectedToolchains.rust ? "node:" + runnerFacts.nodeVersion + ";rust:" + expectedToolchains.rust : "node:" + runnerFacts.nodeVersion,
    lockfilesDigest: policyDigest(sourceFacts.lockfiles),
  };
  const executionContextDigest = policyDigest({
    binding, candidateSetDigest: selection.candidateSetDigest, lockfiles: sourceFacts.lockfiles,
    expectedToolchains, harnessInputs: harnessFacts.trustedInputs.files,
  });
  return {
    selection, binding: { ...binding, executionContextDigest }, lockfiles: sourceFacts.lockfiles,
    expectedToolchains, executionContextDigest,
    identity: {
      runId: runnerFacts.runId, attempt: runnerFacts.attempt, harnessRevision: binding.harnessRevision,
      sourceSha: binding.sourceSha, policyDigest: binding.policyDigest,
      candidateSetDigest: selection.candidateSetDigest, executionContextDigest,
    },
  };
}

/**
 * Use only the supported host's fixed system installation, never PATH or an environment override.
 * Unix requires root-owned, non-group/other-writable directories and the regular Git file.
 * Windows trusts the canonical Program Files installation boundary; this is not ACL attestation.
 * Missing, redirected, non-regular or unsupported installations fail closed without a PATH fallback.
 */
export function fixedSystemGit({
  platform = process.platform, inspectPath = lstatSync, canonicalPath = realpathSync,
} = {}) {
  try {
    if (!["linux", "darwin", "win32"].includes(platform)) throw new Error("unsupported platform");
    const windows = platform === "win32";
    const executable = windows ? "C:/Program Files/Git/cmd/git.exe" : "/usr/bin/git";
    const parents = windows
      ? ["C:/", "C:/Program Files", "C:/Program Files/Git", "C:/Program Files/Git/cmd"]
      : ["/", "/usr", "/usr/bin"];
    const normalize = windows ? (value) => win32.normalize(value).toLowerCase() : (value) => posix.normalize(value);
    for (const path of [...parents, executable]) {
      const metadata = inspectPath(path);
      const rightKind = path === executable ? metadata.isFile() : metadata.isDirectory();
      if (!rightKind || metadata.isSymbolicLink() || normalize(canonicalPath(path)) !== normalize(path)) {
        throw new Error("redirected or invalid installation");
      }
      if (!windows && (metadata.uid !== 0 || (metadata.mode & 0o022) !== 0)) {
        throw new Error("writable system installation");
      }
    }
    return executable;
  } catch {
    throw new Error("system Git is unavailable or untrusted");
  }
}

/** Share the same repository-selection boundary with Git-capable scanner children. */
export function gitEnvironment(environment = process.env) {
  return Object.fromEntries(Object.entries(environment).filter(([key]) => !/^GIT_/i.test(key)));
}

/** Run direct quality-wrapper Git calls through the fixed installation, not PATH. */
export function qualityGit(root, args, environment = process.env) {
  const env = gitEnvironment(environment);
  return execFileSync(fixedSystemGit(), ["-C", root, ...args], {
    env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"],
  });
}

function benchmarkGit(root, args, environment = process.env) {
  const env = gitEnvironment(environment);
  try {
    return execFileSync(fixedSystemGit(), ["-C", root, ...args], {
      env, encoding: "utf8", timeout: 15_000, maxBuffer: 1024 * 1024, stdio: ["ignore", "pipe", "pipe"],
    }).trim();
  } catch { throw new Error("benchmark Git read failed"); }
}

export function collectBenchmarkContext(policy, request, { sourceRoot, harnessRoot, environment = process.env }) {
  const trustedInputs = readTrustedInputs(harnessRoot);
  const selection = resolveSelection(policy, request, trustedInputs);
  const sourceSha = benchmarkGit(sourceRoot, ["rev-parse", "HEAD"], environment);
  checked(sourceSha === request.sourceSha, "source checkout does not match requested SHA");
  checked(benchmarkGit(sourceRoot, ["status", "--porcelain=v1", "--untracked-files=normal"], environment) === "", "source checkout is dirty");
  const harnessRevision = benchmarkGit(harnessRoot, ["rev-parse", "HEAD"], environment);
  checked(harnessRevision === environment.GITHUB_SHA, "harness checkout does not match workflow SHA");
  const lockfiles = LOCKFILES.map((path) => ({
    path, sha256: existsSync(join(sourceRoot, path)) ? hashBytes(trustedFile(join(sourceRoot, path))) : null,
  }));
  const runnerFacts = {
    runId: environment.GITHUB_RUN_ID, attempt: Number(environment.GITHUB_RUN_ATTEMPT),
    platform: process.platform, architecture: process.arch, nodeVersion: process.version,
    runnerImage: environment.ImageOS, runnerImageVersion: environment.ImageVersion,
  };
  checked(environment.RUNNER_ARCH === "X64", "runner architecture does not match supported binaries");
  return bindExecutionContext(selection, {
    sourceSha, sourceTree: benchmarkGit(sourceRoot, ["rev-parse", "HEAD^{tree}"], environment), baseSha: request.baseSha, lockfiles,
  }, { harnessRevision, policyDigest: policyDigest(policy), trustedInputs }, runnerFacts);
}

/** Exact bytes remain in the artifact; parse errors never reflect a scanner line. */
export function readRecordEvidence(path) {
  const file = { path: "runs.jsonl", state: "absent", bytes: 0, sha256: null };
  if (!existsSync(path)) return { file, lines: [], issues: [] };
  try {
    checked(lstatSync(path).isFile() && !lstatSync(path).isSymbolicLink(), "invalid record file");
    checked(lstatSync(path).size <= 8 * 1024 * 1024, "record file too large");
    const bytes = readFileSync(path);
    Object.assign(file, { state: "present", bytes: bytes.length, sha256: hashBytes(bytes) });
    const lines = [];
    let startByte = 0;
    while (startByte < bytes.length) {
      checked(lines.length < 128, "too many record lines");
      const newline = bytes.indexOf(10, startByte);
      checked(newline >= 0, "incomplete record line");
      const endByte = newline + 1;
      const text = new TextDecoder("utf-8", { fatal: true }).decode(bytes.subarray(startByte, newline));
      checked(text.trim().length > 0, "empty record line");
      const record = JSON.parse(text);
      checked(record && typeof record === "object" && !Array.isArray(record), "invalid record row");
      lines.push({ line: lines.length + 1, startByte, endByte, record });
      startByte = endByte;
    }
    return { file, lines, issues: [] };
  } catch { return { file, lines: [], issues: ["record-evidence-invalid"] }; }
}

function readJsonEvidence(path, logicalPath) {
  if (!existsSync(path)) return null;
  try {
    const bytes = trustedFile(path);
    const value = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
    return { value, file: { path: logicalPath, bytes: bytes.length, sha256: hashBytes(bytes) } };
  } catch { return { value: null, file: null }; }
}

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

const pairKey = (observation) => JSON.stringify([
  observation.measurementVersion, observation.scenario, observation.cacheCohort,
  observation.measurementVersion === 3 ? observation.selection?.candidateSetDigest ?? null : observation.tool ?? null,
]);
const V3_BINDING = [...BINDING, "platform", "nodeVersion", "lockfilesDigest", "executionContextDigest"];
const strictBinding = (binding) => ["sourceSha", "sourceTree", "baseSha", "harnessRevision"].every(key => exact(HEX40, binding?.[key]))
  && ["policyDigest", "lockfilesDigest", "executionContextDigest"].every(key => exact(SHA256, binding?.[key]))
  && ["runnerImage", "runnerImageVersion", "architecture", "platform", "nodeVersion", "toolchain"]
    .every(key => typeof binding?.[key] === "string" && binding[key].length > 0 && binding[key].length <= 128
      && !/[\x00-\x1f\x7f]/.test(binding[key]));

/** Failed/blocked observations remain in the denominator; they cannot supply comparable timing. */
export function validatePairs(observations, { modes = ["A", "B"] } = {}) {
  checked(same(modes, ["A", "B"]) || same(modes, ["A", "C"]), "comparison modes must be A/B or A/C");
  const pairs = new Map();
  for (const observation of observations) {
    checked(typeof observation.pairId === "string" && observation.pairId.length > 0, "each observation needs a pairId");
    checked(modes.includes(observation.mode), "a pair needs exactly two selected modes");
    checked(observation.cacheCohort === "cold", "warm observations require verified shared cache restoration; only cold is supported");
    checked([2, 3].includes(observation.measurementVersion), "legacy measurement; rerun with candidate wall timing (version 2 or 3)");
    checked(observation.measurementVersion !== 2 || modes[1] === "B", "version 2 supports historical A/B only");
    checked(OUTCOMES.includes(observation.outcome), "invalid observation outcome");
    const orders = modes[1] === "C" ? ["AC", "CA"] : ["AB", "BA"];
    checked(orders.includes(observation.order), "invalid pair order");
    if (observation.measurementVersion === 2) {
      for (const field of BINDING) {
        checked(typeof observation.binding?.[field] === "string" && observation.binding[field], "missing binding." + field);
      }
    } else {
      checked(typeof observation.comparisonEligible === "boolean", "version 3 needs explicit comparison eligibility");
      checked(exact(/^[1-9][0-9]{0,19}$/, observation.evidence?.runId)
        && Number.isSafeInteger(observation.evidence.attempt) && observation.evidence.attempt > 0, "invalid run/attempt evidence");
      const selection = observation.selection;
      checked(selection && ["single", "set", "unbound-baseline"].includes(selection.kind)
        && Array.isArray(selection.orderedCandidates), "invalid version 3 selection");
      checked(selection.kind === "unbound-baseline"
        ? observation.mode === "A" && selection.candidateSetDigest === null && !observation.comparisonEligible
        : exact(SHA256, selection.candidateSetDigest), "invalid candidate set digest");
      checked(modes[1] !== "C" || selection.kind === "set", "A/C needs a candidate set on both sides");
      checked(modes[1] !== "B" || selection.kind !== "set", "A/B needs a single candidate on both sides");
      if (observation.comparisonEligible) {
        checked(observation.outcome === "success" && strictBinding(observation.binding)
          && exact(SHA256, observation.selection?.candidateSetDigest), "eligible observation lacks complete binding");
        checked(observation.evidence?.runnerReceipt && observation.evidence?.recordsFile
          && exact(HEX64, observation.evidence.runnerReceipt.sha256)
          && exact(HEX64, observation.evidence.recordsFile.sha256), "eligible observation lacks artifact evidence");
      }
    }
    pairs.set(observation.pairId, [...(pairs.get(observation.pairId) ?? []), observation]);
  }
  return [...pairs.entries()].map(([pairId, original]) => {
    checked(original.length <= 2 && new Set(original.map(side => side.mode)).size === original.length,
      "a pair needs exactly two different modes");
    const sides = [...original];
    if (sides.length === 1) {
      sides.push({ ...sides[0], mode: modes.find(mode => mode !== sides[0].mode),
        outcome: "missing", metrics: {}, evidence: null,
        ...(sides[0].measurementVersion === 3 ? { comparisonEligible: false, comparisonReasons: ["missing-counterpart"] } : {}) });
    }
    const baseline = sides.find(side => side.mode === "A"), candidate = sides.find(side => side.mode === modes[1]);
    checked(baseline && candidate, "a pair needs exactly two selected modes");
    checked(baseline.measurementVersion === candidate.measurementVersion, "mixed measurement versions cannot form one pair");
    checked(pairKey(baseline) === pairKey(candidate), "scenario, cache cohort and tool/selection must match");
    checked(baseline.order === candidate.order, "both sides need the same order");
    const fields = baseline.measurementVersion === 3 ? V3_BINDING : BINDING;
    for (const field of fields) {
      const a = baseline.binding?.[field], b = candidate.binding?.[field];
      // An observation blocked before source checkout has no tree/lock/context facts.
      if (a !== null && a !== undefined && b !== null && b !== undefined) {
        checked(a === b, "binding." + field + " differs, so this is not a same-source pair");
      }
    }
    if (original.length === 2) {
      checked(baseline.cacheNamespace && candidate.cacheNamespace && baseline.cacheNamespace !== candidate.cacheNamespace,
        "cold pairs need a separate new cache namespace for each side");
      if (baseline.measurementVersion === 3) {
        checked(same(baseline.selection, candidate.selection), "candidate descriptor identity differs");
        checked(baseline.evidence.runId !== candidate.evidence.runId
          || baseline.evidence.attempt !== candidate.evidence.attempt, "one workflow attempt cannot represent both sides");
      }
    }
    return { pairId, baseline, candidate };
  });
}

const finite = (value) => Number.isFinite(value) && value >= 0;

/** Paired comparison. Ineligible, failed, cancelled, skipped and missing pairs stay in the denominator. */
export function comparePairs(observations, { metrics = ["seconds"], minimumPairs = 5, modes } = {}) {
  const groups = new Map();
  for (const pair of validatePairs(observations, { modes })) {
    const key = JSON.stringify([pairKey(pair.baseline), pair.baseline.mode, pair.candidate.mode]);
    groups.set(key, [...(groups.get(key) ?? []), pair]);
  }
  return {
    schema: COMPARISON_SCHEMA,
    groups: [...groups.values()].map((pairs) => {
      const { scenario, cacheCohort, tool = null, mode: baselineMode, measurementVersion, selection } = pairs[0].baseline;
      const outcomes = Object.fromEntries(OUTCOMES.map((outcome) => [outcome, 0]));
      for (const { baseline, candidate } of pairs) {
        outcomes[baseline.outcome] += 1; outcomes[candidate.outcome] += 1;
      }
      const eligible = side => side.outcome === "success" && (measurementVersion === 2 || side.comparisonEligible === true);
      const complete = pairs.filter(({ baseline, candidate }) => eligible(baseline) && eligible(candidate));
      const orders = pairs[0].candidate.mode === "C" ? ["AC", "CA"] : ["AB", "BA"];
      return {
        scenario, cacheCohort, tool, baselineMode, candidateMode: pairs[0].candidate.mode, measurementVersion,
        identityCoverage: measurementVersion === 3 ? "strict-runner-evidence" : "historical-v2",
        ...(measurementVersion === 3 ? { selection, ineligibleObservations: pairs.flatMap(p => [p.baseline, p.candidate])
          .filter(side => !side.comparisonEligible).length } : {}),
        pairs: pairs.length, completePairs: complete.length, outcomes,
        order: Object.fromEntries(orders.map(order => [order, pairs.filter(pair => pair.baseline.order === order).length])),
        insufficient: complete.length < minimumPairs,
        metrics: Object.fromEntries(metrics.map((metric) => {
          const measured = complete.filter(({ baseline, candidate }) => finite(baseline.metrics?.[metric]) && finite(candidate.metrics?.[metric]));
          const deltas = measured.map(({ baseline, candidate }) => candidate.metrics[metric] - baseline.metrics[metric]);
          const baselineValues = measured.map(({ baseline }) => baseline.metrics[metric]);
          const baselineMedian = distribution(baselineValues).median, deltaMedian = distribution(deltas).median;
          return [metric, {
            missingInCompletePairs: complete.length - measured.length,
            baseline: distribution(baselineValues),
            candidate: distribution(measured.map(({ candidate }) => candidate.metrics[metric])),
            delta: { ...distribution(deltas), raw: deltas },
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
        result.missingInCompletePairs && `${result.missingInCompletePairs} missing`, group.measurementVersion === 2 && "historical v2", group.ineligibleObservations && `${group.ineligibleObservations} ineligible observations`].filter(Boolean).join("; ");
      lines.push(`| ${group.scenario} | ${group.cacheCohort} | ${group.selection?.id ?? group.tool ?? "-"} | ${group.baselineMode}/${group.candidateMode} | `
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
function observeLegacy(policy, request, { records, sourceTree, environment = process.env }) {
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

const safeAtom = value => typeof value === "string" && value.length <= 128 && /^[A-Za-z0-9._;:+/-]+$/.test(value) ? value : null;
const projectedBinding = (binding = {}) => Object.fromEntries(V3_BINDING.map(key => [key,
  ["sourceSha", "sourceTree", "baseSha", "harnessRevision"].includes(key) ? exact(HEX40, binding[key]) ? binding[key] : null
    : ["policyDigest", "lockfilesDigest", "executionContextDigest"].includes(key) ? exact(SHA256, binding[key]) ? binding[key] : null
      : safeAtom(binding[key])]));
const utcTimestamp = value => typeof value === "string" && /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{3})?Z$/.test(value)
  && Number.isFinite(Date.parse(value));
const fileProof = (value, path) => value?.path === path && Number.isSafeInteger(value.bytes) && value.bytes >= 0 && exact(HEX64, value.sha256);
const projectedRun = (record, line) => ({
  line, tool: Object.hasOwn(CATALOG, record.tool) ? record.tool : null,
  version: safeAtom(record.version),
  phase: ["scan", "install", "exceptions", "self-test"].includes(record.phase) ? record.phase : null,
  execution: ["completed", "failed", "timeout", "cancelled", "disabled"].includes(record.execution) ? record.execution : "unknown",
  findings: ["none", "present", "unknown"].includes(record.findings) ? record.findings : "unknown",
  coverage: ["complete", "offline", "source-inventory", "partial", "unverified", "unknown"].includes(record.coverage) ? record.coverage : "unknown",
  publish: ["succeeded", "failed", "not-attempted"].includes(record.publish) ? record.publish : "unknown",
  seconds: finite(record.seconds) ? record.seconds : null,
});

/** Classifies only a terminal scan row from a caller-verified append span and trusted identity. */
export function terminalScanInterruption(rows, descriptor, identity) {
  if (!Array.isArray(rows) || rows.length !== 1 || typeof descriptor?.id !== "string"
    || typeof descriptor.version !== "string" || !exact(HEX40, identity?.sourceSha)
    || !exact(SHA256, identity?.policyDigest) || !exact(/^[1-9][0-9]{0,19}$/, identity?.runId)
    || !Number.isSafeInteger(identity?.attempt) || identity.attempt <= 0) return null;
  const record = rows[0]?.record;
  if (!record || record.schema !== RUN_SCHEMA || record.tool !== descriptor.id
    || record.version !== descriptor.version || record.policyDigest !== identity.policyDigest
    || record.commit !== identity.sourceSha || record.runId !== identity.runId
    || (record.attempt !== identity.attempt && record.attempt !== String(identity.attempt))
    || !finite(record.seconds)
    || (descriptor.id === "gitleaks" ? record.phase !== "scan" : record.phase !== undefined)) return null;
  return record.execution === "timeout" || record.execution === "cancelled" ? record.execution : null;
}

const scannerOutcomeForReason = reason => reason === "scanner-timeout" ? "timeout"
  : reason === "scanner-cancelled" ? "cancelled" : null;

function verifyInterruptionReasons(receipt) {
  const phases = Array.isArray(receipt.phases) ? receipt.phases : [];
  for (const phase of phases) {
    if (phase?.outcome === "timeout") {
      checked(["scanner-timeout", "phase-timeout", "candidate-deadline-exceeded"].includes(phase.reason),
        "interruption-reason-invalid");
    } else if (phase?.outcome === "cancelled") {
      checked(["scanner-cancelled", "phase-cancelled"].includes(phase.reason), "interruption-reason-invalid");
    }
  }
  if (receipt.outcome === "timeout" || receipt.outcome === "cancelled") {
    checked(phases.some(phase => phase?.outcome === receipt.outcome), "interruption-reason-invalid");
    for (const reason of Array.isArray(receipt.reasons) ? receipt.reasons : []) {
      const scannerOutcome = scannerOutcomeForReason(reason);
      if (scannerOutcome) checked(phases.some(phase => phase?.reason === reason && phase.outcome === scannerOutcome),
        "scanner-interruption-invalid");
    }
  }
}

/** Validates raw rows by the exact byte ranges recorded by the shared B/C runner. */
function verifyRunnerRecords(receipt, selection, request, recordEvidence) {
  checked(recordEvidence && Array.isArray(recordEvidence.issues) && !recordEvidence.issues.length
    && Array.isArray(recordEvidence.lines) && fileProof(recordEvidence.file, "runs.jsonl"), "record-evidence-invalid");
  checked(same(receipt.recordsFile, recordEvidence.file), "record-evidence-changed");
  const expected = request.mode === "A" ? [] : selection.descriptors.flatMap(descriptor =>
    descriptor.phases.map(phase => ({ descriptor, phase })));
  checked(Array.isArray(receipt.phases) && receipt.phases.length === expected.length, "phase-sequence-invalid");
  let cursor = 0, lineCursor = 0, stopped = false;
  const scans = [], runs = [];
  for (let index = 0; index < expected.length; index++) {
    const actual = receipt.phases[index], { descriptor, phase } = expected[index], span = actual?.recordSpan;
    checked(actual?.candidate === descriptor.id && actual.phase === phase.phase
      && actual.descriptorDigest === descriptor.digest, "phase-descriptor-mismatch");
    checked(["completed", "failed", "timeout", "cancelled", "not-started", "skipped"].includes(actual.outcome), "phase-outcome-invalid");
    checked(span && span.startByte === cursor && Number.isSafeInteger(span.endByte) && span.endByte >= cursor
      && span.endByte <= recordEvidence.file.bytes, "phase-record-span-invalid");
    const rows = recordEvidence.lines.filter(row => row.startByte >= cursor && row.endByte <= span.endByte);
    checked(rows.length ? span.startLine === lineCursor + 1 && span.endLine === lineCursor + rows.length
      && rows[0].startByte === cursor && rows.at(-1).endByte === span.endByte
      : span.startLine === null && span.endLine === null && span.endByte === cursor, "phase-record-span-invalid");
    for (const row of rows) {
      checked(row.line === ++lineCursor, "phase-record-span-invalid");
      const record = row.record;
      checked(record.tool === descriptor.id && record.policyDigest === receipt.identity.policyDigest
        && record.runId === receipt.identity.runId && String(record.attempt) === String(receipt.identity.attempt), "record-identity-mismatch");
      const preparatoryFailure = descriptor.id === "gitleaks" && actual.outcome !== "completed"
        && ["install", "exceptions", "self-test"].includes(record.phase) && record.execution !== "completed";
      checked(preparatoryFailure ? (record.version === undefined || record.version === descriptor.version)
        && (record.commit === undefined || record.commit === receipt.identity.sourceSha)
        : record.version === descriptor.version && record.commit === receipt.identity.sourceSha, "record-identity-mismatch");
      checked(!record.schema || record.schema === RUN_SCHEMA, "record-schema-invalid");
      runs.push(projectedRun(record, row.line));
    }
    const scannerOutcome = scannerOutcomeForReason(actual.reason);
    if (scannerOutcome) {
      checked(phase.phase === "scan" && actual.exitCode === 1 && actual.outcome === scannerOutcome
        && Array.isArray(receipt.reasons) && receipt.reasons.includes(actual.reason)
        && terminalScanInterruption(rows, descriptor, receipt.identity) === scannerOutcome, "scanner-interruption-invalid");
      // Later evidence or timer validation may already have made this attempt a failure.
      checked(receipt.outcome === scannerOutcome || receipt.outcome === "failure", "runner-outcome-mismatch");
    }
    if (stopped) checked(actual.outcome === "not-started", "phase-started-after-failure");
    if (actual.outcome === "not-started") {
      checked(stopped || receipt.outcome !== "success", "unexpected-not-started-phase");
      checked(!rows.length && actual.exitCode === null && actual.seconds === null, "not-started-phase-has-results");
      stopped = true;
    } else if (actual.outcome === "skipped") {
      checked(!stopped && descriptor.id === "gitleaks" && phase.condition === "if-shallow"
        && actual.reason === "history-already-complete" && actual.exitCode === null && !rows.length, "unexpected-skipped-phase");
      checked(finite(actual.seconds), "phase-timing-invalid");
    } else {
      checked(finite(actual.seconds), "phase-timing-invalid");
      if (actual.outcome === "completed") {
        checked(actual.exitCode === 0, "completed-phase-exit-invalid");
        if (phase.phase === "scan") {
          checked(rows.length === 1, "terminal-scan-record-count");
          const record = rows[0].record;
          checked(record.execution === "completed"
            && (descriptor.id === "gitleaks" ? record.phase === "scan" : record.phase === undefined), "terminal-scan-invalid");
          scans.push({ descriptor, record });
        } else checked(!rows.length, "unexpected-preparation-record");
      } else stopped = true;
    }
    cursor = span.endByte;
  }
  checked(cursor === recordEvidence.file.bytes && lineCursor === recordEvidence.lines.length, "unattributed-record");
  const phaseSeconds = receipt.phases.reduce((sum, phase) => sum + (finite(phase.seconds) ? phase.seconds : 0), 0);
  checked(finite(receipt.bracket?.seconds) && phaseSeconds <= receipt.bracket.seconds + 1e-6, "phase-timing-invalid");
  if (receipt.outcome === "success") checked(!stopped, "runner-outcome-mismatch");
  if (request.mode === "A") checked(!recordEvidence.lines.length && receipt.bracket?.seconds === 0, "baseline-has-candidate-work");
  return { scans, runs, complete: !stopped && scans.length === (request.mode === "A" ? 0 : selection.descriptors.length) };
}

function admissionMatches(admission, identity, request) {
  return admission?.schema === BENCHMARK_ADMISSION_SCHEMA
    && ["admitted", "blocked"].includes(admission.status)
    && admission.identity?.repository === BENCHMARK_REPOSITORY.name
    && admission.identity?.repositoryId === BENCHMARK_REPOSITORY.id
    && admission.identity?.workflowPath === BENCHMARK_WORKFLOW
    && ["runId", "attempt", "harnessRevision", "sourceSha", "policyDigest", "candidateSetDigest"]
      .every(key => admission.identity[key] === identity[key])
    && ["pairId", "mode", "order"].every(key => admission.identity[key] === request[key]);
}

/** Execution outcome and comparison eligibility are independent in version 3. */
function observeV3(policy, request, {
  context, selection = context?.selection, runnerReceipt, receiptEvidence, admission,
  recordEvidence, environment = process.env,
} = {}) {
  checkBenchmarkRequest(policy, request);
  checked(selection && Array.isArray(selection.descriptors), "trusted benchmark selection is required");
  const identity = {
    runId: environment.GITHUB_RUN_ID, attempt: Number(environment.GITHUB_RUN_ATTEMPT),
    harnessRevision: environment.GITHUB_SHA, sourceSha: request.sourceSha,
    policyDigest: policyDigest(policy), candidateSetDigest: selection.candidateSetDigest,
  };
  checked(exact(/^[1-9][0-9]{0,19}$/, identity.runId) && Number.isSafeInteger(identity.attempt) && identity.attempt > 0
    && exact(HEX40, identity.harnessRevision), "observation run identity is invalid");
  const binding = projectedBinding(context?.binding ?? runnerReceipt?.context?.binding ?? {
    sourceSha: request.sourceSha, baseSha: request.baseSha, harnessRevision: identity.harnessRevision,
    policyDigest: identity.policyDigest, runnerImage: environment.ImageOS, runnerImageVersion: environment.ImageVersion,
    platform: process.platform, architecture: process.arch, nodeVersion: process.version,
  });
  const externalInputs = selection.descriptors.map(descriptor => ({
    candidate: descriptor.id, expected: descriptor.externalInputs,
    actual: { state: descriptor.externalInputs.kind === "not-applicable" ? "not-applicable" : request.mode === "A" ? "not-run" : "unknown" },
  }));
  const reasons = new Set();
  const scannerInterruption = (Array.isArray(runnerReceipt?.phases)
    && runnerReceipt.phases.some(phase => scannerOutcomeForReason(phase?.reason)))
    || (Array.isArray(runnerReceipt?.reasons) && runnerReceipt.reasons.some(scannerOutcomeForReason));
  let outcome = OUTCOMES.includes(runnerReceipt?.outcome) ? runnerReceipt.outcome : "missing";
  let seconds = null, scanSeconds = null, prepareSeconds = null, runs = [];
  const admitted = admissionMatches(admission, identity, request);
  if (!admitted) reasons.add("admission-evidence-invalid");
  else if (admission.status === "blocked") { reasons.add("admission-blocked"); outcome = "skipped"; }
  else if (!exact(SHA256, admission.snapshotDigest) || !Number.isSafeInteger(admission.identity.workflowId)
    || admission.identity.workflowId <= 0) reasons.add("admission-evidence-invalid");

  if (runnerReceipt) {
    const bracket = runnerReceipt.bracket;
    if (bracket?.clock === "performance.now" && finite(bracket.seconds) && utcTimestamp(bracket.startedAt)
      && utcTimestamp(bracket.finishedAt) && Date.parse(bracket.finishedAt) >= Date.parse(bracket.startedAt)) seconds = bracket.seconds;
    else reasons.add("candidate-timing-invalid");
    if (!context || !strictBinding(context.binding) || runnerReceipt.sourceUnchanged !== true
      || !same(context, runnerReceipt.context)) reasons.add("source-context-changed");
    if (runnerReceipt.schema !== BENCHMARK_RUNNER_SCHEMA || !same(selection, runnerReceipt.selection)
      || !same(runnerReceipt.identity, context?.identity)) reasons.add("runner-identity-mismatch");
    if (!fileProof(receiptEvidence?.file, "runner.json") || !same(receiptEvidence?.value, runnerReceipt)) {
      reasons.add("runner-receipt-evidence-invalid");
    }
    if (!admitted || admission.status !== "admitted") reasons.add("runner-without-admission");
    try {
      verifyInterruptionReasons(runnerReceipt);
      checked(runnerReceipt.identity && Object.keys(identity).every(key => runnerReceipt.identity[key] === identity[key]),
        "runner-identity-mismatch");
      const verified = verifyRunnerRecords(runnerReceipt, selection, request, recordEvidence);
      runs = verified.runs;
      if (verified.complete && verified.scans.every(({ record }) => finite(record.seconds))) {
        scanSeconds = verified.scans.reduce((sum, { record }) => sum + record.seconds, 0);
        if (seconds !== null && seconds >= scanSeconds) prepareSeconds = seconds - scanSeconds;
        else { reasons.add("candidate-timing-invalid"); scanSeconds = null; }
      } else if (verified.complete) reasons.add("candidate-timing-invalid");
      for (const { descriptor, record } of verified.scans) {
        if (record.coverage !== descriptor.expectedCoverage) reasons.add("coverage-incomplete");
        if (descriptor.id === "cargo-deny") {
          const actual = externalInputs.find(input => input.candidate === descriptor.id);
          actual.actual = {
            state: exact(HEX40, record.database?.revision) ? "observed" : "unknown",
            advisoryRevision: exact(HEX40, record.database?.revision) ? record.database.revision : null,
            advisoryUnchanged: typeof record.database?.unchanged === "boolean" ? record.database.unchanged : null,
            registryState: exact(SHA256, record.database?.registryIdentity) ? "observed" : "unknown",
            registryIdentity: exact(SHA256, record.database?.registryIdentity) ? record.database.registryIdentity : null,
            rustToolchain: safeAtom(record.toolchain),
          };
          if (record.database?.revision !== descriptor.externalInputs.advisoryRevision
            || record.database?.expectedRevision !== descriptor.externalInputs.advisoryRevision
            || record.database?.unchanged !== true || !finite(record.database?.ageDays) || record.database.ageDays > 7
            || record.toolchain !== context?.expectedToolchains?.rust) reasons.add("cargo-external-input-mismatch");
          if (descriptor.externalInputs.registryIdentity !== null
            && record.database?.registryIdentity !== descriptor.externalInputs.registryIdentity) reasons.add("registry-snapshot-mismatch");
        }
      }
      if (!verified.complete && outcome === "success") reasons.add("runner-outcome-mismatch");
    } catch (error) {
      const allowed = new Set(["record-evidence-invalid", "record-evidence-changed", "phase-sequence-invalid", "phase-descriptor-mismatch",
        "phase-outcome-invalid", "phase-record-span-invalid", "record-identity-mismatch", "record-schema-invalid",
        "phase-started-after-failure", "unexpected-not-started-phase", "not-started-phase-has-results", "unexpected-skipped-phase",
        "phase-timing-invalid", "completed-phase-exit-invalid", "terminal-scan-record-count", "terminal-scan-invalid",
        "unexpected-preparation-record", "unattributed-record", "runner-outcome-mismatch", "baseline-has-candidate-work", "runner-identity-mismatch",
        "scanner-interruption-invalid", "interruption-reason-invalid"]);
      reasons.add(allowed.has(error.message) ? error.message : "runner-record-validation-failed");
    }
  } else if (!(admitted && admission.status === "blocked")) reasons.add("runner-receipt-missing");
  if (selection.kind === "unbound-baseline") reasons.add("unbound-baseline");
  if (selection.descriptors.some(descriptor => descriptor.externalInputs.kind === "cargo-deny"
    && descriptor.externalInputs.registryIdentity === null)) reasons.add("registry-snapshot-unknown");
  const informational = new Set(["registry-snapshot-unknown", "unbound-baseline", "coverage-incomplete"]);
  if (((outcome === "success" || scannerInterruption)
    && [...reasons].some(reason => !informational.has(reason))) || reasons.has("interruption-reason-invalid")) outcome = "failure";
  if (outcome !== "success") reasons.add("execution-not-success");
  return {
    measurementVersion: 3, pairId: request.pairId, mode: request.mode, scenario: request.scenario,
    cacheCohort: request.cacheCohort, order: request.order, tool: request.tool || null,
    candidateSet: request.candidateSet || null, cacheNamespace: request.cacheNamespace || null,
    outcome, comparisonEligible: outcome === "success" && reasons.size === 0, comparisonReasons: [...reasons].sort(compareText),
    binding, selection, externalInputs,
    metrics: { seconds, scanSeconds, prepareSeconds }, runs,
    evidence: {
      runId: identity.runId, attempt: identity.attempt,
      runnerReceipt: fileProof(receiptEvidence?.file, "runner.json") ? receiptEvidence.file : null,
      recordsFile: fileProof(recordEvidence?.file, "runs.jsonl") ? recordEvidence.file : null,
      admissionSnapshotDigest: exact(SHA256, admission?.snapshotDigest) ? admission.snapshotDigest : null,
      recordLines: Array.isArray(recordEvidence?.lines) ? recordEvidence.lines.map(({ line, startByte, endByte }) => ({ line, startByte, endByte })) : [],
    },
  };
}

export function observe(policy, request, options = {}) {
  return request.measurementVersion === 3 || options.runnerReceipt !== undefined || options.receiptEvidence !== undefined
    ? observeV3(policy, request, options) : observeLegacy(policy, request, options);
}

const dispatchRequest = benchmarkRequest;

function save(path, data) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, typeof data === "string" ? data : JSON.stringify(data, null, 2) + "\n");
}
const loadPolicy = (path = DEFAULT_POLICY) => validatePolicy(JSON.parse(readFileSync(path, "utf8")));

function namedArguments(args, allowed) {
  const values = {};
  for (let index = 0; index < args.length; index += 2) {
    checked(allowed.includes(args[index]) && args[index + 1] && !Object.hasOwn(values, args[index]), "invalid benchmark command arguments");
    values[args[index]] = args[index + 1];
  }
  return values;
}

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
    if (!tool) throw new Error("unknown quality tool");
    const record = { ...await runTool(tool, rest[2], rest.slice(3)), policyDigest: policyDigest(policy),
      commit: process.env.GITHUB_SHA, runId: process.env.GITHUB_RUN_ID, attempt: process.env.GITHUB_RUN_ATTEMPT };
    const directory = process.env.AKRA_CI_QUALITY_RESULTS || "artifacts/ci-quality";
    mkdirSync(directory, { recursive: true });
    appendFileSync(join(directory, "runs.jsonl"), JSON.stringify(record) + "\n");
    process.exitCode = ["completed", "disabled"].includes(record.execution)
      ? (tool.mode === "enforced" && record.findings === "present" ? 1 : 0) : 1;
  } else if (command === "validate-dispatch") {
    const policy = loadPolicy(process.env.AKRA_CI_QUALITY_POLICY), request = dispatchRequest(process.env);
    if (request.measurementVersion === 3) resolveSelection(policy, request, readTrustedInputs(dirname(dirname(fileURLToPath(import.meta.url)))));
    else validateDispatch(policy, request);
  } else if (command === "observe") {
    const [sourceDirectory, output, ...flags] = rest;
    checked(sourceDirectory && output, "usage: observe <source-dir> <observation.json> [--runner-receipt <runner.json> --admission <admission.json>]");
    const options = namedArguments(flags, ["--runner-receipt", "--admission"]);
    const policy = loadPolicy(process.env.AKRA_CI_QUALITY_POLICY), request = dispatchRequest(process.env);
    if (request.measurementVersion === 3 || options["--runner-receipt"] || options["--admission"]) {
      request.measurementVersion = 3;
      const harnessRoot = dirname(dirname(fileURLToPath(import.meta.url)));
      const selection = resolveSelection(policy, request, readTrustedInputs(harnessRoot));
      const receiptEvidence = options["--runner-receipt"] ? readJsonEvidence(options["--runner-receipt"], "runner.json") : null;
      const admissionEvidence = options["--admission"] ? readJsonEvidence(options["--admission"], "admission.json") : null;
      let context = null;
      try { context = collectBenchmarkContext(policy, request, { sourceRoot: sourceDirectory, harnessRoot }); }
      catch { /* An always() observation retains blocked/missing evidence even before source checkout. */ }
      const runsPath = join(dirname(options["--runner-receipt"] || output), "runs.jsonl");
      save(output, observe(policy, request, {
        context, selection, runnerReceipt: receiptEvidence?.value ?? null, receiptEvidence,
        admission: admissionEvidence?.value ?? null, recordEvidence: readRecordEvidence(runsPath),
      }));
    } else {
      const head = benchmarkGit(sourceDirectory, ["rev-parse", "HEAD"]);
      checked(head === request.sourceSha, "source checkout is not the requested SHA");
      const sourceTree = benchmarkGit(sourceDirectory, ["rev-parse", "HEAD^{tree}"]);
      const runsPath = join(process.env.AKRA_CI_QUALITY_RESULTS || "artifacts/ci-quality", "runs.jsonl");
      const evidence = readRecordEvidence(runsPath);
      checked(!evidence.issues.length, "record evidence is invalid");
      save(output, observe(policy, request, { records: evidence.lines.map(line => line.record), sourceTree }));
    }
  } else if (command === "compare") {
    const flagIndex = rest.findIndex(arg => arg.startsWith("--"));
    const positional = flagIndex < 0 ? rest : rest.slice(0, flagIndex);
    const options = namedArguments(flagIndex < 0 ? [] : rest.slice(flagIndex), ["--modes"]);
    const [input, output, markdownOutput] = positional;
    checked(input && output && positional.length <= 3, "usage: compare <observations.json> <comparison.json> [summary.md] [--modes A,C]");
    checked(!options["--modes"] || ["A,B", "A,C"].includes(options["--modes"]), "comparison modes must be A,B or A,C");
    const policy = loadPolicy(process.env.AKRA_CI_QUALITY_POLICY);
    const inputEvidence = readJsonEvidence(input, "observations.json");
    checked(Array.isArray(inputEvidence?.value), "comparison input is invalid");
    const observations = inputEvidence.value;
    const metrics = [...new Set(observations.flatMap((observation) => Object.keys(observation.metrics ?? {})))];
    const comparison = comparePairs(observations, { metrics, minimumPairs: policy.experiment.minimumPairs,
      modes: (options["--modes"] || "A,B").split(",") });
    save(output, comparison);
    if (markdownOutput) save(markdownOutput, markdown(comparison));
  } else {
    throw new Error("usage: ci-quality-bench.mjs <validate-policy|validate-dispatch|run|observe|compare>");
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try { await main(process.argv.slice(2)); }
  catch { console.error("CI quality benchmark command failed validation or could not record evidence."); process.exitCode = 1; }
}
