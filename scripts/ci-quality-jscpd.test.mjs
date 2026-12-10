import assert from "node:assert/strict";
import { test } from "node:test";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fixedSystemGit } from "./ci-quality-bench.mjs";
import { JSCPD_CONFIG, SCAN_PATHS, annotations, ignoreMarkers, install, jscpdArgs, newMarkers, normalize, scan, scanPaths, selfTest } from "./ci-quality-jscpd.mjs";

const policy = JSON.parse(readFileSync(new URL("./ci-quality-policy.json", import.meta.url), "utf8"));
const jscpd = policy.tools.find((tool) => tool.id === "jscpd");

const git = (root, ...args) => execFileSync("git", ["-C", root, ...args], { encoding: "utf8" }).trim();
// A git repository with one commit; returns its root and commit SHA.
const repository = (files = { "src/a.ts": "export const a = 1;\n" }) => {
  const root = mkdtempSync(join(tmpdir(), "akra-jscpd-test-"));
  for (const [path, body] of Object.entries(files)) {
    mkdirSync(join(root, path, ".."), { recursive: true });
    writeFileSync(join(root, path), body);
  }
  git(root, "init", "-q");
  git(root, "add", "-A");
  git(root, "-c", "user.name=t", "-c", "user.email=t@invalid", "-c", "commit.gpgsign=false", "commit", "-q", "-m", "base");
  return { root, sha: git(root, "rev-parse", "HEAD") };
};
// A jscpd duplicate, with absolute paths as --absolute writes them.
const duplicate = (root, isNew, first = "src/a.ts", second = "src/b.ts") => ({
  format: "typescript", kind: "exact", lines: 12, tokens: 90, isNew, fragment: "secret-looking snippet",
  firstFile: { name: join(root, first), start: 1, end: 12 }, secondFile: { name: join(root, second), start: 3, end: 14 },
});
// A fake runTool that writes the given report where jscpd would, then returns a record for the given exit.
const fakeRun = (report, record = {}) => async (tool, command, args, options) => {
  const output = args[args.indexOf("--output") + 1];
  if (report !== undefined) {
    mkdirSync(output, { recursive: true });
    writeFileSync(join(output, "jscpd-report.json"), typeof report === "string" ? report : JSON.stringify(report));
  }
  const present = Array.isArray(report?.duplicates) && report.duplicates.length > 0;
  return { tool: tool.id, execution: "completed", findings: present ? "present" : "none", coverage: "unverified",
    publish: "not-attempted", exitCode: present ? 3 : 0, seconds: 0.1, args, options, ...record };
};
const reportOf = (duplicates, total = {}) => ({ duplicates,
  statistics: { total: { sources: 2, clones: duplicates.length, newClones: duplicates.filter((item) => item.isNew).length, ...total } } });

test("the policy pins the prebuilt Linux binary by checksum, keeps jscpd advisory and maps exit 3 to clones", () => {
  assert.equal(jscpd.mode, "advisory");
  assert.match(jscpd.pin, /^sha256:[0-9a-f]{64}$/);
  assert.equal(jscpd.download, `https://registry.npmjs.org/jscpd-linux-x64-gnu/-/jscpd-linux-x64-gnu-${jscpd.version}.tgz`);
  assert.deepEqual(jscpd.exitCodes, { clean: [0], findings: [3] });
});

test("the arguments use the trusted config, ignore .gitignore, fail an empty scan and compare with the base", () => {
  const args = jscpdArgs({ config: "/trusted/jscpd.json", output: "/tmp/out", base: "b".repeat(40), paths: ["src"] });
  assert.deepEqual(args.slice(0, 2), ["--config", "/trusted/jscpd.json"]);
  for (const flag of ["--no-gitignore", "--fail-on-empty", "--absolute"]) assert.ok(args.includes(flag), flag);
  assert.equal(args[args.indexOf("--baseline-from-ref") + 1], "b".repeat(40));
  assert.equal(args[args.indexOf("--exit-code") + 1], "3");
  // jscpd exits 1 for errors and for --fail-on-new-clones alike, so the flag must not be used.
  assert.ok(!args.includes("--fail-on-new-clones"));
  assert.deepEqual(args.slice(-1), ["src"]);
});

