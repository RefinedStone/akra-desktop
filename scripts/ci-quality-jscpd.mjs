#!/usr/bin/env node
// jscpd new-duplication check (#3106). Runs through the common quality contract (ci-quality-bench.mjs):
// pinned prebuilt binary, separate execution/findings/coverage states. The whole tree is scanned and
// compared with the base commit, so only clones that the change introduces are findings.
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { gitEnvironment, installArchive, policyDigest, prefixLines, qualityGit, runTool, workflowWarning } from "./ci-quality-bench.mjs";
import { appendRunRecord, collector, findTool as findPolicyTool, isMain, loadPolicy, reportInstall, requireArgument, selfTestBinary, stepExitCode, writeStepSummary } from "./ci-quality-cli.mjs";

// The npm package of the prebuilt binary keeps it at package/bin/jscpd.
const BINARY = join("package", "bin", "jscpd");

// Same source scope and exclusions as Sonar main sources (sonar-project.properties), so the results
// can be mapped clone by clone. Generated protocol, fixtures, build output and tests are left out.
export const SCAN_PATHS = ["src", "crates", "desktop/src", "scripts", "desktop/scripts"];
export const JSCPD_CONFIG = {
  minTokens: 70,
  minLines: 10,
  mode: "mild",
  format: ["rust", "typescript", "tsx", "javascript", "jsx"],
  ignore: ["**/*.test.*", "**/*.spec.*", "**/tests.rs", "**/tests/**",
    "desktop/src/shared/protocol/generated/**", "desktop/src/shared/kernel-protocol/generated/**",
    "**/fixtures/**", "**/target/**", "**/node_modules/**", "**/dist/**", "**/out/**", "**/coverage/**", "**/*.min.js"],
};
// The trusted config file wins over any .jscpd.json, package.json key or .jscpdignore of the scanned
// tree; --no-gitignore stops a .gitignore in the tree from hiding files. Exit 3 means "the report has
// clones", exit 0 "no clones". jscpd uses exit 1 for errors and for --fail-on-new-clones alike, so that
// flag is not used: new clones are read from the JSON report instead.
export const jscpdArgs = ({ config, output, base, paths }) => ["--config", config, "--no-gitignore", "--no-tips", "--no-colors",
  "--absolute", "--exit-code", "3", "--reporters", "json", "--output", output, "--report-name", "jscpd-report",
  "--fail-on-empty", "--baseline-from-ref", base, ...paths];

const findTool = (policy) => findPolicyTool(policy, "jscpd");

export async function install(policy, directory, options) {
  const tool = findTool(policy);
  if (tool.mode === "disabled") return null;
  if (!tool.download) throw new Error("jscpd needs a download entry");
  return installArchive({ url: tool.download, pin: tool.pin, binary: BINARY }, directory, options);
}

const git = (root, args) => qualityGit(root, args);

/** True when the commit and its tree are in the checkout. A shallow checkout without the base fails here. */
export function hasCommit(root, sha) {
  try { git(root, ["cat-file", "-e", `${sha}^{tree}`]); return true; } catch { return false; }
}

/** Scan paths that exist as real directories. A linked path could point outside the checkout. */
export function scanPaths(root) {
  // Every component is checked: a linked parent (e.g. `desktop`) could also lead outside the checkout.
  const real = (path) => existsSync(path) && !lstatSync(path).isSymbolicLink() && lstatSync(path).isDirectory();
  return SCAN_PATHS.filter((path) => path.split("/").every((_, index, parts) => real(join(root, ...parts.slice(0, index + 1)))));
}

// A real directive is a comment that starts the line: `// jscpd:ignore-start` or `/* jscpd:ignore-start */`.
// Text that only mentions the directive (descriptions, strings, this wrapper) does not match.
export const DIRECTIVE = "^[[:space:]]*(//+|/[*]+)[[:space:]]*jscpd:ignore-start([^[:alnum:]-]|$)";

/**
 * `jscpd:ignore-start` directives hide code from jscpd and cannot be turned off. Lists the directives in
 * <revision> (a commit) or in the working tree (no revision), with the same exclusions as the scan.
 */
