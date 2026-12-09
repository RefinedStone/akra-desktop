import assert from "node:assert/strict";
import { test } from "node:test";
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fixedSystemGit } from "./ci-quality-bench.mjs";
import { FINDINGS_EXIT, MERGE_DIFF, cleanEnvironment, gitleaksArgs, install, loadExceptions, main, resolveRange, scan, selfTest } from "./ci-quality-gitleaks.mjs";

const policy = JSON.parse(readFileSync(new URL("./ci-quality-policy.json", import.meta.url), "utf8"));
const gitleaks = policy.tools.find((tool) => tool.id === "gitleaks");

const repository = () => {
  const root = mkdtempSync(join(tmpdir(), "akra-gitleaks-test-"));
  const git = (...args) => execFileSync("git", ["-C", root, ...args], { encoding: "utf8" }).trim();
  git("init", "-q", "-b", "main");
  const commit = (name) => {
    writeFileSync(join(root, name), `${name}\n`);
    git("add", "-A");
    git("-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "commit", "-q", "-m", name);
    return git("rev-parse", "HEAD");
  };
  return { root, git, commit };
};

// A fake runTool that writes the given findings to the report path from the arguments.
const fakeRun = (findings, record = {}) => async (tool, command, args, options) => {
  if (findings !== undefined) writeFileSync(args[args.indexOf("--report-path") + 1], JSON.stringify(findings));
  return { tool: tool.id, execution: "completed", findings: findings?.length ? "present" : "none", coverage: "unverified",
    publish: "not-attempted", exitCode: findings?.length ? FINDINGS_EXIT : 0, seconds: 0.1, args, options, ...record };
};
const finding = (rule, fingerprint) => ({ RuleID: rule, File: "private/path.txt", StartLine: 3, Commit: "c".repeat(40),
  Secret: "REDACTED", Match: "REDACTED", Fingerprint: fingerprint });

test("the policy pins gitleaks, keeps it advisory and sensitive, and separates findings from tool errors", () => {
  assert.equal(gitleaks.mode, "advisory");
  assert.equal(gitleaks.output, "sensitive");
  assert.match(gitleaks.pin, /^sha256:[0-9a-f]{64}$/);
  assert.match(gitleaks.download, new RegExp(`/v${gitleaks.version}/gitleaks_${gitleaks.version}_linux_x64\\.tar\\.gz$`));
  assert.deepEqual(gitleaks.exitCodes, { clean: [0], findings: [FINDINGS_EXIT] });
  assert.notEqual(FINDINGS_EXIT, 1, "gitleaks uses exit 1 for its own errors");
});

test("arguments use the trusted config, an empty ignore path, full redaction, and the git directory as source", () => {
  const args = gitleaksArgs({ source: "/repo/.git", config: "/trusted.toml", ignoreDirectory: "/empty", report: "/r.json", logOpts: "a..b" });
  for (const flag of ["--redact=100", "--ignore-gitleaks-allow", "--no-banner"]) assert.ok(args.includes(flag), flag);
  assert.equal(args[args.indexOf("--config") + 1], "/trusted.toml");
  assert.equal(args[args.indexOf("--gitleaks-ignore-path") + 1], "/empty");
  assert.equal(args[args.indexOf("--exit-code") + 1], String(FINDINGS_EXIT));
  assert.equal(args[args.indexOf("--log-opts") + 1], "a..b");
  assert.equal(args.at(-1), "/repo/.git");
  assert.ok(!gitleaksArgs({ source: "s", config: "c", ignoreDirectory: "i", report: "r" }).includes("--log-opts"));
});

test("the tool environment has no token and no config override", () => {
  const environment = cleanEnvironment({ PATH: "/bin", GITHUB_TOKEN: "x", GH_TOKEN: "y", GITLEAKS_CONFIG: "/evil.toml",
    GITLEAKS_CONFIG_TOML: "[allowlist]", ACTIONS_RUNTIME_TOKEN: "r", GIT_DIR: "/other/.git", git_config_count: "1" });
  assert.deepEqual(environment, { PATH: "/bin" });
});

test("scanner Git child sees the same repository as the verified full-history scope", async () => {
  const first = repository(), second = repository();
  try {
    const head = first.commit("expected"), otherHead = second.commit("other");
    assert.notEqual(head, otherHead);
    const environment = { ...process.env, GIT_DIR: join(second.root, ".git"), GIT_WORK_TREE: second.root,
      GIT_CONFIG_COUNT: "1", GIT_CONFIG_KEY_0: "core.bare", GIT_CONFIG_VALUE_0: "true", git_object_directory: "/foreign" };
    const record = await scan(policy, first.root, "fixture", { environment, runToolImpl: async (tool, binary, args, options) => {
      assert.equal(Object.keys(options.env).some(key => /^GIT_/i.test(key)), false);
      const childHead = execFileSync(fixedSystemGit(), ["-C", args.at(-1), "rev-parse", "HEAD"],
        { env: options.env, encoding: "utf8" }).trim();
      assert.equal(childHead, head);
      return fakeRun([])(tool, binary, args, options);
    } });
    assert.equal(record.execution, "completed");
    assert.equal(record.coverage, "complete");
    assert.equal(record.scope.commits, 1);
  } finally { for (const repo of [first, second]) rmSync(repo.root, { recursive: true, force: true }); }
});

test("exceptions need a fingerprint, a reason and an expiry date, and an expired one fails", () => {
  const entry = { fingerprint: "c:f:rule:1", reason: "synthetic fixture", expires: "2027-01-31" };
  assert.deepEqual(loadExceptions([entry], "2026-12-03"), ["c:f:rule:1"]);
  assert.deepEqual(loadExceptions([]), []);
  assert.throws(() => loadExceptions([{ ...entry, reason: "" }], "2026-12-03"), /needs reason/);
  assert.throws(() => loadExceptions([{ ...entry, expires: "soon" }], "2026-12-03"), /YYYY-MM-DD/);
  assert.throws(() => loadExceptions([entry], "2027-02-01"), /expired/);
  assert.throws(() => loadExceptions({}), /array/);
});

test("trusted exceptions pin one historical commit, file, rule and line each", () => {
  const entries = JSON.parse(readFileSync(new URL("./ci-quality-gitleaks-exceptions.json", import.meta.url), "utf8"));
  const fingerprints = loadExceptions(entries, "2026-12-08");
  assert.equal(new Set(fingerprints).size, fingerprints.length);
  for (const fingerprint of fingerprints) assert.match(fingerprint, /^[0-9a-f]{40}:[^:]+:[a-z0-9-]+:\d+$/);
});

test("the range starts at the merge base, scans merge diffs, and fails on missing, unrelated or shallow history", () => {
  const { root, git, commit } = repository();
  const shallow = mkdtempSync(join(tmpdir(), "akra-gitleaks-shallow-"));
  try {
    const base = commit("a");
    const head = commit("b");
    git("checkout", "-q", "-b", "side", base);
    const side = commit("c");
    assert.equal(MERGE_DIFF, "--remerge-diff");
    assert.deepEqual(resolveRange(root, { base: side, head }), { logOpts: `--remerge-diff ${base}..${head}`, mergeBase: base, commits: 1 });
    assert.deepEqual(resolveRange(root, { head }), { logOpts: `--remerge-diff ${head}`, commits: 2 });
    assert.match(resolveRange(root, { base: "0".repeat(40), head }).error, /history incomplete/);
    assert.match(resolveRange(root, { base, head: "f".repeat(40) }).error, /not in the clone/);
    git("checkout", "-q", "--orphan", "other");
    const unrelated = commit("d");
    assert.match(resolveRange(root, { base: unrelated, head }).error, /no common history/);
    execFileSync("git", ["clone", "-q", "--depth", "1", "--branch", "main", `file://${root}`, join(shallow, "c")]);
    assert.match(resolveRange(join(shallow, "c"), {}).error, /full clone/);
    // A range scan on a shallow clone fails too, even when both ends are present.
    const shallowHead = execFileSync("git", ["-C", join(shallow, "c"), "rev-parse", "HEAD"], { encoding: "utf8" }).trim();
    assert.match(resolveRange(join(shallow, "c"), { base: shallowHead, head: shallowHead }).error, /full clone/);
    assert.match(resolveRange(join(shallow, "c"), { before: shallowHead, head: shallowHead }).error, /full clone/);
  } finally {
    rmSync(root, { recursive: true, force: true });
    rmSync(shallow, { recursive: true, force: true });
  }
});


test("pushes scan the exact before/head range, and force pushes or new branches scan the whole head history", () => {
  const { root, git, commit } = repository();
  try {
    const before = commit("base");
    const head = commit("head");
    const range = resolveRange(root, { before, head });
    assert.equal(range.logOpts, `${MERGE_DIFF} ${before}..${head}`);
    assert.equal(range.commits, 1);
    assert.equal(range.mode, "push-range");
    assert.equal(resolveRange(root, { before: head, head }).commits, 0);
    git("checkout", "-q", "-b", "side", before);
    const side = commit("side");
    for (const [old, reason] of [[side, "non-ancestor-before"], ["0".repeat(40), "new-branch"], ["f".repeat(40), "missing-before"]]) {
      const fallback = resolveRange(root, { before: old, head });
      assert.equal(fallback.logOpts, `${MERGE_DIFF} ${head}`);
      assert.equal(fallback.commits, 2);
      assert.equal(fallback.mode, "push-full-history");
      assert.equal(fallback.fallback, reason);
    }
    assert.match(resolveRange(root, { before: "", head }).error, /complete commit SHA/);
    assert.match(resolveRange(root, { before: "HEAD", head }).error, /complete commit SHA/);
    assert.match(resolveRange(root, { before, base: before, head }).error, /cannot be combined/);
    assert.match(resolveRange(root, { before, head: "f".repeat(40) }).error, /not in the clone/);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("a push records its chosen scope and never runs on incomplete head history", async () => {
  const { root, commit } = repository();
  try {
    const before = commit("base");
    const head = commit("head");
    const range = await scan(policy, root, "gitleaks", { before, head, runToolImpl: fakeRun([]) });
    assert.deepEqual(range.scope, { commits: 1, mergeBase: before, mode: "push-range", fallback: null });
    const full = await scan(policy, root, "gitleaks", { before: "f".repeat(40), head, runToolImpl: fakeRun([]) });
    assert.deepEqual(full.scope, { commits: 2, mergeBase: null, mode: "push-full-history", fallback: "missing-before" });
    let started = false;
    const missing = await scan(policy, root, "gitleaks", { before, head: "f".repeat(40), runToolImpl: async () => { started = true; } });
    assert.equal(missing.execution, "failed");
    assert.equal(missing.coverage, "unknown");
    assert.equal(started, false);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("scan keeps counts per rule only, applies exceptions, and runs outside the work tree", async () => {
  const { root, commit } = repository();
  try {
    const base = commit("a");
    const head = commit("b");
    const findings = [finding("github-pat", "fp-one"), finding("github-pat", "fp-two"), finding("generic-api-key", "fp-three")];
    const record = await scan(policy, root, "gitleaks", { base, head, exceptions: ["fp-three"], runToolImpl: fakeRun(findings) });
    assert.equal(record.execution, "completed");
    assert.equal(record.coverage, "complete");
    assert.equal(record.findings, "present");
    assert.deepEqual([record.findingCount, record.exceptedCount], [2, 1]);
    assert.deepEqual(record.rules, { "github-pat": 2 });
    assert.deepEqual(record.scope, { commits: 1, mergeBase: base });
    const text = JSON.stringify({ ...record, args: undefined, options: undefined });
    for (const hidden of ["private/path.txt", "fp-one", "c".repeat(40)]) assert.ok(!text.includes(hidden), hidden);
    assert.equal(record.options.env.GITHUB_TOKEN, undefined);
    assert.ok(!record.options.cwd.startsWith(root), "gitleaks must not run in the scanned work tree");
    assert.ok(record.args.at(-1).endsWith(".git"));
    const allExcepted = await scan(policy, root, "gitleaks", { base, head, exceptions: ["fp-one", "fp-two", "fp-three"], runToolImpl: fakeRun(findings) });
    assert.equal(allExcepted.findings, "none");
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("an unredacted secret, a missing report, a mismatch and an incomplete range are failures", async () => {
  const { root, commit } = repository();
  try {
    const base = commit("a");
    const head = commit("b");
    const run = (runToolImpl, range = { base, head }) => scan(policy, root, "gitleaks", { ...range, runToolImpl });
    const leaked = await run(fakeRun([{ ...finding("github-pat", "fp-one"), Secret: "not-redacted-value" }]));
    assert.equal(leaked.execution, "failed");
    assert.ok(!JSON.stringify(leaked).includes("not-redacted-value"));
    assert.equal((await run(fakeRun(undefined))).error, "gitleaks report is missing or not JSON");
    assert.equal((await run(fakeRun({}))).execution, "failed");
    assert.equal((await run(fakeRun([], { findings: "present", exitCode: FINDINGS_EXIT }))).execution, "failed");
    assert.equal((await run(fakeRun([finding("x", "f")], { findings: "none", exitCode: 0 }))).execution, "failed");
    assert.equal((await run(fakeRun([], { execution: "failed", findings: "unknown" }))).coverage, "unknown");
    let started = 0;
    const missing = await run(async () => { started += 1; }, { base: "0".repeat(40), head });
    assert.equal(missing.execution, "failed");
    assert.equal(started, 0);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("a disabled gitleaks installs and self-tests nothing", async () => {
  const disabled = { ...policy, tools: policy.tools.map((tool) => tool.id === "gitleaks" ? { ...tool, mode: "disabled" } : tool) };
  assert.equal(await install(disabled, "/nonexistent", { fetchImpl: () => { throw new Error("no download expected"); } }), null);
  assert.equal(await selfTest(disabled, "/nonexistent"), null);
});

const withResults = async (environment, action) => {
  const saved = Object.fromEntries(Object.keys(environment).map((name) => [name, process.env[name]]));
  Object.assign(process.env, environment);
  try { return await action(); } finally {
    for (const [name, value] of Object.entries(saved)) { if (value === undefined) delete process.env[name]; else process.env[name] = value; }
    process.exitCode = 0;
  }
};
const records = (directory) => readFileSync(join(directory, "runs.jsonl"), "utf8").trim().split("\n").map((line) => JSON.parse(line));

test("a scan with a missing head still writes its failed record", async () => {
  const { root, commit } = repository();
  const results = mkdtempSync(join(tmpdir(), "akra-gitleaks-results-"));
  try {
    commit("a");
    await withResults({ AKRA_CI_QUALITY_RESULTS: results }, () => main(["scan", "/nonexistent-bin", root, "--head", "f".repeat(40)]));
    const [record] = records(results);
    assert.deepEqual([record.phase, record.execution, record.commit], ["scan", "failed", null]);
    assert.match(record.error, /not in the clone/);
  } finally {
    rmSync(root, { recursive: true, force: true });
    rmSync(results, { recursive: true, force: true });
  }
});

test("install, self-test and exception failures are recorded with their phase", async () => {
  const { root, commit } = repository();
  const results = mkdtempSync(join(tmpdir(), "akra-gitleaks-results-"));
  const badExceptions = join(results, "exceptions.json");
  writeFileSync(badExceptions, JSON.stringify([{ fingerprint: "c:f:r:1", reason: "old", expires: "2000-01-01" }]));
  try {
    commit("a");
    await withResults({ AKRA_CI_QUALITY_RESULTS: results, AKRA_CI_GITLEAKS_EXCEPTIONS: badExceptions }, async () => {
      await assert.rejects(main(["self-test", join(results, "no-bin")]));
      await assert.rejects(main(["scan", "/nonexistent-bin", root]), /expired/);
    });
    const phases = records(results).map((record) => [record.phase, record.execution]);
    assert.deepEqual(phases, [["self-test", "failed"], ["exceptions", "failed"]]);
    assert.ok(!existsSync(join(results, "no-bin")));
  } finally {
    rmSync(root, { recursive: true, force: true });
    rmSync(results, { recursive: true, force: true });
  }
});
