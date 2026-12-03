#!/usr/bin/env node
// actionlint + ShellCheck correctness check for workflows (#3098). Runs through the common quality
// contract (ci-quality-bench.mjs): pinned binaries, separate execution/findings/coverage states.
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";
import { PassThrough } from "node:stream";
import { fileURLToPath, pathToFileURL } from "node:url";
import { policyDigest, runTool, validatePolicy } from "./ci-quality-bench.mjs";

const DEFAULT_POLICY = join(dirname(fileURLToPath(import.meta.url)), "ci-quality-policy.json");
const JSON_FORMAT = "{{json .}}";

/** Workflow files and local action metadata that actionlint must cover. Symbolic links are not followed. */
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
  walk(join(root, ".github", "workflows"), (name) => /\.ya?ml$/.test(name));
  walk(join(root, ".github", "actions"), (name) => /^action\.ya?ml$/.test(name));
  return files;
}

/** Converts actionlint JSON findings to GitHub warning annotations (advisory, never errors). */
export function annotations(findings) {
  const escape = (text) => String(text).replaceAll("%", "%25").replaceAll("\r", "%0D").replaceAll("\n", "%0A");
  const property = (text) => escape(text).replaceAll(":", "%3A").replaceAll(",", "%2C");
  return findings.map((finding) => `::warning file=${property(finding.filepath)},line=${finding.line},col=${finding.column},`
    + `title=${property(`actionlint ${finding.kind}`)}::${escape(finding.message)}`);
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

const findTool = (policy) => {
  const tool = policy.tools.find((entry) => entry.id === "actionlint");
  if (!tool) throw new Error("the policy has no actionlint entry");
  return tool;
};

/** Installs actionlint and its pinned ShellCheck dependency into <directory>. Linux x64 runners only. */
export async function install(policy, directory, options) {
  const tool = findTool(policy);
  if (tool.mode === "disabled") return null;
  const shellcheck = tool.dependencies?.find((entry) => entry.id === "shellcheck");
  if (!tool.download || !shellcheck?.download) throw new Error("actionlint and shellcheck need download entries");
  return {
    actionlint: await installArchive({ url: tool.download, pin: tool.pin, binary: "actionlint" }, directory, options),
    shellcheck: await installArchive({ url: shellcheck.download, pin: shellcheck.pin,
      binary: `shellcheck-v${shellcheck.version}/shellcheck` }, directory, options),
  };
}

const shellcheckVersion = (path) => {
  if (!path || !existsSync(path)) return null;
  try { return /version: (\S+)/.exec(execFileSync(path, ["--version"], { encoding: "utf8" }))?.[1] ?? null; } catch { return null; }
};

/** Prints tool stderr so that no line can start a workflow command (::warning, ::add-mask, ...). */
const safeStderr = (text, write) => text.split(/\r?\n/).filter(Boolean).forEach((line) => write(`actionlint stderr: ${line}`));

/**
 * Scans <root> and returns a run record. ShellCheck runs only when the pinned version answers;
 * otherwise the record says coverage "partial", so a passing scan never stands in for ShellCheck evidence.
 * actionlint gets an empty trusted config file, so a config file in the scanned tree cannot hide findings.
 */
export async function scan(policy, root, { actionlint, shellcheck }, { runToolImpl = runTool, write = (line) => console.log(line) } = {}) {
  const tool = findTool(policy);
  const files = inventory(root);
  const expectedShellcheck = tool.dependencies?.find((entry) => entry.id === "shellcheck")?.version ?? null;
  const shellcheckFound = shellcheckVersion(shellcheck);
  const shellcheckUsed = shellcheckFound !== null && shellcheckFound === expectedShellcheck;
  const collect = () => {
    const stream = new PassThrough();
    const chunks = [];
    stream.on("data", (chunk) => chunks.push(chunk));
    return { stream, text: () => Buffer.concat(chunks).toString() };
  };
  const out = collect();
  const err = collect();
  const configDirectory = mkdtempSync(join(tmpdir(), "akra-actionlint-config-"));
  const configFile = join(configDirectory, "actionlint.yaml");
  writeFileSync(configFile, "{}\n");
  let record;
  try {
    record = await runToolImpl(tool, actionlint, [
      "-config-file", configFile, "-format", JSON_FORMAT, "-no-color",
      `-shellcheck=${shellcheckUsed ? shellcheck : ""}`, "-pyflakes=", ...files,
    ], { stdout: out.stream, stderr: err.stream, cwd: root });
  } finally { rmSync(configDirectory, { recursive: true, force: true }); }
  safeStderr(err.text(), write);
  let findings = [];
  if (record.execution === "completed") {
    const text = out.text().trim();
    try { findings = text ? JSON.parse(text) : []; } catch {
      return { ...record, execution: "failed", findings: "unknown", coverage: "unknown", error: "actionlint output is not JSON" };
    }
    if (!Array.isArray(findings)) {
      return { ...record, execution: "failed", findings: "unknown", coverage: "unknown", error: "actionlint output is not a JSON array" };
    }
    // The exit code and the JSON must agree; otherwise the result is not trusted.
    if ((record.findings === "present") !== (findings.length > 0)) {
      return { ...record, execution: "failed", findings: "unknown", coverage: "unknown",
        error: `actionlint exit code ${record.exitCode} does not match ${findings.length} JSON findings` };
    }
  }
  annotations(findings).forEach(write);
  return {
    ...record,
    coverage: record.execution !== "completed" ? "unknown" : shellcheckUsed ? "complete" : "partial",
    inventory: files.length,
    findingCount: findings.length,
    shellcheckFindingCount: findings.filter((finding) => finding.kind === "shellcheck").length,
    kinds: [...new Set(findings.map((finding) => finding.kind))].sort(),
    shellcheck: { expected: expectedShellcheck, found: shellcheckFound, used: shellcheckUsed },
  };
}

// Isolated fixtures: each positive case must produce a finding of the expected kind, the negative case must be clean.
const EXPECTED_KIND = { "missing-needs.yml": "job-needs", "bad-expression.yml": "expression", "invalid-event.yml": "events",
  "undefined-output.yml": "expression", "shell-quoting.yml": "shellcheck" };
const FIXTURES = {
  "missing-needs.yml": "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    needs: nope\n    steps:\n      - run: echo ok\n",
  "bad-expression.yml": "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo ${{ github.no_such_context_field.x( }}\n",
  "invalid-event.yml": "on: not_an_event\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo ok\n",
  "undefined-output.yml": "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo ok\n  b:\n    runs-on: ubuntu-latest\n    needs: a\n    steps:\n      - run: echo ${{ needs.a.outputs.missing }}\n",
  "shell-quoting.yml": "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - shell: bash\n        run: |\n          for f in $(ls *.txt); do echo $f; done\n",
};
const NEGATIVE = "on:\n  push:\n  workflow_dispatch:\njobs:\n  plan:\n    runs-on: ubuntu-latest\n    outputs:\n      value: ${{ steps.s.outputs.value }}\n    steps:\n      - id: s\n        shell: bash\n        run: echo \"value=1\" >> \"$GITHUB_OUTPUT\"\n  matrix:\n    needs: plan\n    strategy:\n      matrix:\n        os: [ubuntu-latest, windows-latest]\n    runs-on: ${{ matrix.os }}\n    steps:\n      - shell: pwsh\n        run: Write-Output \"${{ needs.plan.outputs.value }}\"\n      - shell: bash\n        run: echo \"${{ matrix.os }}\"\n";

/** Runs the pinned binaries against the fixtures. A missed positive or a noisy negative is a tool failure. */
export async function selfTest(policy, binaries, options = {}) {
  const directory = mkdtempSync(join(tmpdir(), "akra-actionlint-fixture-"));
  try {
    const results = {};
    const cases = { ...FIXTURES, "negative.yml": NEGATIVE };
    for (const [name, body] of Object.entries(cases)) {
      const root = join(directory, name.replace(/\.yml$/, ""));
      mkdirSync(join(root, ".github", "workflows"), { recursive: true });
      writeFileSync(join(root, ".github", "workflows", name), body);
      const record = await scan(policy, root, binaries, { ...options, write: () => {} });
      const expected = name === "negative.yml" ? "none" : "present";
      results[name] = { expected, findings: record.findings, kinds: record.kinds };
      if (record.execution !== "completed" || record.findings !== expected) {
        throw new Error(`self-test ${name}: expected findings ${expected}, got ${record.execution}/${record.findings}`);
      }
      if (EXPECTED_KIND[name] && !record.kinds.includes(EXPECTED_KIND[name])) {
        throw new Error(`self-test ${name}: expected a ${EXPECTED_KIND[name]} finding, got ${record.kinds.join(",") || "none"}`);
      }
    }
    return results;
  } finally { rmSync(directory, { recursive: true, force: true }); }
}

const loadPolicy = (path = process.env.AKRA_CI_QUALITY_POLICY || DEFAULT_POLICY) => validatePolicy(JSON.parse(readFileSync(path, "utf8")));
const binariesFrom = (directory, policy) => {
  const shellcheck = findTool(policy).dependencies?.find((entry) => entry.id === "shellcheck");
  return { actionlint: join(directory, "actionlint"), shellcheck: join(directory, `shellcheck-v${shellcheck?.version}`, "shellcheck") };
};

export async function main(args) {
  const [command, ...rest] = args;
  const policy = loadPolicy();
  if (command === "install") {
    if (!rest[0]) throw new Error("usage: install <directory>");
    const installed = await install(policy, rest[0]);
    console.log(installed ? "installed actionlint and shellcheck" : "actionlint is disabled; nothing installed");
  } else if (command === "self-test") {
    if (!rest[0]) throw new Error("usage: self-test <bin-directory>");
    console.log(JSON.stringify(await selfTest(policy, binariesFrom(rest[0], policy))));
  } else if (command === "scan") {
    const [binDirectory, root] = rest;
    if (!binDirectory || !root) throw new Error("usage: scan <bin-directory> <source-root>");
    const tool = findTool(policy);
    if (tool.mode === "disabled") { console.log("actionlint is disabled in the trusted policy"); return; }
    // The scanned commit, not GITHUB_SHA (a merge commit or the harness revision).
    const scanned = execFileSync("git", ["-C", root, "rev-parse", "HEAD"], { encoding: "utf8" }).trim();
    const record = { ...await scan(policy, root, binariesFrom(binDirectory, policy)), policyDigest: policyDigest(policy),
      commit: scanned, runId: process.env.GITHUB_RUN_ID, attempt: process.env.GITHUB_RUN_ATTEMPT };
    const results = process.env.AKRA_CI_QUALITY_RESULTS || "artifacts/ci-quality";
    mkdirSync(results, { recursive: true });
    appendFileSync(join(results, "runs.jsonl"), JSON.stringify(record) + "\n");
    const summary = [`### actionlint ${tool.version} (${tool.mode})`, "",
      `- execution: ${record.execution}, findings: ${record.findings} (${record.findingCount}, ShellCheck ${record.shellcheckFindingCount})`,
      `- coverage: ${record.coverage} (ShellCheck expected ${record.shellcheck.expected}, found ${record.shellcheck.found ?? "none"})`,
      `- inventory: ${record.inventory} files, ${record.seconds.toFixed(1)} s`, ""].join("\n");
    console.log(summary);
    if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, summary + "\n");
    // Advisory: findings never fail the step. A tool failure or missing ShellCheck coverage does.
    process.exitCode = record.execution === "completed" && record.coverage === "complete"
      ? (tool.mode === "enforced" && record.findings === "present" ? 1 : 0) : 1;
  } else {
    throw new Error("usage: ci-quality-actionlint.mjs <install|self-test|scan>");
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await main(process.argv.slice(2));
}
