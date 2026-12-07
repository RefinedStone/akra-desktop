#!/usr/bin/env node
// One sequential candidate bracket for the trusted A/B/C benchmark. Tool output stays in its wrappers.
import { createHash } from "node:crypto";
import { spawn, execFileSync } from "node:child_process";
import { constants, closeSync, existsSync, fstatSync, lstatSync, mkdirSync, mkdtempSync, openSync, readFileSync, readSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { benchmarkRequest, collectBenchmarkContext, fixedSystemGit, policyDigest, readRecordEvidence, terminalScanInterruption } from "./ci-quality-bench.mjs";
import { loadPolicy } from "./ci-quality-cli.mjs";

const WORKFLOW = ".github/workflows/quality-benchmark.yml";
const MAX_CANDIDATE_MS = 40 * 60_000;
const MAX_RECORD_BYTES = 8 * 1024 * 1024;
const EMPTY_FILE_HASH = createHash("sha256").update("").digest("hex");
const same = (left, right) => policyDigest(left) === policyDigest(right);
const finite = (value) => Number.isFinite(value) && value >= 0;
const required = (condition, reason) => { if (!condition) throw new RunnerFailure(reason); };
class RunnerFailure extends Error {
  constructor(reason) { super(reason); this.reason = reason; }
}
const failureReason = (error) => error instanceof RunnerFailure ? error.reason : "runner-operation-failed";
const emptySpan = (bytes = 0) => ({ startByte: bytes, endByte: bytes, startLine: null, endLine: null });
const emptyEvidence = () => ({ file: { path: "runs.jsonl", state: "absent", bytes: 0, sha256: null }, lines: [], issues: [] });

/** Admission credentials and inherited Git/config overrides never reach candidate processes. */
export function candidateEnvironment(environment, { harnessRoot, resultsDirectory, cargoHome }) {
  const excluded = new Set(["GH_TOKEN", "GITHUB_TOKEN", "ACTIONS_RUNTIME_TOKEN", "ACTIONS_ID_TOKEN_REQUEST_TOKEN",
    "AKRA_CI_GITLEAKS_EXCEPTIONS", "BENCH_CANDIDATE_START_MS", "BENCH_CANDIDATE_END_MS"]);
  const env = Object.fromEntries(Object.entries(environment).filter(([name]) =>
    !excluded.has(name.toUpperCase()) && !/^GIT_/i.test(name)));
  return { ...env, GIT_TERMINAL_PROMPT: "0",
    AKRA_CI_QUALITY_POLICY: join(harnessRoot, "scripts", "ci-quality-policy.json"),
    AKRA_CI_QUALITY_RESULTS: resultsDirectory, AKRA_CI_QUALITY_CARGO_HOME: cargoHome };
}

/** Fixed wrapper argv only; an exit code from a wrapper is not a scanner findings code. */
export async function executePhase({ program, args, cwd, env, timeoutMs }, { spawnCommand = spawn, signalSource = process } = {}) {
  required(program === "node" || program === "git", "unsupported-phase-program");
  const command = program === "node" ? process.execPath : fixedSystemGit();
  const group = process.platform !== "win32";
  let child, timedOut = false, cancelled = false, spawnError = false, killTimer;
  const signalChild = (signal) => {
    if (!child?.pid) return;
    try { if (group) process.kill(-child.pid, signal); else child.kill(signal); } catch { /* already exited */ }
  };
  const stop = () => {
    signalChild("SIGTERM");
    // Existing wrappers have a five-second scanner cleanup grace period.
    killTimer ??= setTimeout(() => signalChild("SIGKILL"), 7000);
  };
  const cancel = () => { cancelled = true; stop(); };
  let timer;
  try {
    child = spawnCommand(command, args, { cwd, env, shell: false, detached: group, stdio: "ignore" });
    timer = setTimeout(() => { timedOut = true; stop(); }, Math.max(1, timeoutMs));
    signalSource.on("SIGINT", cancel); signalSource.on("SIGTERM", cancel);
    const result = await new Promise((done) => {
      child.once("error", () => { spawnError = true; });
      child.once("close", (exitCode, signal) => done({ exitCode, signal }));
    });
    return { ...result, timedOut, cancelled, spawnError };
  } catch { return { exitCode: null, signal: null, timedOut, cancelled, spawnError: true }; }
  finally {
    clearTimeout(timer); clearTimeout(killTimer);
    signalSource.removeListener("SIGINT", cancel); signalSource.removeListener("SIGTERM", cancel);
    // History fetches/wrappers must not leave children holding the benchmark's process group.
    signalChild("SIGKILL");
  }
}

function isShallow(sourceRoot, env) {
  try {
    const result = execFileSync(fixedSystemGit(), ["-C", sourceRoot, "rev-parse", "--is-shallow-repository"],
      { env, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], timeout: 15_000, maxBuffer: 1024 }).trim();
    required(result === "true" || result === "false", "history-state-unknown");
    return result === "true";
  } catch { throw new RunnerFailure("history-state-unknown"); }
}