export function ignoreMarkers(root, paths, revision) {
  if (!paths.length) return [];
  const excluded = JSCPD_CONFIG.ignore.map((pattern) => `:(glob,exclude)${pattern}`);
  let text = "";
  try {
    text = git(root, ["grep", "-n", "-I", "-E", "--no-color", "-e", DIRECTIVE, ...(revision ? [revision] : []), "--", ...paths, ...excluded]);
  } catch (error) {
    if (error.status === 1) return [];
    throw error;
  }
  return text.split("\n").filter(Boolean).map((line) => {
    const parts = line.split(":");
    const [file, number] = revision ? parts.slice(1) : parts;
    return { file, line: Number(number) };
  });
}

/** Directives the change adds: per file, the head has more than the base. Line numbers move, so files are compared by count. */
export function newMarkers(head, base) {
  const count = (markers) => markers.reduce((counts, marker) => counts.set(marker.file, (counts.get(marker.file) ?? 0) + 1), new Map());
  const before = count(base);
  const after = count(head);
  return head.filter((marker) => after.get(marker.file) > (before.get(marker.file) ?? 0));
}

/** Preserve baseline markers only across exact renames. Copies and edits still need review. */
function renamedBaselineMarkers(root, base, markers) {
  const changes = git(root, ["diff", "--name-status", "-z", "--no-ext-diff", "--no-textconv",
    "--find-renames=100%", "--diff-filter=R", base, "--"]).split("\0");
  const destinations = new Map();
  for (let index = 0; index + 2 < changes.length; index += 3) {
    if (changes[index] === "R100") destinations.set(changes[index + 1], changes[index + 2]);
  }
  return markers.map((marker) => ({ ...marker, file: destinations.get(marker.file) ?? marker.file }));
}

const isLocation = (file) => typeof file?.name === "string" && Number.isInteger(file.start) && Number.isInteger(file.end);
const isDuplicate = (item) => typeof item?.isNew === "boolean" && isLocation(item.firstFile) && isLocation(item.secondFile)
  && Number.isInteger(item.lines) && Number.isInteger(item.tokens);

/** The fields that the new-clone decision depends on. A report without them is not trusted. */
export function reportError(report) {
  if (!Array.isArray(report?.duplicates)) return "the jscpd report has no duplicates list";
  const index = report.duplicates.findIndex((item) => !isDuplicate(item));
  if (index >= 0) return `jscpd duplicate ${index} has no isNew flag, locations or sizes`;
  const total = report.statistics?.total;
  if (!Number.isInteger(total?.newClones) || !Number.isInteger(total?.clones)) return "the jscpd report has no clone counts";
  if (total.clones !== report.duplicates.length) return `jscpd counts ${total.clones} clones but lists ${report.duplicates.length}`;
  const added = report.duplicates.filter((item) => item.isNew).length;
  if (total.newClones !== added) return `jscpd counts ${total.newClones} new clones but lists ${added}`;
  return null;
}

const side = (root, file) => ({
  file: relative(root, file.name).split("\\").join("/"),
  start: file.start, end: file.end,
});

/** Flattens one jscpd duplicate to locations and sizes. The source fragment is dropped. */
export function normalize(root, duplicate) {
  return { kind: duplicate.kind, format: duplicate.format, lines: duplicate.lines, tokens: duplicate.tokens,
    isNew: duplicate.isNew, first: side(root, duplicate.firstFile), second: side(root, duplicate.secondFile) };
}

function changedRanges(root, base, file) {
  try {
    git(root, ["cat-file", "-e", `${base}:${file}`]);
    const patch = git(root, ["--literal-pathspecs", "diff", "--text", "--no-color", "--no-ext-diff",
      "--no-textconv", "--no-renames", "--word-diff=none", "--unified=0", "--inter-hunk-context=0", base, "--", file]);
    return [...patch.matchAll(/^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@/gm)]
      .map(([, start, count]) => ({ start: Number(start), count: Number(count ?? 1) }));
  } catch {
    // Keep the finding when the file is new or its base cannot be verified.
    return null;
  }
}

function newClones(root, base, reported) {
  const changes = new Map();
  const unchanged = ({ file, start, end }) => {
    if (start < 1 || end < start || file === ".." || file.startsWith("../")) return false;
    if (!changes.has(file)) changes.set(file, changedRanges(root, base, file));
    const ranges = changes.get(file);
    return ranges !== null && !ranges.some((range) => {
      // A deletion with zero new lines is anchored after start in the head.
      return range.count === 0
        ? start <= range.start && range.start < end
        : range.start <= end && range.start + range.count > start;
    });
  };
  // Neighboring edits can split a larger clone. Keep a report unless both
  // exact ranges can be mapped to unchanged, contiguous text in the base.
  return reported.filter((clone) => clone.kind !== "exact" || !unchanged(clone.first) || !unchanged(clone.second));
}