test("the scan scope and exclusions follow Sonar main sources", () => {
  const properties = readFileSync(new URL("../sonar-project.properties", import.meta.url), "utf8");
  const value = (key) => properties.match(new RegExp(`^${key.replaceAll(".", "\\.")}=(.*)$`, "m"))[1].split(",");
  assert.deepEqual(SCAN_PATHS, value("sonar.sources").filter((path) => path !== ".github/workflows"));
  const sonar = value("sonar.exclusions");
  for (const pattern of JSCPD_CONFIG.ignore) assert.ok(sonar.includes(pattern), pattern);
  assert.deepEqual([JSCPD_CONFIG.minTokens, JSCPD_CONFIG.minLines], [70, 10]);
});

test("a disabled jscpd installs and self-tests nothing", async () => {
  const disabled = { ...policy, tools: policy.tools.map((tool) => tool.id === "jscpd" ? { ...tool, mode: "disabled" } : tool) };
  assert.equal(await install(disabled, "/nonexistent", { fetchImpl: () => { throw new Error("no download expected"); } }), null);
  assert.equal(await selfTest(disabled, "/nonexistent"), null);
});

test("clones become relative locations without snippets, with one annotation on each side", () => {
  const clone = normalize("/repo", duplicate("/repo", true));
  assert.deepEqual(clone, { kind: "exact", format: "typescript", lines: 12, tokens: 90, isNew: true,
    first: { file: "src/a.ts", start: 1, end: 12 }, second: { file: "src/b.ts", start: 3, end: 14 } });
  const lines = annotations([clone], [{ file: "src/c.ts", line: 4 }]);
  assert.equal(lines.length, 3);
  assert.match(lines[0], /^::warning file=src\/a.ts,line=1,col=1,title=jscpd new clone \(12 lines%2C 90 tokens\)::Duplicate of src\/b.ts:3-14/);
  assert.match(lines[1], /^::warning file=src\/b.ts,line=3,/);
  assert.match(lines[2], /^::warning file=src\/c.ts,line=4,col=1,title=jscpd ignore marker::/);
  assert.ok(lines.every((line) => !line.includes("snippet")));
});