function verifyAdmission(admission, context, request, environment) {
  required(admission?.schema === "akra.ci-quality.benchmark-admission/1", "admission-invalid");
  required(admission.status === "admitted", "admission-blocked");
  required(/^sha256:[a-f0-9]{64}$/.test(admission.snapshotDigest || ""), "admission-invalid");
  const identity = admission.identity;
  required(identity && context?.identity, "admission-identity-mismatch");
  for (const field of ["runId", "attempt", "harnessRevision", "sourceSha", "policyDigest", "candidateSetDigest"]) {
    required(identity[field] === context.identity[field], "admission-identity-mismatch");
  }
  for (const field of ["pairId", "mode", "order"]) required(identity[field] === request[field], "admission-identity-mismatch");
  required(identity.repository === environment.GITHUB_REPOSITORY
    && String(identity.repositoryId) === environment.GITHUB_REPOSITORY_ID
    && /^[1-9][0-9]*$/.test(String(identity.repositoryId))
    && /^[1-9][0-9]*$/.test(String(identity.workflowId)), "admission-repository-mismatch");
  required(identity.workflowPath === WORKFLOW
    && environment.GITHUB_WORKFLOW_REF?.startsWith(identity.repository + "/" + WORKFLOW + "@"),
  "admission-workflow-mismatch");
  required(context.identity.runId === environment.GITHUB_RUN_ID
    && context.identity.attempt === Number(environment.GITHUB_RUN_ATTEMPT)
    && context.identity.harnessRevision === environment.GITHUB_SHA
    && context.identity.sourceSha === request.sourceSha, "runner-identity-mismatch");
}

function prefixHash(path, bytes) {
  required(Number.isSafeInteger(bytes) && bytes >= 0 && bytes <= MAX_RECORD_BYTES, "record-evidence-invalid");
  if (bytes === 0) return EMPTY_FILE_HASH;
  const descriptor = openSync(path, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0));
  try {
    required(fstatSync(descriptor).isFile() && fstatSync(descriptor).size >= bytes, "record-file-replaced");
    const hash = createHash("sha256"), buffer = Buffer.alloc(Math.min(bytes, 64 * 1024));
    let offset = 0;
    while (offset < bytes) {
      const count = readSync(descriptor, buffer, 0, Math.min(buffer.length, bytes - offset), offset);
      required(count > 0, "record-file-replaced");
      hash.update(buffer.subarray(0, count)); offset += count;
    }
    return hash.digest("hex");
  } finally { closeSync(descriptor); }
}

function appendedSpan(path, before, after) {
  required(!before.issues.length && !after.issues.length && after.file.state === "present", "record-evidence-invalid");
  required(after.file.bytes >= before.file.bytes
    && prefixHash(path, before.file.bytes) === (before.file.sha256 ?? EMPTY_FILE_HASH), "record-file-replaced");
  const rows = after.lines.slice(before.lines.length);
  return { span: { startByte: before.file.bytes, endByte: after.file.bytes,
    startLine: rows.length ? rows[0].line : null, endLine: rows.length ? rows.at(-1).line : null }, rows };
}

