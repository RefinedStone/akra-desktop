#!/usr/bin/env node
// zizmor offline security check for workflows (#3097). Runs through the common quality contract
// (ci-quality-bench.mjs): pinned binary, separate execution/findings/coverage states.
import { execFileSync } from "node:child_process";
import { appendFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { PassThrough } from "node:stream";
import { fileURLToPath, pathToFileURL } from "node:url";
import { installArchive, inventory, policyDigest, prefixLines, runTool, validatePolicy, workflowWarning } from "./ci-quality-bench.mjs";

const DEFAULT_POLICY = join(dirname(fileURLToPath(import.meta.url)), "ci-quality-policy.json");
// --offline: no network and no token. --no-config and --no-ignores: a config file or an inline
// `# zizmor: ignore[...]` comment in the scanned tree cannot hide findings. --strict-collection:
// a file that zizmor cannot parse fails the run instead of being skipped with a warning.
export const ZIZMOR_ARGS = ["--offline", "--no-config", "--no-ignores", "--strict-collection", "--no-progress",
  "--color", "never", "--format", "json"];

const findTool = (policy) => {
  const tool = policy.tools.find((entry) => entry.id === "zizmor");
  if (!tool) throw new Error("the policy has no zizmor entry");
  return tool;
};

/** Tool environment without any GitHub token, so an offline run cannot authenticate even by mistake. */
export function tokenFreeEnvironment(environment = process.env) {
  const copy = { ...environment };
  for (const name of ["GITHUB_TOKEN", "GH_TOKEN", "ZIZMOR_GITHUB_TOKEN", "ACTIONS_RUNTIME_TOKEN", "ACTIONS_ID_TOKEN_REQUEST_TOKEN"]) {
    delete copy[name];
  }
  return { ...copy, ZIZMOR_OFFLINE: "true" };
}

const primaryLocation = (finding) => finding.locations?.find((location) => location.symbolic?.kind === "Primary") ?? finding.locations?.[0];

/** Flattens one zizmor JSON finding to the fields that annotations and duplicate mapping need. */
export function normalize(finding) {
  const location = primaryLocation(finding);
  const key = location?.symbolic?.key?.Local ?? {};
  const start = location?.concrete?.location?.start_point ?? {};
  const row = Number.isInteger(start.row) ? start.row : 0;
  const column = Number.isInteger(start.column) ? start.column : 0;
  return {
    rule: finding.ident, severity: finding.determinations?.severity ?? "Unknown",
    confidence: finding.determinations?.confidence ?? "Unknown",
    file: key.given_path ?? key.verbatim_path ?? "unknown",
    // zizmor rows and columns start at 0; annotations start at 1.
    line: row + 1, column: column + 1,
    message: `${finding.desc ?? finding.ident}: ${location?.symbolic?.annotation ?? ""}`.trim(),
  };
}

export const annotations = (findings) => findings.map((finding) => workflowWarning({ file: finding.file, line: finding.line,
  column: finding.column, title: `zizmor ${finding.rule} (${finding.severity}/${finding.confidence})`, message: finding.message }));

export async function install(policy, directory, options) {
  const tool = findTool(policy);
  if (tool.mode === "disabled") return null;
  if (!tool.download) throw new Error("zizmor needs a download entry");
  return installArchive({ url: tool.download, pin: tool.pin, binary: "zizmor" }, directory, options);
}

const collector = () => {
  const stream = new PassThrough();
  const chunks = [];
  stream.on("data", (chunk) => chunks.push(chunk));
  return { stream, text: () => Buffer.concat(chunks).toString() };
};

/** Scans the workflow inventory of <root> and returns a run record. */
export async function scan(policy, root, binary, { runToolImpl = runTool, write = (line) => console.log(line) } = {}) {
  const tool = findTool(policy);
  const files = inventory(root);
  if (!files.length) {
    return { tool: tool.id, execution: "failed", findings: "unknown", coverage: "unknown", publish: "not-attempted",
      seconds: 0, inventory: 0, error: "no workflow or action files to scan" };
  }
  const out = collector();
  const err = collector();
  const record = await runToolImpl(tool, binary, [...ZIZMOR_ARGS, ...files],
    { stdout: out.stream, stderr: err.stream, cwd: root, env: tokenFreeEnvironment() });
  // zizmor logs progress on stderr; prefix every line so it cannot start a workflow command.
  prefixLines(err.text(), "zizmor stderr: ", write);
  let findings = [];
  if (record.execution === "completed") {
    try { findings = JSON.parse(out.text() || "[]").map(normalize); } catch {
      return { ...record, execution: "failed", findings: "unknown", coverage: "unknown", error: "zizmor output is not JSON" };
    }
    // The exit code and the JSON must agree; otherwise the result is not trusted.
    if ((record.findings === "present") !== (findings.length > 0)) {
      return { ...record, execution: "failed", findings: "unknown", coverage: "unknown",
        error: `zizmor exit code ${record.exitCode} does not match ${findings.length} JSON findings` };
    }
  }
  annotations(findings).forEach(write);
  const count = (field) => Object.fromEntries([...new Set(findings.map((finding) => finding[field]))].sort()
    .map((value) => [value, findings.filter((finding) => finding[field] === value).length]));
  return {
    ...record,
    // Offline mode: online-only audits do not run, so coverage is "offline", never "complete".
    coverage: record.execution === "completed" ? "offline" : "unknown",
    inventory: files.length, findingCount: findings.length, rules: count("rule"), severities: count("severity"),
    // Location and rule only: no snippets of the scanned files.
    results: findings.map(({ rule, severity, confidence, file, line }) => ({ rule, severity, confidence, file, line })),
  };
}

// Isolated fixtures. Each positive case must report its rule; the negative case must be clean.
// Extra files per case: a config file that disables the rule (--no-config must ignore it), and a valid
// workflow next to the broken one (without --strict-collection zizmor would skip the broken file and pass).
const EXTRA_FILES = {
  "unpinned-uses": { ".github/zizmor.yml": "rules:\n  unpinned-uses:\n    disable: true\n" },
  broken: { ".github/workflows/valid.yml": "on: push\npermissions: {}\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo ok\n" },
};
const FIXTURES = {
  "excessive-permissions": "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    permissions: write-all\n    steps:\n      - run: echo ok\n",
  "unpinned-uses": "on: push\npermissions: {}\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: some-owner/some-action@v1\n",
  "template-injection": "on: issues\npermissions: {}\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo \"${{ github.event.issue.title }}\"\n",
  // The inline ignore comment must not hide the finding (--no-ignores).
  "artipacked": "on: push\npermissions: {}\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@fbc6f3992d24b796d5a048ff273f7fcc4a7b6c09 # zizmor: ignore[artipacked]\n",
  "dangerous-triggers": "on: pull_request_target\npermissions: {}\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo ok\n",
};
const NEGATIVE = "on:\n  pull_request:\n  workflow_dispatch:\npermissions:\n  contents: read\njobs:\n  a:\n    runs-on: ubuntu-latest\n    permissions:\n      contents: read\n    steps:\n      - uses: actions/checkout@fbc6f3992d24b796d5a048ff273f7fcc4a7b6c09 # v5\n        with:\n          persist-credentials: false\n      - env:\n          TITLE: ${{ github.event.pull_request.title }}\n        run: echo \"$TITLE\"\n";
const BROKEN = "on: [push\njobs: {\n";

/** Runs the pinned binary against the fixtures. A missed rule, a noisy negative, or a skipped broken file is a tool failure. */
export async function selfTest(policy, binary, options = {}) {
  const directory = mkdtempSync(join(tmpdir(), "akra-zizmor-fixture-"));
  try {
    const results = {};
    const cases = { ...FIXTURES, negative: NEGATIVE, broken: BROKEN };
    for (const [name, body] of Object.entries(cases)) {
      const root = join(directory, name);
      mkdirSync(join(root, ".github", "workflows"), { recursive: true });
      writeFileSync(join(root, ".github", "workflows", "fixture.yml"), body);
      for (const [path, content] of Object.entries(EXTRA_FILES[name] ?? {})) writeFileSync(join(root, path), content);
      const record = await scan(policy, root, binary, { ...options, write: () => {} });
      results[name] = { execution: record.execution, findings: record.findings, rules: record.rules ?? {} };
      if (name === "broken") {
        if (record.execution === "completed") throw new Error("self-test broken: an unparsable workflow was not a tool failure");
        continue;
      }
      const expected = name === "negative" ? "none" : "present";
      if (record.execution !== "completed" || record.findings !== expected) {
        throw new Error(`self-test ${name}: expected findings ${expected}, got ${record.execution}/${record.findings}`);
      }
      if (FIXTURES[name] && !record.rules[name]) {
        throw new Error(`self-test ${name}: expected the ${name} rule, got ${Object.keys(record.rules).join(",") || "none"}`);
      }
    }
    return results;
  } finally { rmSync(directory, { recursive: true, force: true }); }
}

const loadPolicy = (path = process.env.AKRA_CI_QUALITY_POLICY || DEFAULT_POLICY) => validatePolicy(JSON.parse(readFileSync(path, "utf8")));

export async function main(args) {
  const [command, ...rest] = args;
  const policy = loadPolicy();
  const tool = findTool(policy);
  if (command === "install") {
    if (!rest[0]) throw new Error("usage: install <directory>");
    console.log(await install(policy, rest[0]) ? "installed zizmor" : "zizmor is disabled; nothing installed");
  } else if (command === "self-test") {
    if (!rest[0]) throw new Error("usage: self-test <bin-directory>");
    console.log(JSON.stringify(await selfTest(policy, join(resolve(rest[0]), "zizmor"))));
  } else if (command === "scan") {
    const [binDirectory, root] = rest;
    if (!binDirectory || !root) throw new Error("usage: scan <bin-directory> <source-root>");
    if (tool.mode === "disabled") { console.log("zizmor is disabled in the trusted policy"); return; }
    const scanned = execFileSync("git", ["-C", root, "rev-parse", "HEAD"], { encoding: "utf8" }).trim();
    const record = { ...await scan(policy, root, join(resolve(binDirectory), "zizmor")), policyDigest: policyDigest(policy),
      commit: scanned, runId: process.env.GITHUB_RUN_ID, attempt: process.env.GITHUB_RUN_ATTEMPT };
    const results = process.env.AKRA_CI_QUALITY_RESULTS || "artifacts/ci-quality";
    mkdirSync(results, { recursive: true });
    appendFileSync(join(results, "runs.jsonl"), JSON.stringify(record) + "\n");
    const rules = Object.entries(record.rules ?? {}).map(([rule, n]) => `${rule} ${n}`).join(", ") || "none";
    const summary = [`### zizmor ${tool.version} (${tool.mode}, offline)`, "",
      `- execution: ${record.execution}, findings: ${record.findings} (${record.findingCount ?? 0}: ${rules})`,
      `- coverage: ${record.coverage} (online audits do not run)`,
      `- inventory: ${record.inventory} files, ${(record.seconds ?? 0).toFixed(1)} s`, ""].join("\n");
    console.log(summary);
    if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, summary + "\n");
    // Advisory: findings never fail the step. A tool failure does.
    process.exitCode = record.execution === "completed" ? (tool.mode === "enforced" && record.findings === "present" ? 1 : 0) : 1;
  } else {
    throw new Error("usage: ci-quality-zizmor.mjs <install|self-test|scan>");
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await main(process.argv.slice(2));
}