export function annotations(clones, markers) {
  const clone = (here, there, item) => workflowWarning({ file: here.file, line: here.start, column: 1,
    title: `jscpd new clone (${item.lines} lines, ${item.tokens} tokens)`,
    message: `Duplicate of ${there.file}:${there.start}-${there.end}. Lines ${here.start}-${here.end}.` });
  return [
    ...clones.flatMap((item) => [clone(item.first, item.second, item), clone(item.second, item.first, item)]),
    ...markers.map((marker) => workflowWarning({ file: marker.file, line: marker.line, column: 1, title: "jscpd ignore marker",
      message: "jscpd:ignore hides code from the duplication check. Record a reason and an expiry (#3106)." })),
  ];
}

const failed = (record, error) => ({ ...record, execution: "failed", findings: "unknown", coverage: "unknown", error });

/** Scans the source tree of <root> against <base> and returns a run record. */
export async function scan(policy, root, binary, { base, runToolImpl = runTool, write = (line) => console.log(line), environment = process.env } = {}) {
  const tool = findTool(policy);
  const empty = { tool: tool.id, execution: "failed", findings: "unknown", coverage: "unknown", publish: "not-attempted", seconds: 0 };
  if (!/^[0-9a-f]{40}$/.test(base ?? "")) return { ...empty, error: "the base must be a full commit SHA" };
  if (!hasCommit(root, base)) return { ...empty, base, error: `base commit ${base} is not in the source checkout (missing or shallow history)` };
  const paths = scanPaths(root);
  if (!paths.length) return { ...empty, base, error: "no source paths to scan" };
  const work = mkdtempSync(join(tmpdir(), "akra-jscpd-"));
  try {
    const config = join(work, "jscpd.json");
    const output = join(work, "report");
    writeFileSync(config, JSON.stringify(JSCPD_CONFIG));
    const out = collector();
    const err = collector();
    const record = await runToolImpl(tool, binary, jscpdArgs({ config, output, base, paths }),
      { stdout: out.stream, stderr: err.stream, cwd: root, env: gitEnvironment(environment) });
    // Progress lines only (reporters: json). Prefix every line so it cannot start a workflow command.
    prefixLines(out.text(), "jscpd: ", write);
    prefixLines(err.text(), "jscpd stderr: ", write);
    if (record.execution !== "completed") return { ...record, base, coverage: "unknown" };
    let report;
    try { report = JSON.parse(readFileSync(join(output, "jscpd-report.json"), "utf8")); } catch {
      return failed({ ...record, base }, "jscpd wrote no JSON report");
    }
    const invalid = reportError(report);
    if (invalid) return failed({ ...record, base }, invalid);
    // Exit 3 and a non-empty list must agree; otherwise the result is not trusted.
    if ((record.findings === "present") !== (report.duplicates.length > 0)) {
      return failed({ ...record, base }, `jscpd exit code ${record.exitCode} does not match ${report.duplicates.length} clones`);
    }
    const clones = report.duplicates.map((duplicate) => normalize(root, duplicate));
    const reportedAdded = clones.filter((clone) => clone.isNew);
    const added = newClones(root, base, reportedAdded);
    const unchangedCloneReports = reportedAdded.length - added.length;
    const total = report.statistics.total;
    // Scanner line totals cannot be split by finding when some ranges are excluded.
    let newDuplicatedLines = total.newDuplicatedLines;
    if (unchangedCloneReports > 0) newDuplicatedLines = added.length ? null : 0;
    const headMarkers = ignoreMarkers(root, paths);
    const baseMarkers = ignoreMarkers(root, paths, base);
    const markers = newMarkers(headMarkers, headMarkers.length > 0 && baseMarkers.length > 0
      ? renamedBaselineMarkers(root, base, baseMarkers) : baseMarkers);
    annotations(added, markers).forEach(write);
    return {
      ...record,
      // Findings are what the change adds: new clones and ignore markers. Clones already in the base are debt, not findings.
      findings: added.length || markers.length ? "present" : "none",
      existingIgnoreMarkers: headMarkers.length - markers.length,
      coverage: "complete",
      base, paths, newClones: added.length, existingClones: clones.length - added.length, ignoreMarkers: markers.length,
      unchangedCloneReports,
      totals: { sources: total.sources, clones: total.clones, duplicatedLines: total.duplicatedLines,
        percentage: total.percentage, newDuplicatedLines },
      // Locations and sizes only: no snippets of the scanned files.
      results: added.map(({ kind, lines, tokens, first, second }) => ({ kind, lines, tokens, first, second })),
      markers,
    };
  } finally { rmSync(work, { recursive: true, force: true }); }
}

