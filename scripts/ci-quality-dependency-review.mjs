#!/usr/bin/env node
// GitHub Dependency Review, advisory (#3100). The pinned action does the API work; this script turns its
// step outcome and outputs into a run record of the common quality contract (ci-quality-bench.mjs), so a
// warn-only success is never read as a clean result.
import { appendFileSync, mkdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { RUN_SCHEMA, policyDigest, validatePolicy } from "./ci-quality-bench.mjs";

const DEFAULT_POLICY = join(dirname(fileURLToPath(import.meta.url)), "ci-quality-policy.json");
// The action's summary uses this heading when the dependency graph snapshot was incomplete.
const SNAPSHOT_WARNING_HEADING = "Snapshot Warnings";

const findTool = (policy) => {
  const tool = policy.tools.find((entry) => entry.id === "dependency-review");
  if (!tool) throw new Error("the policy has no dependency-review entry");
  return tool;
};

/** Parses one JSON-array action output. An unset output (the action did not reach that check) is null. */
const parseList = (name, text) => {
  if (text === undefined || text === null || text === "") return null;
  const value = JSON.parse(text);
  if (!Array.isArray(value)) throw new Error(`${name} is not a JSON array`);
  return value;
};

const countBy = (values) => Object.fromEntries([...new Set(values)].sort()
  .map((value) => [value, values.filter((entry) => entry === value).length]));

/**
 * Builds the run record from the action step. <outcome> is the step outcome before continue-on-error.
 * Execution, findings and coverage stay separate:
 * - a failed, cancelled or skipped step is a tool failure, never a clean result;
 * - no reported changes, or a snapshot warning, leaves coverage "unverified", not "complete".
 */
export function summarize(tool, { outcome, dependencyChanges, vulnerableChanges, invalidLicenseChanges, deniedChanges, commentContent = "" }) {
  const common = { schema: RUN_SCHEMA, tool: tool.id, version: tool.version, mode: tool.mode, output: tool.output,
    publish: "not-attempted" };
  if (outcome !== "success") {
    return { ...common, execution: "failed", findings: "unknown", coverage: "unknown", error: `action step outcome: ${outcome || "missing"}` };
  }
  let lists;
  try {
    lists = {
      changes: parseList("dependency-changes", dependencyChanges),
      vulnerable: parseList("vulnerable-changes", vulnerableChanges),
      licenses: parseList("invalid-license-changes", invalidLicenseChanges),
      denied: parseList("denied-changes", deniedChanges),
    };
  } catch (error) {
    return { ...common, execution: "failed", findings: "unknown", coverage: "unknown", error: error.message };
  }
  // The action returns before setting any output when the comparison has no changes.
  if (lists.changes === null) {
    return { ...common, execution: "completed", findings: "none", coverage: "unverified",
      note: "no dependency changes reported", changes: { added: 0, removed: 0 }, vulnerabilities: 0 };
  }
  const vulnerable = lists.vulnerable ?? [];
  const advisories = vulnerable.flatMap((change) => (change.vulnerabilities ?? []).map((vulnerability) => ({
    name: change.name, version: change.version, ecosystem: change.ecosystem, manifest: change.manifest, scope: change.scope,
    ghsa: vulnerability.advisory_ghsa_id, severity: vulnerability.severity,
  })));
  const licenses = (lists.licenses ?? []).map(({ name, version, ecosystem, license }) => ({ name, version, ecosystem, license: license ?? null }));
  const denied = (lists.denied ?? []).map(({ name, version, ecosystem }) => ({ name, version, ecosystem }));
  const total = advisories.length + licenses.length + denied.length;
  const snapshotWarning = commentContent.includes(SNAPSHOT_WARNING_HEADING);
  return {
    ...common,
    execution: "completed",
    findings: total > 0 ? "present" : "none",
    coverage: snapshotWarning ? "unverified" : "complete",
    ...(snapshotWarning ? { note: "dependency graph snapshot warning" } : {}),
    changes: { added: lists.changes.filter((change) => change.change_type === "added").length,
      removed: lists.changes.filter((change) => change.change_type === "removed").length },
    vulnerabilities: advisories.length, severities: countBy(advisories.map((entry) => entry.severity)),
    invalidLicenses: licenses.length, denied: denied.length,
    results: { advisories, licenses, denied },
  };
}

const loadPolicy = (path = process.env.AKRA_CI_QUALITY_POLICY || DEFAULT_POLICY) => validatePolicy(JSON.parse(readFileSync(path, "utf8")));

export function main(args, environment = process.env) {
  const [command] = args;
  const policy = loadPolicy();
  const tool = findTool(policy);
  if (command === "mode") {
    console.log(tool.mode);
  } else if (command === "record") {
    const record = { ...summarize(tool, {
      outcome: environment.REVIEW_OUTCOME, dependencyChanges: environment.REVIEW_DEPENDENCY_CHANGES,
      vulnerableChanges: environment.REVIEW_VULNERABLE_CHANGES, invalidLicenseChanges: environment.REVIEW_INVALID_LICENSE_CHANGES,
      deniedChanges: environment.REVIEW_DENIED_CHANGES, commentContent: environment.REVIEW_COMMENT_CONTENT,
    }), policyDigest: policyDigest(policy), baseSha: environment.REVIEW_BASE_SHA, commit: environment.REVIEW_HEAD_SHA,
    runId: environment.GITHUB_RUN_ID, attempt: environment.GITHUB_RUN_ATTEMPT };
    const results = environment.AKRA_CI_QUALITY_RESULTS || "artifacts/ci-quality";
    mkdirSync(results, { recursive: true });
    appendFileSync(join(results, "runs.jsonl"), JSON.stringify(record) + "\n");
    const severities = Object.entries(record.severities ?? {}).map(([name, n]) => `${name} ${n}`).join(", ") || "none";
    const summary = [`### Dependency Review ${tool.version} (${tool.mode})`, "",
      `- execution: ${record.execution}, findings: ${record.findings}, coverage: ${record.coverage}${record.note ? ` (${record.note})` : ""}`,
      `- changes: +${record.changes?.added ?? 0} / -${record.changes?.removed ?? 0}`,
      `- vulnerabilities: ${record.vulnerabilities ?? 0} (${severities}), invalid licenses: ${record.invalidLicenses ?? 0}, denied: ${record.denied ?? 0}`,
      ...(record.error ? [`- error: ${record.error}`] : []), ""].join("\n");
    console.log(summary);
    if (environment.GITHUB_STEP_SUMMARY) appendFileSync(environment.GITHUB_STEP_SUMMARY, summary + "\n");
    // Advisory: findings never fail the step. A tool failure does.
    process.exitCode = record.execution === "completed" ? (tool.mode === "enforced" && record.findings === "present" ? 1 : 0) : 1;
  } else {
    throw new Error("usage: ci-quality-dependency-review.mjs <mode|record>");
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main(process.argv.slice(2));
}