function materialize(phase, descriptor, paths, request) {
  const values = { $wrapper: join(paths.harnessRoot, descriptor.wrapper), $bin: paths.bin,
    $source: paths.sourceRoot, $baseSha: request.baseSha, $sourceSha: request.sourceSha,
    $sbomOutput: paths.sbomOutput, $advisoryRevision: descriptor.externalInputs.advisoryRevision };
  required(["install", "history", "scan"].includes(phase.phase) && ["node", "git"].includes(phase.program)
    && Array.isArray(phase.args), "invalid-phase-descriptor");
  const args = phase.args.map((arg) => {
    required(typeof arg === "string", "invalid-phase-descriptor");
    if (!arg.startsWith("$")) return arg;
    required(Object.hasOwn(values, arg) && typeof values[arg] === "string", "invalid-phase-token");
    return values[arg];
  });
  return { program: phase.program, args };
}

function phaseOutcome(result) {
  if (result?.cancelled) return "cancelled";
  if (result?.timedOut) return "timeout";
  return result?.exitCode === 0 && !result.signal && !result.spawnError ? "completed" : "failed";
}

function verifyScanRows(rows, descriptor, identity) {
  required(rows.length === 1, "terminal-scan-record-count");
  const record = rows[0].record;
  required(record.tool === descriptor.id && record.version === descriptor.version
    && record.policyDigest === identity.policyDigest && record.commit === identity.sourceSha
    && record.runId === identity.runId && String(record.attempt) === String(identity.attempt),
  "terminal-scan-record-mismatch");
  required(descriptor.id === "gitleaks" ? record.phase === "scan" : record.phase === undefined,
    "terminal-scan-phase-mismatch");
  required(record.execution === "completed", "terminal-scan-not-completed");
}

/**
 * The production CLI obtains context from the trusted source/harness. Test services replace only
 * process/clock/read boundaries; both B and C still use the same catalog and phase loop.
 */