// A function long enough for the thresholds (70 tokens, 10 lines). Each fixture renames it.
const block = (name) => `export function ${name}(items: number[], limit: number): number {
  let total = 0;
  let count = 0;
  for (const item of items) {
    if (item > limit) {
      total += item * 2;
      count += 1;
    } else {
      total -= item;
    }
  }
  const even = items.filter((value) => value % 2 === 0).map((value) => value * 3);
  const sum = even.reduce((left, right) => left + right, 0);
  return count > 0 ? total + sum / count : total - sum;
}
`;
const OTHER = "export const version = 1;\n";
const marked = (name) => `/* jscpd:ignore-start */\n${block(name)}/* jscpd:ignore-end */\n`;

// Each case: files at the base commit, file changes at the head commit (null deletes), expected result.
const CASES = {
  // A tree config, ignore file and .gitignore that would hide the new file must not apply.
  "new-clone": { base: { "src/a.ts": block("alpha"), "src/other.ts": OTHER },
    head: { "src/b.ts": block("beta"), ".jscpd.json": "{\"minTokens\":100000}\n", ".jscpdignore": "src/b.ts\n",
      ".gitignore": "src/b.ts\n", "package.json": "{\"jscpd\":{\"minTokens\":100000}}\n" },
    expect: { findings: "present", newClones: 1 } },
  "baseline-only": { base: { "src/a.ts": block("alpha"), "src/b.ts": block("beta"), "src/other.ts": OTHER },
    head: { "src/other.ts": "export const version = 2;\n" }, expect: { findings: "none", newClones: 0, existingClones: 1 } },
  "exact-rename": { base: { "src/a.ts": block("alpha"), "src/b.ts": block("beta") },
    head: { "src/a.ts": null, "src/renamed.ts": block("alpha") },
    expect: { findings: "none", newClones: 0, existingClones: 1 } },
  deleted: { base: { "src/a.ts": block("alpha"), "src/b.ts": block("beta") }, head: { "src/b.ts": null },
    expect: { findings: "none", newClones: 0, existingClones: 0 } },
  "generated-and-tests": { base: { "src/a.ts": block("alpha") },
    head: { "desktop/src/shared/protocol/generated/p.ts": block("gamma"), "src/a.test.ts": block("delta"), "src/fixtures/f.ts": block("epsilon") },
    expect: { findings: "none", newClones: 0 } },
  marker: { base: { "src/a.ts": block("alpha") }, head: { "src/b.ts": marked("beta") },
    expect: { findings: "present", newClones: 0, ignoreMarkers: 1 } },
  // A directive already in the base is existing debt; a mention of the directive in a string is not a directive.
  "existing-marker": { base: { "src/a.ts": block("alpha"), "src/b.ts": marked("beta") },
    head: { "src/other.ts": "export const note = \"use /* jscpd:ignore-start */ with a reason\";\n" },
    expect: { findings: "none", ignoreMarkers: 0, existingIgnoreMarkers: 1 } },
  "renamed-marker": { base: { "src/a.ts": block("alpha"), "src/b.ts": marked("beta") },
    head: { "src/b.ts": null, "src/new name.ts": marked("beta") },
    expect: { findings: "none", ignoreMarkers: 0, existingIgnoreMarkers: 1 } },
  "copied-marker": { base: { "src/a.ts": block("alpha"), "src/b.ts": marked("beta") },
    head: { "src/new name.ts": marked("beta") }, expect: { findings: "present", ignoreMarkers: 1, existingIgnoreMarkers: 1 } },
  "marker-moved-into-scope": { base: { "src/a.ts": block("alpha"), "src/fixtures/b.ts": marked("beta") },
    head: { "src/fixtures/b.ts": null, "src/b.ts": marked("beta") },
    expect: { findings: "present", ignoreMarkers: 1, existingIgnoreMarkers: 0 } },
  "missing-base": { base: { "src/a.ts": block("alpha") }, head: { "src/b.ts": block("beta") }, missingBase: true, expect: { execution: "failed" } },
  empty: { base: { "src/a.md": "# a\n" }, head: { "src/b.md": "# b\n" }, expect: { execution: "failed" } },
};

