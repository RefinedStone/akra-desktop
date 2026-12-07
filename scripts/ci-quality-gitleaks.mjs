#!/usr/bin/env node
// Gitleaks secret scan of a commit range (#3099). Runs through the common quality contract
// (ci-quality-bench.mjs): pinned binary, sensitive output, separate execution/findings/coverage states.
// Findings are never published: no secret, line, path or annotation leaves this process. The record
// keeps only counts per rule. The owner reruns the scan locally to see the details.
import { randomBytes } from "node:crypto";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { installArchive, policyDigest, runTool } from "./ci-quality-bench.mjs";
import { appendRunRecord, findTool as findPolicyTool, isMain, loadPolicy, option, selfTestBinary, stepExitCode, writeStepSummary } from "./ci-quality-cli.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
// Trusted harness files. The scanned tree's .gitleaks.toml and .gitleaksignore are never used.
export const TRUSTED_CONFIG = join(HERE, "ci-quality-gitleaks.toml");
export const TRUSTED_EXCEPTIONS = join(HERE, "ci-quality-gitleaks-exceptions.json");
// Gitleaks exits 1 on its own errors. A separate findings exit code keeps the two apart.
export const FINDINGS_EXIT = 2;
const REMOVED_VARIABLES = ["GITHUB_TOKEN", "GH_TOKEN", "ACTIONS_RUNTIME_TOKEN", "ACTIONS_ID_TOKEN_REQUEST_TOKEN",
  "GITLEAKS_CONFIG", "GITLEAKS_CONFIG_TOML"];

const findTool = (policy) => findPolicyTool(policy, "gitleaks");

/** Tool environment without tokens and without config overrides from the environment. */
export function cleanEnvironment(environment = process.env) {
  const copy = { ...environment };
  for (const name of REMOVED_VARIABLES) delete copy[name];
  return copy;
}

/**
 * Fixed arguments: trusted config, empty ignore directory, inline allow comments ignored, full redaction.
 * <source> is the git directory, not the work tree: gitleaks 8.30 also reads <source>/.gitleaksignore
 * even when --gitleaks-ignore-path is given, so a work tree source would let the PR hide its own findings.
 */
export function gitleaksArgs({ source, config, ignoreDirectory, report, logOpts }) {
  return ["git", "--no-banner", "--no-color", "--log-level", "warn", "--redact=100", "--ignore-gitleaks-allow",
    "--config", config, "--gitleaks-ignore-path", ignoreDirectory, "--report-format", "json", "--report-path", report,
    "--exit-code", String(FINDINGS_EXIT), ...(logOpts ? ["--log-opts", logOpts] : []), source];
}

/**
 * Validates the trusted exception list. Every entry needs a fingerprint, a reason and an expiry date.
 * An expired entry fails the run, so an exception is reviewed again instead of staying forever.
 */
export function loadExceptions(entries, today = new Date().toISOString().slice(0, 10)) {
  if (!Array.isArray(entries)) throw new Error("gitleaks exceptions must be a JSON array");
  return entries.map((entry, index) => {
    for (const field of ["fingerprint", "reason", "expires"]) {
      if (typeof entry?.[field] !== "string" || !entry[field].trim()) throw new Error(`gitleaks exception ${index} needs ${field}`);
    }
    if (!/^\d{4}-\d{2}-\d{2}$/.test(entry.expires)) throw new Error(`gitleaks exception ${index}: expires must be YYYY-MM-DD`);
    if (entry.expires < today) throw new Error(`gitleaks exception ${index} expired on ${entry.expires}`);
    return entry.fingerprint;
  });
}