export async function runCandidates({
  policy, request, context, admission, sourceRoot, harnessRoot, resultsDirectory,
  environment = process.env, temporaryRoot = environment.RUNNER_TEMP || tmpdir(),
}, {
  runPhase = executePhase, monotonicNow = () => performance.now(), utcNow = () => new Date().toISOString(),
  readEvidence = readRecordEvidence, collectContext = collectBenchmarkContext, readShallow = isShallow,
} = {}) {
  const originalContext = structuredClone(context);
  const selection = structuredClone(context.selection);
  const entries = request.mode === "A" ? [] : selection.descriptors.flatMap(descriptor =>
    descriptor.phases.map(phase => ({ descriptor, phase })));
  const receipt = { schema: "akra.ci-quality.benchmark-runner/1",
    identity: originalContext.identity, context: originalContext, selection, sourceUnchanged: false,
    cacheNamespace: request.cacheNamespace, freshNamespace: null,
    bracket: { clock: "performance.now", startedAt: null, finishedAt: null, seconds: null },
    phases: entries.map(({ descriptor, phase }) => ({ candidate: descriptor.id, phase: phase.phase,
      descriptorDigest: descriptor.digest, outcome: "not-started", exitCode: null, seconds: null, recordSpan: emptySpan() })),
    recordsFile: emptyEvidence().file, outcome: "failure", reasons: [] };
  const recordsPath = join(resultsDirectory, "runs.jsonl");
  let start, evidence = emptyEvidence(), stop = false, scannerInterrupted = false;
  const note = (reason) => { if (!receipt.reasons.includes(reason)) receipt.reasons.push(reason); };
  const invalidate = (reason) => {
    if (receipt.outcome === "success" || scannerInterrupted) receipt.outcome = "failure";
    note(reason);
  };
  try {
    verifyAdmission(admission, context, request, environment);
    required(context.identity.policyDigest === policyDigest(policy), "runner-policy-mismatch");
    required(same(selection.orderedCandidates, selection.descriptors.map(descriptor => descriptor.id)), "runner-selection-mismatch");
    for (const descriptor of selection.descriptors) {
      const unsigned = { ...descriptor }; delete unsigned.digest;
      required(descriptor.digest === policyDigest(unsigned), "runner-descriptor-mismatch");
    }
    required(selection.kind === "unbound-baseline"
      ? request.mode === "A" && selection.candidateSetDigest === null && selection.descriptors.length === 0
      : selection.candidateSetDigest === policyDigest(selection.descriptors), "runner-selection-mismatch");
    required(selection.candidateSetDigest === context.identity.candidateSetDigest
      && context.executionContextDigest === context.identity.executionContextDigest
      && context.binding.executionContextDigest === context.executionContextDigest, "runner-context-mismatch");
    required(["A", "B", "C"].includes(request.mode) && context.binding.sourceSha === request.sourceSha
      && context.binding.baseSha === request.baseSha, "runner-context-mismatch");
    required(/^[A-Za-z0-9._-]{1,160}$/.test(request.cacheNamespace || ""), "invalid-cache-namespace");
    mkdirSync(resultsDirectory, { recursive: true });
    required(!existsSync(recordsPath), "record-file-already-exists");
    writeFileSync(recordsPath, "", { flag: "wx", mode: 0o600 });
    evidence = readEvidence(recordsPath);
    required(!evidence.issues.length && evidence.file.bytes === 0, "record-evidence-invalid");
    if (request.mode !== "A") { start = monotonicNow(); required(finite(start), "timer-invalid"); }
    receipt.bracket.startedAt = utcNow();
    const coldRoot = mkdtempSync(join(temporaryRoot, request.cacheNamespace + "-"));
    receipt.freshNamespace = basename(coldRoot);
    const paths = { sourceRoot, harnessRoot, bin: join(coldRoot, "bin"), cargoHome: join(coldRoot, "cargo-home"),
      sbomOutput: join(coldRoot, "sbom") };
    // The allocation is fresh; A does not install, prepare, read a database, or run any phase.
    const env = candidateEnvironment(environment, { harnessRoot, resultsDirectory, cargoHome: paths.cargoHome });
    for (let index = 0; index < entries.length; index++) {
      const { descriptor, phase } = entries[index], current = receipt.phases[index];
      current.recordSpan = emptySpan(evidence.file.bytes);
      if (stop) continue;
      const phaseStart = monotonicNow();
      try {
        required(finite(phaseStart) && phaseStart >= start, "timer-invalid");
        const remaining = MAX_CANDIDATE_MS - (phaseStart - start);
        required(remaining > 0, "candidate-deadline-exceeded");
        if (phase.condition) {
          required(phase.condition === "if-shallow" && phase.phase === "history" && descriptor.id === "gitleaks",
            "invalid-phase-condition");
          if (!readShallow(sourceRoot, env)) {
            current.outcome = "skipped"; current.reason = "history-already-complete";
            continue;
          }
        }
        const command = materialize(phase, descriptor, paths, request);
        const tool = policy.tools.find(tool => tool.id === descriptor.id);
        const phaseLimit = phase.phase === "install" ? 300_000 : phase.phase === "history" ? 240_000
          : (tool.timeoutSeconds + (descriptor.id === "cargo-deny" ? 1200 : 15)) * 1000;
        const result = await runPhase({ ...command, cwd: harnessRoot, env, timeoutMs: Math.min(remaining, phaseLimit) });
        current.exitCode = Number.isInteger(result?.exitCode) ? result.exitCode : null;
        current.outcome = phaseOutcome(result);
        const after = readEvidence(recordsPath);
        const { span, rows } = appendedSpan(recordsPath, evidence, after);
        current.recordSpan = span; evidence = after;
        // A scanner can reach its own deadline before the wrapper's longer phase deadline.
        // Only the verified terminal row of a normally exited wrapper can refine that failure.
        if (phase.phase === "scan" && current.outcome === "failed" && result?.exitCode === 1
          && result.signal === null && !result.spawnError) {
          const interruption = terminalScanInterruption(rows, descriptor, context.identity);
          if (interruption) {
            current.outcome = interruption; current.reason = "scanner-" + interruption;
            scannerInterrupted = true;
          }
        }
        if (current.outcome !== "completed") {
          current.reason ??= "phase-" + current.outcome; stop = true; note(current.reason);
        } else if (phase.phase === "scan") {
          verifyScanRows(rows, descriptor, context.identity);
        } else {
          required(rows.length === 0, "unexpected-preparation-record");
        }
      } catch (error) {
        current.outcome = error instanceof RunnerFailure && error.reason === "candidate-deadline-exceeded" ? "timeout" : "failed";
        current.reason = failureReason(error); stop = true; note(current.reason);
      } finally {
        const end = monotonicNow();
        if (finite(end) && finite(phaseStart) && end >= phaseStart) current.seconds = (end - phaseStart) / 1000;
        else {
          current.seconds = null; current.outcome = "failed"; current.reason = "timer-invalid";
          stop = true; note(current.reason);
        }
      }
    }
    receipt.outcome = receipt.phases.some(phase => phase.outcome === "cancelled") ? "cancelled"
      : receipt.phases.some(phase => phase.outcome === "timeout") ? "timeout"
      : stop ? "failure" : "success";
  } catch (error) {
    note(failureReason(error));
    receipt.outcome = error instanceof RunnerFailure && error.reason === "admission-blocked" ? "skipped" : "failure";
  } finally {
    receipt.bracket.finishedAt = utcNow();
    const end = monotonicNow();
    if (request.mode === "A" && receipt.outcome === "success") receipt.bracket.seconds = 0;
    else if (start !== undefined && finite(end) && end >= start) receipt.bracket.seconds = (end - start) / 1000;
    else if (start !== undefined) { receipt.outcome = "failure"; note("timer-invalid"); }
    try {
      const after = collectContext(policy, request, { sourceRoot, harnessRoot, environment });
      receipt.sourceUnchanged = same(originalContext, after);
    } catch { receipt.sourceUnchanged = false; }
    if (!receipt.sourceUnchanged) invalidate("source-context-changed");
    try {
      const finalEvidence = readEvidence(recordsPath);
      if (finalEvidence.issues.length || (evidence.file.state === "present"
        && !same(evidence.file, finalEvidence.file))) {
        invalidate("record-evidence-changed");
      }
      receipt.recordsFile = finalEvidence.file;
    } catch { invalidate("record-evidence-invalid"); }
  }
  return receipt;
}