function commitFiles(root, files, message) {
  for (const [path, body] of Object.entries(files)) {
    const full = join(root, path);
    if (body === null) { rmSync(full, { force: true }); continue; }
    mkdirSync(dirname(full), { recursive: true });
    writeFileSync(full, body);
  }
  git(root, ["add", "-A", "-f"]);
  git(root, ["-c", "user.name=fixture", "-c", "user.email=fixture@invalid", "-c", "commit.gpgsign=false",
    "commit", "-q", "--allow-empty", "-m", message]);
  return git(root, ["rev-parse", "HEAD"]).trim();
}

/** Runs the pinned binary against git fixtures. A missed new clone, a noisy case, or an accepted bad input is a tool failure. */
export async function selfTest(policy, binary, options = {}) {
  // Same contract as install: a disabled tool is skipped, not reported as a broken tool.
  if (findTool(policy).mode === "disabled") return null;
  const directory = mkdtempSync(join(tmpdir(), "akra-jscpd-fixture-"));
  try {
    const results = {};
    for (const [name, fixture] of Object.entries(CASES)) {
      const root = join(directory, name);
      mkdirSync(root);
      git(root, ["init", "-q"]);
      const base = commitFiles(root, fixture.base, "base");
      commitFiles(root, fixture.head, "head");
      const record = await scan(policy, root, binary,
        { ...options, base: fixture.missingBase ? "0".repeat(40) : base, write: () => {} });
      results[name] = { execution: record.execution, findings: record.findings, newClones: record.newClones,
        existingClones: record.existingClones, ignoreMarkers: record.ignoreMarkers, existingIgnoreMarkers: record.existingIgnoreMarkers };
      const expected = { execution: "completed", ...fixture.expect };
      for (const [key, value] of Object.entries(expected)) {
        if (record[key] !== value) throw new Error(`self-test ${name}: expected ${key} ${value}, got ${record[key]} (${record.error ?? "no error"})`);
      }
    }
    return results;
  } finally { rmSync(directory, { recursive: true, force: true }); }
}

export async function main(args) {
  const [command, ...rest] = args;
  const policy = loadPolicy();
  const tool = findTool(policy);
  if (command === "install") {
    reportInstall(await install(policy, requireArgument(rest[0], "usage: install <directory>")), "jscpd", "jscpd");
  } else if (command === "self-test") {
    console.log(JSON.stringify(await selfTest(policy, selfTestBinary(rest[0], BINARY))));
  } else if (command === "scan") {
    const [binDirectory, root, baseArgument] = rest;
    if (!binDirectory || !root) throw new Error("usage: scan <bin-directory> <source-root> [base-sha]");
    if (tool.mode === "disabled") { console.log("jscpd is disabled in the trusted policy"); return; }
    const scanned = git(root, ["rev-parse", "HEAD"]).trim();
    // Without a base (weekly scan) the head is its own base: every clone is existing debt, none is new.
    const base = baseArgument || scanned;
    const record = { ...await scan(policy, resolve(root), join(resolve(binDirectory), BINARY), { base }),
      policyDigest: policyDigest(policy), commit: scanned, runId: process.env.GITHUB_RUN_ID, attempt: process.env.GITHUB_RUN_ATTEMPT };
    appendRunRecord(record);
    const totals = record.totals ?? {};
    const summary = [`### jscpd ${tool.version} (${tool.mode})`, "",
      `- execution: ${record.execution}, findings: ${record.findings}${record.error ? ` (${record.error})` : ""}`,
      `- new clones: ${record.newClones ?? 0}, existing clones: ${record.existingClones ?? 0}, ignore markers: ${record.ignoreMarkers ?? 0}`,
      `- base: ${record.base ?? "unknown"}, source: ${scanned}`,
      `- scope: ${(record.paths ?? []).join(", ") || "none"}; ${totals.sources ?? 0} files, duplication ${(totals.percentage ?? 0).toFixed(2)}%`,
      `- coverage: ${record.coverage}, ${(record.seconds ?? 0).toFixed(1)} s`, ""].join("\n");
    console.log(summary);
    writeStepSummary(summary);
    // Advisory: findings never fail the step. A tool failure does.
    process.exitCode = stepExitCode(tool, record);
  } else {
    throw new Error("usage: ci-quality-jscpd.mjs <install|self-test|scan>");
  }
}
if (isMain(import.meta.url)) {
  await main(process.argv.slice(2));
}