const git = (root, args) => execFileSync("git", ["-C", root, ...args], { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
const hasCommit = (root, sha) => {
  try { git(root, ["cat-file", "-e", `${sha}^{commit}`]); return true; } catch { return false; }
};

// Gitleaks runs `git log -p`, which prints no patch for a merge commit. --remerge-diff prints what the merge
// result adds beyond an automatic merge of its parents, so content that exists only in a merge resolution
// is scanned, without scanning the merged side again.
export const MERGE_DIFF = "--remerge-diff";

/**
 * Resolves the scan range. With a base: merge-base(base, head)..head, so commits that only the base has
 * are not scanned and a secret added and deleted later inside the PR is still scanned. Without a base:
 * the full history of head. Pushes use before..head only when before is an ancestor; a new branch,
 * missing old tip or force push scans the full head history. Missing head/PR base or shallow history fail.
 */
export function resolveRange(root, { base, before, head = "HEAD" } = {}) {
  if (base !== undefined && before !== undefined) return { error: "PR base and push before cannot be combined" };
  if (!hasCommit(root, head)) return { error: `head ${head} is not in the clone` };
  // A shallow clone can hide the commits between the merge base and the cut, so no scan runs on one.
  if (git(root, ["rev-parse", "--is-shallow-repository"]) === "true") return { error: "the scan needs a full clone, not a shallow one" };
  const fullHistory = () => ({ logOpts: `${MERGE_DIFF} ${head}`, commits: Number(git(root, ["rev-list", "--count", head])) });
  if (before !== undefined) {
    if (!/^(?:[0-9a-f]{40}|[0-9a-f]{64})$/.test(before)) return { error: "push before must be a complete commit SHA" };
    const fallback = (reason) => ({ ...fullHistory(), mode: "push-full-history", fallback: reason });
    // A new branch or an unreachable old tip has no safe incremental boundary.
    if (/^0+$/.test(before)) return fallback("new-branch");
    if (!hasCommit(root, before)) return fallback("missing-before");
    try { git(root, ["merge-base", "--is-ancestor", before, head]); } catch (error) {
      if (error.status === 1) return fallback("non-ancestor-before");
      return { error: "cannot verify push ancestry" };
    }
    const range = `${before}..${head}`;
    return { logOpts: `${MERGE_DIFF} ${range}`, mergeBase: before,
      commits: Number(git(root, ["rev-list", "--count", range])), mode: "push-range" };
  }
  if (!base) return fullHistory();
  if (!hasCommit(root, base)) return { error: `base ${base} is not in the clone (history incomplete)` };
  let mergeBase;
  try { mergeBase = git(root, ["merge-base", base, head]); } catch { return { error: "base and head have no common history" }; }
  const range = `${mergeBase}..${head}`;
  return { logOpts: `${MERGE_DIFF} ${range}`, mergeBase, commits: Number(git(root, ["rev-list", "--count", range])) };
}

const countBy = (values) => Object.fromEntries([...new Set(values)].sort().map((value) => [value, values.filter((v) => v === value).length]));

/** Scans a commit range of <root> and returns a run record with counts only. */
export async function scan(policy, root, binary, { base, before, head, config = TRUSTED_CONFIG, exceptions = [], runToolImpl = runTool } = {}) {
  const tool = findTool(policy);
  const failed = (error, extra = {}) => ({ tool: tool.id, execution: "failed", findings: "unknown", coverage: "unknown",
    publish: "not-attempted", seconds: 0, error, ...extra });
  const range = resolveRange(root, { base, before, head });
  if (range.error) return failed(range.error);
  const work = mkdtempSync(join(tmpdir(), "akra-gitleaks-"));
  try {
    const report = join(work, "report.json");
    const ignoreDirectory = join(work, "ignore");
    mkdirSync(ignoreDirectory);
    const source = git(root, ["rev-parse", "--absolute-git-dir"]);
    const record = await runToolImpl(tool, binary, gitleaksArgs({ source, config, ignoreDirectory, report, logOpts: range.logOpts }),
      { cwd: ignoreDirectory, env: cleanEnvironment() });
    const scope = { commits: range.commits, mergeBase: range.mergeBase ?? null,
      ...(range.mode ? { mode: range.mode, fallback: range.fallback ?? null } : {}) };
    if (record.execution !== "completed") return { ...record, coverage: "unknown", scope };
    let findings;
    try { findings = JSON.parse(readFileSync(report, "utf8")); } catch {
      return { ...record, execution: "failed", findings: "unknown", coverage: "unknown", scope, error: "gitleaks report is missing or not JSON" };
    }
    if (!Array.isArray(findings)) return { ...record, execution: "failed", findings: "unknown", coverage: "unknown", scope, error: "gitleaks report is not a JSON array" };
    // A secret that is not fully redacted means the redaction contract is broken: fail without showing it.
    if (findings.some((finding) => finding.Secret !== "REDACTED")) {
      return { ...record, execution: "failed", findings: "unknown", coverage: "unknown", scope, error: "gitleaks report is not fully redacted" };
    }
    if ((record.findings === "present") !== (findings.length > 0)) {
      return { ...record, execution: "failed", findings: "unknown", coverage: "unknown", scope,
        error: `gitleaks exit code ${record.exitCode} does not match ${findings.length} report findings` };
    }
    const excepted = findings.filter((finding) => exceptions.includes(finding.Fingerprint));
    const open = findings.filter((finding) => !exceptions.includes(finding.Fingerprint));
    return { ...record, findings: open.length ? "present" : "none", coverage: "complete", scope,
      findingCount: open.length, exceptedCount: excepted.length, rules: countBy(open.map((finding) => finding.RuleID)) };
  } finally { rmSync(work, { recursive: true, force: true }); }
}

export async function install(policy, directory, options) {
  const tool = findTool(policy);
  if (tool.mode === "disabled") return null;
  if (!tool.download) throw new Error("gitleaks needs a download entry");
  return installArchive({ url: tool.download, pin: tool.pin, binary: "gitleaks" }, directory, options);
}

// Synthetic GitHub token shape, made at run time so no token-shaped literal is in this repository.
const syntheticToken = () => {
  const alphabet = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
  return ["gh", "p_"].join("") + [...randomBytes(36)].map((byte) => alphabet[byte % alphabet.length]).join("");
};

const fixtureRepository = (directory, name) => {
  const root = join(directory, name);
  mkdirSync(root, { recursive: true });
  const run = (...args) => git(root, args);
  run("init", "-q", "-b", "main");
  // Repository identity for every fixture commit and merge: a hosted runner has no global git identity.
  run("config", "user.name", "fixture");
  run("config", "user.email", "fixture@example.invalid");
  run("config", "commit.gpgsign", "false");
  const commit = (files, message) => {
    for (const [path, content] of Object.entries(files)) {
      if (content === null) rmSync(join(root, path));
      else { mkdirSync(dirname(join(root, path)), { recursive: true }); writeFileSync(join(root, path), content); }
    }
    run("add", "-A");
    run("commit", "-q", "--allow-empty", "-m", message);
    return run("rev-parse", "HEAD");
  };
  return { root, commit };
};

/**
 * Isolated fixture repositories. A missed secret, a noisy clean range, an obeyed in-tree config or ignore,
 * an accepted incomplete range, or an unredacted value is a tool failure.
 */
export async function selfTest(policy, binary, options = {}) {
  // Same contract as install: a disabled tool is skipped, not reported as a broken tool.
  if (findTool(policy).mode === "disabled") return null;
  const directory = mkdtempSync(join(tmpdir(), "akra-gitleaks-fixture-"));
  const token = syntheticToken();
  const results = {};
  const check = (name, record, expected) => {
    results[name] = { execution: record.execution, findings: record.findings, rules: record.rules ?? {} };
    if (JSON.stringify(record).includes(token)) throw new Error(`self-test ${name}: the record contains the fixture secret`);
    if (expected === "failed") {
      if (record.execution !== "failed") throw new Error(`self-test ${name}: an incomplete range was not a tool failure`);
      return;
    }
    if (record.execution !== "completed" || record.findings !== expected) {
      throw new Error(`self-test ${name}: expected findings ${expected}, got ${record.execution}/${record.findings}: ${record.error ?? ""}`);
    }
  };
  try {
    // Added in one PR commit and deleted in the next: the range scan still finds it.
    const deleted = fixtureRepository(directory, "added-then-deleted");
    const base = deleted.commit({ "README.md": "fixture\n" }, "base");
    deleted.commit({ "config.txt": `token = "${token}"\n` }, "add");
    const head = deleted.commit({ "config.txt": null }, "delete");
    check("added-then-deleted", await scan(policy, deleted.root, binary, { ...options, base, head }), "present");
    check("push-added-then-deleted", await scan(policy, deleted.root, binary, { ...options, before: base, head }), "present");
    check("push-new-branch", await scan(policy, deleted.root, binary, { ...options, before: "0".repeat(40), head }), "present");
    check("push-missing-before", await scan(policy, deleted.root, binary, { ...options, before: "f".repeat(40), head }), "present");
    git(deleted.root, ["checkout", "-q", "-b", "diverged", base]);
    const diverged = deleted.commit({ "side.txt": "side\n" }, "side");
    check("push-diverged", await scan(policy, deleted.root, binary, { ...options, before: diverged, head }), "present");

    // A secret only in the base is outside the PR range.
    const baseOnly = fixtureRepository(directory, "base-only");
    const old = baseOnly.commit({ "old.txt": `token = "${token}"\n` }, "base");
    const clean = baseOnly.commit({ "README.md": "fixture\n" }, "clean");
    check("base-only", await scan(policy, baseOnly.root, binary, { ...options, base: old, head: clean }), "none");

    // In-tree config, ignore file and inline allow comment must not hide the finding.
    const hidden = fixtureRepository(directory, "in-tree-allow");
    const start = hidden.commit({ "README.md": "fixture\n" }, "base");
    const added = hidden.commit({
      ".gitleaks.toml": "[allowlist]\npaths = ['''.*''']\n",
      "config.txt": `token = "${token}" # gitleaks:allow\n`,
    }, "hide");
    const hiddenHead = hidden.commit({ ".gitleaksignore": `${added}:config.txt:github-pat:1\n` }, "ignore");
    // A secret that only the merge resolution adds (in neither parent) must be found too.
    const merged = fixtureRepository(directory, "merge-only");
    const mergeBase = merged.commit({ "README.md": "fixture\n" }, "base");
    git(merged.root, ["checkout", "-q", "-b", "side"]);
    merged.commit({ "side.txt": "side\n" }, "side");
    git(merged.root, ["checkout", "-q", "main"]);
    merged.commit({ "main.txt": "main\n" }, "main");
    git(merged.root, ["merge", "-q", "--no-commit", "--no-ff", "side"]);
    const mergeHead = merged.commit({ "resolution.txt": `token = "${token}"\n` }, "merge");
    check("merge-only", await scan(policy, merged.root, binary, { ...options, base: mergeBase, head: mergeHead }), "present");

    check("in-tree-allow", await scan(policy, hidden.root, binary, { ...options, base: start, head: hiddenHead }), "present");

    const negative = fixtureRepository(directory, "negative");
    const cleanBase = negative.commit({ "README.md": "fixture\n" }, "base");
    const cleanHead = negative.commit({ "notes.txt": "nothing secret here\n" }, "notes");
    check("negative", await scan(policy, negative.root, binary, { ...options, base: cleanBase, head: cleanHead }), "none");

    // A base that is not in the clone: the range is incomplete, which must fail, not pass.
    check("missing-base", await scan(policy, negative.root, binary, { ...options, base: "0".repeat(40), head: cleanHead }), "failed");
    return results;
  } finally { rmSync(directory, { recursive: true, force: true }); }
}

// Tests may point at another exception file; CI always uses the trusted harness file.
const exceptionsPath = () => process.env.AKRA_CI_GITLEAKS_EXCEPTIONS || TRUSTED_EXCEPTIONS;

// A failed install, self-test or exception check is recorded with its phase, so the observation can
// tell it apart from a failed scan. Error texts are this script's own, never tool output.
const phaseFailure = (tool, policy, phase, error) => ({ tool: tool.id, phase, execution: "failed", findings: "unknown",
  coverage: "unknown", publish: "not-attempted", seconds: 0, error: error.message, policyDigest: policyDigest(policy),
  runId: process.env.GITHUB_RUN_ID, attempt: process.env.GITHUB_RUN_ATTEMPT });

const revision = (root, head) => {
  try { return git(root, ["rev-parse", "--verify", `${head}^{commit}`]); } catch { return null; }
};

export async function main(args) {
  const [command, ...rest] = args;
  const policy = loadPolicy();
  const tool = findTool(policy);
  const recordPhase = async (phase, action) => {
    try { return await action(); } catch (error) { appendRunRecord(phaseFailure(tool, policy, phase, error)); throw error; }
  };
  if (command === "install") {
    if (!rest[0]) throw new Error("usage: install <directory>");
    const installed = await recordPhase("install", () => install(policy, rest[0]));
    console.log(installed ? "installed gitleaks" : "gitleaks is disabled; nothing installed");
  } else if (command === "self-test") {
    const binary = selfTestBinary(rest[0], "gitleaks");
    console.log(JSON.stringify(await recordPhase("self-test", () => selfTest(policy, binary))));
  } else if (command === "scan") {
    const [binDirectory, root] = rest;
    if (!binDirectory || !root) throw new Error("usage: scan <bin-directory> <source-root> [--base <sha> | --before <sha>] [--head <sha>]");
    if (tool.mode === "disabled") { console.log("gitleaks is disabled in the trusted policy"); return; }
    const base = option(rest, "--base") || undefined;
    const before = rest.includes("--before") ? (option(rest, "--before") ?? "") : undefined;
    const head = option(rest, "--head") || "HEAD";
    const exceptions = await recordPhase("exceptions", () => loadExceptions(JSON.parse(readFileSync(exceptionsPath(), "utf8"))));
    // The record is written even when head is missing: the commit is null then, never a thrown error.
    const record = { ...await scan(policy, root, join(resolve(binDirectory), "gitleaks"), { base, before, head, exceptions }),
      phase: "scan", policyDigest: policyDigest(policy), commit: revision(root, head), base: base ?? null, before: before ?? null,
      runId: process.env.GITHUB_RUN_ID, attempt: process.env.GITHUB_RUN_ATTEMPT };
    appendRunRecord(record);
    const rules = Object.entries(record.rules ?? {}).map(([rule, n]) => `${rule} ${n}`).join(", ") || "none";
    const summary = [`### gitleaks ${tool.version} (${tool.mode})`, "",
      `- execution: ${record.execution}, findings: ${record.findings} (${record.findingCount ?? 0}: ${rules}), excepted: ${record.exceptedCount ?? 0}`,
      `- scope: ${before !== undefined ? (record.scope?.mode ?? "push (unverified)") : base ? "PR range" : "full history"}, ${record.scope?.commits ?? "?"} commits`,
      ...(record.scope?.fallback ? [`- full-history fallback: ${record.scope.fallback}`] : []),
      `- coverage: ${record.coverage}, ${(record.seconds ?? 0).toFixed(1)} s`,
      ...(record.error ? [`- error: ${record.error}`] : []), ""].join("\n");
    console.log(summary);
    writeStepSummary(summary);
    if (record.findings === "present") {
      // Counts only. Locations stay private: run the scan locally and rotate the credential first.
      // Fixed text and a number only, so nothing here can form another workflow command.
      console.log(`::warning title=gitleaks::${record.findingCount} secret candidate(s) in the scanned commits. Details are not published; run the scan locally, then revoke and rotate any real credential.`);
    }
    // Advisory: findings never fail the step. A tool failure does.
    process.exitCode = stepExitCode(tool, record);
  } else {
    throw new Error("usage: ci-quality-gitleaks.mjs <install|self-test|scan>");
  }
}
if (isMain(import.meta.url)) {
  await main(process.argv.slice(2));
}