test("scan reports only new clones as findings and keeps existing clones as a count", async () => {
  const { root, sha } = repository();
  try {
    const lines = [];
    const report = reportOf([duplicate(root, true), duplicate(root, false, "src/a.ts", "src/c.ts")], { newDuplicatedLines: 12 });
    const record = await scan(policy, root, "jscpd", { base: sha, runToolImpl: fakeRun(report), write: (line) => lines.push(line) });
    assert.equal(record.execution, "completed");
    assert.equal(record.findings, "present");
    assert.equal(record.coverage, "complete");
    assert.deepEqual([record.newClones, record.existingClones, record.ignoreMarkers], [1, 1, 0]);
    assert.deepEqual(record.results, [{ kind: "exact", lines: 12, tokens: 90,
      first: { file: "src/a.ts", start: 1, end: 12 }, second: { file: "src/b.ts", start: 3, end: 14 } }]);
    assert.ok(!JSON.stringify(record).includes("snippet"));
    assert.equal(record.options.cwd, root);
    assert.deepEqual(record.args.slice(-1), ["src"]);
    assert.equal(lines.filter((line) => line.startsWith("::warning")).length, 2);
    const clean = await scan(policy, root, "jscpd", { base: sha, runToolImpl: fakeRun(reportOf([duplicate(root, false)])), write: () => {} });
    assert.deepEqual([clean.findings, clean.newClones, clean.existingClones], ["none", 0, 1]);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("adjacent edits do not make two unchanged clone ranges new", async () => {
  const block = Array.from({ length: 12 }, (_, index) => `work(${index});`);
  const path = "src/a.ts";
  const baseLines = ["// first", ...block, "// second", ...block];
  const { root, sha } = repository({ [path]: `${baseLines.join("\n")}\n` });
  try {
    writeFileSync(join(root, path), ["// inserted", ...baseLines, "// appended", ""].join("\n"));
    const report = duplicate(root, true, path, path);
    report.firstFile.start = 3;
    report.firstFile.end = 14;
    report.secondFile.start = 16;
    report.secondFile.end = 27;
    const scanReportedClone = () => scan(policy, root, "jscpd", {
      base: sha, runToolImpl: fakeRun(reportOf([report], { newDuplicatedLines: 12 })), write: () => {},
    });
    const unchanged = await scanReportedClone();
    assert.equal(unchanged.findings, "none");
    assert.deepEqual([unchanged.newClones, unchanged.existingClones, unchanged.unchangedCloneReports], [0, 1, 1]);
    assert.equal(unchanged.totals.newDuplicatedLines, 0);
    assert.deepEqual(unchanged.results, []);

    const afterDeletion = baseLines.filter((_, index) => index !== 18);
    writeFileSync(join(root, path), ["// inserted", ...afterDeletion, "// appended", ""].join("\n"));
    report.secondFile.end -= 1;
    const changed = await scanReportedClone();
    assert.equal(changed.findings, "present");
    assert.deepEqual([changed.newClones, changed.existingClones, changed.unchangedCloneReports], [1, 0, 0]);
    assert.equal(changed.totals.newDuplicatedLines, 12);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("scanner baseline child uses the same repository as the wrapper", async () => {
  const first = repository(), second = repository({ "src/b.ts": "export const b = 2;\n" });
  try {
    assert.notEqual(first.sha, second.sha);
    const environment = { ...process.env, GIT_DIR: join(second.root, ".git"), GIT_WORK_TREE: second.root,
      GIT_CONFIG_COUNT: "1", GIT_CONFIG_KEY_0: "core.bare", GIT_CONFIG_VALUE_0: "true" };
    const record = await scan(policy, first.root, "fixture", { base: first.sha, environment, write: () => {},
      runToolImpl: async (tool, binary, args, options) => {
        assert.equal(Object.keys(options.env).some(key => /^GIT_/i.test(key)), false);
        assert.equal(execFileSync(fixedSystemGit(), ["rev-parse", "HEAD"],
          { env: options.env, cwd: options.cwd, encoding: "utf8" }).trim(), first.sha);
        return fakeRun(reportOf([]))(tool, binary, args, options);
      } });
    assert.equal(record.execution, "completed");
    assert.equal(record.coverage, "complete");
  } finally { for (const repo of [first, second]) rmSync(repo.root, { recursive: true, force: true }); }
});

test("only real ignore directives in scanned code count; mentions and excluded files do not", () => {
  const { root, sha } = repository({ "src/a.ts": "/* jscpd:ignore-start */\nx\n/* jscpd:ignore-end */\n",
    "src/b.rs": "  // jscpd:ignore-start\n", "src/c.ts": "const text = \"/* jscpd:ignore-start */\";\n/** `jscpd:ignore-start` hides code */\n",
    "src/d.ts": "// jscpd:ignore-starts-here is not the directive\n",
    "src/a.test.ts": "/* jscpd:ignore-start */\n", "docs/a.md": "jscpd:ignore-start\n" });
  try {
    const expected = [{ file: "src/a.ts", line: 1 }, { file: "src/b.rs", line: 1 }];
    assert.deepEqual(ignoreMarkers(root, ["src"]), expected);
    assert.deepEqual(ignoreMarkers(root, ["src"], sha), expected);
    assert.deepEqual(ignoreMarkers(root, []), []);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("only directives the change adds are new; moved lines in a file with the same count are not", () => {
  const base = [{ file: "src/a.ts", line: 1 }, { file: "src/b.ts", line: 5 }];
  assert.deepEqual(newMarkers([{ file: "src/a.ts", line: 9 }, { file: "src/b.ts", line: 5 }], base), []);
  assert.deepEqual(newMarkers([{ file: "src/a.ts", line: 1 }, { file: "src/a.ts", line: 20 }, { file: "src/c.ts", line: 2 }], base),
    [{ file: "src/a.ts", line: 1 }, { file: "src/a.ts", line: 20 }, { file: "src/c.ts", line: 2 }]);
});

test("scan paths with a linked component are skipped, also when the link is a parent directory", () => {
  const root = mkdtempSync(join(tmpdir(), "akra-jscpd-links-"));
  const outside = mkdtempSync(join(tmpdir(), "akra-jscpd-outside-"));
  try {
    mkdirSync(join(outside, "src"), { recursive: true });
    mkdirSync(join(outside, "scripts"), { recursive: true });
    mkdirSync(join(root, "src"));
    symlinkSync(outside, join(root, "desktop"));
    symlinkSync(join(outside, "scripts"), join(root, "scripts"));
    assert.deepEqual(scanPaths(root), ["src"]);
  } finally {
    rmSync(root, { recursive: true, force: true });
    rmSync(outside, { recursive: true, force: true });
  }
});

test("a bad or missing base, no source paths, a missing report and disagreeing counts are failures", async () => {
  const { root, sha } = repository();
  const empty = repository({ "docs/a.md": "# a\n" });
  try {
    let started = 0;
    const counting = async () => { started += 1; };
    const quiet = { runToolImpl: counting, write: () => {} };
    assert.equal((await scan(policy, root, "jscpd", { ...quiet, base: "HEAD" })).execution, "failed");
    const missing = await scan(policy, root, "jscpd", { ...quiet, base: "0".repeat(40) });
    assert.match(missing.error, /not in the source checkout/);
    assert.equal((await scan(policy, empty.root, "jscpd", { ...quiet, base: empty.sha })).error, "no source paths to scan");
    assert.equal(started, 0);
    const cases = [
      [undefined, {}, /no JSON report/],
      ["not json", {}, /no JSON report/],
      [{ statistics: {} }, {}, /no duplicates list/],
      // Exit 3 with an empty list, and exit 0 with clones: not trusted.
      [reportOf([]), { findings: "present", exitCode: 3 }, /does not match/],
      [reportOf([duplicate(root, true)]), { findings: "none", exitCode: 0 }, /does not match/],
      [reportOf([duplicate(root, true)], { newClones: 2 }), {}, /counts 2 new clones but lists 1/],
      // Missing or mistyped fields that decide "new" must not turn into existing clones.
      [reportOf([{ ...duplicate(root, true), isNew: undefined }]), {}, /no isNew flag/],
      [reportOf([{ ...duplicate(root, false), isNew: "false" }]), {}, /no isNew flag/],
      [reportOf([{ ...duplicate(root, true), secondFile: { name: "x" } }]), {}, /locations or sizes/],
      [reportOf([{ ...duplicate(root, true), tokens: undefined }]), {}, /locations or sizes/],
      [reportOf([duplicate(root, true)], { newClones: undefined }), {}, /no clone counts/],
      [{ duplicates: [duplicate(root, true)] }, {}, /no clone counts/],
      [reportOf([duplicate(root, true)], { clones: 5 }), {}, /counts 5 clones but lists 1/],
    ];
    for (const [report, record, error] of cases) {
      const result = await scan(policy, root, "jscpd", { base: sha, runToolImpl: fakeRun(report, record), write: () => {} });
      assert.equal(result.execution, "failed", String(error));
      assert.equal(result.findings, "unknown", String(error));
      assert.match(result.error, error);
    }
    const failed = await scan(policy, root, "jscpd",
      { base: sha, runToolImpl: fakeRun(undefined, { execution: "failed", findings: "unknown" }), write: () => {} });
    assert.equal(failed.coverage, "unknown");
  } finally {
    rmSync(root, { recursive: true, force: true });
    rmSync(empty.root, { recursive: true, force: true });
  }
});

test("tool output lines are prefixed so they cannot start workflow commands", async () => {
  const { root, sha } = repository();
  try {
    const lines = [];
    const run = async (tool, command, args, options) => {
      options.stdout.write("::add-mask::x\rsaved\n");
      options.stderr.write("::stop-commands::t\n");
      return fakeRun(reportOf([]))(tool, command, args, options);
    };
    await scan(policy, root, "jscpd", { base: sha, runToolImpl: run, write: (line) => lines.push(line) });
    assert.deepEqual(lines, ["jscpd: ::add-mask::x", "jscpd: saved", "jscpd stderr: ::stop-commands::t"]);
  } finally { rmSync(root, { recursive: true, force: true }); }
});