function readAdmission(path) {
  required(lstatSync(path).isFile() && !lstatSync(path).isSymbolicLink() && lstatSync(path).size <= 1024 * 1024,
    "admission-file-invalid");
  try { return JSON.parse(readFileSync(path, "utf8")); }
  catch { throw new RunnerFailure("admission-file-invalid"); }
}

export async function main(args) {
  const [command, source, harness, admissionPath, output, ...extra] = args;
  required(command === "run" && source && harness && admissionPath && output && !extra.length, "invalid-runner-arguments");
  const sourceRoot = resolve(source), harnessRoot = resolve(harness), outputPath = resolve(output);
  const resultsDirectory = dirname(outputPath);
  mkdirSync(resultsDirectory, { recursive: true });
  let receipt;
  try {
    const policy = loadPolicy(join(harnessRoot, "scripts", "ci-quality-policy.json"));
    const request = benchmarkRequest(process.env);
    required(request.measurementVersion === 3, "runner-requires-v3");
    const admission = readAdmission(resolve(admissionPath));
    const context = collectBenchmarkContext(policy, request, { sourceRoot, harnessRoot });
    receipt = await runCandidates({ policy, request, context, admission, sourceRoot, harnessRoot, resultsDirectory });
  } catch (error) {
    receipt = { schema: "akra.ci-quality.benchmark-runner/1", outcome: "failure",
      reasons: [failureReason(error)], identity: null, context: null, selection: null, sourceUnchanged: false,
      bracket: { clock: "performance.now", startedAt: null, finishedAt: null, seconds: null }, phases: [],
      recordsFile: readRecordEvidence(join(resultsDirectory, "runs.jsonl")).file };
  }
  writeFileSync(outputPath, JSON.stringify(receipt, null, 2) + "\n");
  console.log("Benchmark candidate execution: " + receipt.outcome);
  if (receipt.outcome !== "success") process.exitCode = 1;
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try { await main(process.argv.slice(2)); }
  catch { console.error("Benchmark runner could not record its result."); process.exitCode = 1; }
}
