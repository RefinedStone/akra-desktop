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

// Upstream severity order. With warn-only the action reports every severity ("low" and up); the
// enforcement threshold is a separate policy value (tool.failOnSeverity) that only counts toward "blocking".
export const SEVERITIES = ["low", "moderate", "high", "critical"];
export const COLLECT_FROM = "low";
const LICENSE_KINDS = ["forbidden", "unresolved", "unlicensed"];

/** Parses one action output. An unset output (the action did not reach that check) is null. */
const parseOutput = (name, text, check) => {
  if (text === undefined || text === null || text === "") return null;
  const value = JSON.parse(text);
  if (!check(value)) throw new Error(`${name} has an unexpected shape`);
  return value;
};
const isList = (value) => Array.isArray(value);
// v5.0.0: { unlicensed: Change[], unresolved: Change[], forbidden: Change[] }.
const isLicenseRecord = (value) => value !== null && typeof value === "object" && !Array.isArray(value)
  && LICENSE_KINDS.every((kind) => Array.isArray(value[kind]));

const countBy = (values) => Object.fromEntries([...new Set(values)].sort()
  .map((value) => [value, values.filter((entry) => entry === value).length]));
const atLeast = (severity, threshold) => SEVERITIES.indexOf(severity) >= SEVERITIES.indexOf(threshold);
const brief = ({ name, version, ecosystem }) => ({ name, version, ecosystem });

/** Structured findings from whatever outputs arrived. Missing outputs give empty lists here; callers check presence. */
function collect(tool, lists) {
  const advisories = (lists.vulnerable ?? []).flatMap((change) => (change.vulnerabilities ?? []).map((vulnerability) => ({
    name: change.name, version: change.version, ecosystem: change.ecosystem, manifest: change.manifest, scope: change.scope,
    ghsa: vulnerability.advisory_ghsa_id, severity: vulnerability.severity,
  })));
  const licenses = Object.fromEntries(LICENSE_KINDS.map((kind) => [kind,
    (lists.licenses?.[kind] ?? []).map((change) => ({ ...brief(change), license: change.license ?? null }))]));
  const denied = (lists.denied ?? []).map(brief);
  const threshold = tool.failOnSeverity ?? "high";
  // Blocking = what an enforced mode would fail on: advisories at or above the threshold, forbidden
  // licenses and denied packages. Unresolved and missing licenses are findings, not blocking.
  const blocking = advisories.filter((entry) => atLeast(entry.severity, threshold)).length
    + licenses.forbidden.length + denied.length;
  const total = advisories.length + LICENSE_KINDS.reduce((sum, kind) => sum + licenses[kind].length, 0) + denied.length;
  return {
    findings: total > 0 ? "present" : "none",
    collectFrom: COLLECT_FROM, enforceFrom: threshold, blocking,
    vulnerabilities: advisories.length, severities: countBy(advisories.map((entry) => entry.severity)),
    licenses: Object.fromEntries(LICENSE_KINDS.map((kind) => [kind, licenses[kind].length])), denied: denied.length,
    changes: { added: (lists.changes ?? []).filter((change) => change.change_type === "added").length,
      removed: (lists.changes ?? []).filter((change) => change.change_type === "removed").length },
    results: { advisories, licenses, denied },
  };
}

/**
 * Builds the run record from the action step. <outcome> is the step outcome before continue-on-error.
 * Execution, findings and coverage stay separate, and findings that arrived are never dropped:
 * - unexpected output shapes, or a missing vulnerability/license output while changes exist, are a tool failure;
 * - a failed step is a tool failure, except when the outputs are complete and unresolved licenses explain it
 *   (v5.0.0 fails the step for them even with warn-only). Another cause cannot be excluded, so coverage is unverified;
 * - no reported changes, a missing summary, or a snapshot warning leaves coverage "unverified", never "complete".
 */
export function summarize(tool, { outcome, dependencyChanges, vulnerableChanges, invalidLicenseChanges, deniedChanges, commentContent }) {
  const common = { schema: RUN_SCHEMA, tool: tool.id, version: tool.version, mode: tool.mode, output: tool.output,
    publish: "not-attempted" };
  let lists;
  try {
    lists = {
      changes: parseOutput("dependency-changes", dependencyChanges, isList),
      vulnerable: parseOutput("vulnerable-changes", vulnerableChanges, isList),
      licenses: parseOutput("invalid-license-changes", invalidLicenseChanges, isLicenseRecord),
      denied: parseOutput("denied-changes", deniedChanges, isList),
    };
  } catch (error) {
    return { ...common, execution: "failed", findings: "unknown", coverage: "unknown", error: error.message };
  }
  const collected = collect(tool, lists);
  const failed = (error) => ({ ...common, ...collected, execution: "failed",
    findings: collected.findings === "present" ? "present" : "unknown", coverage: "unknown", error });
  const missing = lists.changes === null ? []
    : [["vulnerable-changes", lists.vulnerable], ["invalid-license-changes", lists.licenses]].filter(([, value]) => value === null).map(([name]) => name);
  if (missing.length) return failed(`missing action output: ${missing.join(", ")}`);
  if (outcome !== "success") {
    const explained = outcome === "failure" && lists.changes !== null && collected.licenses.unresolved > 0;
    if (!explained) return failed(`action step outcome: ${outcome || "missing"}`);
    return { ...common, ...collected, execution: "completed", coverage: "unverified",
      note: "the action failed the step for unresolved licenses; another failure cannot be excluded" };
  }
  // The action returns before setting any output when the comparison has no changes.
  if (lists.changes === null) {
    return { ...common, ...collected, execution: "completed", coverage: "unverified", note: "no dependency changes reported" };
  }
  if (!commentContent) {
    return { ...common, ...collected, execution: "completed", coverage: "unverified", note: "summary output missing; snapshot warnings not checked" };
  }
  const snapshotWarning = commentContent.includes(SNAPSHOT_WARNING_HEADING);
  return { ...common, ...collected, execution: "completed", coverage: snapshotWarning ? "unverified" : "complete",
    ...(snapshotWarning ? { note: "dependency graph snapshot warning" } : {}) };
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
      `- vulnerabilities: ${record.vulnerabilities ?? 0} (${severities}; collected from ${record.collectFrom ?? COLLECT_FROM}, blocking from ${record.enforceFrom ?? "-"}: ${record.blocking ?? 0})`,
      `- licenses: forbidden ${record.licenses?.forbidden ?? 0}, unresolved ${record.licenses?.unresolved ?? 0}, unlicensed ${record.licenses?.unlicensed ?? 0}; denied: ${record.denied ?? 0}`,
      ...(record.error ? [`- error: ${record.error}`] : []), ""].join("\n");
    console.log(summary);
    if (environment.GITHUB_STEP_SUMMARY) appendFileSync(environment.GITHUB_STEP_SUMMARY, summary + "\n");
    // Advisory: findings never fail the step. A tool failure does. Enforced fails only on blocking findings.
    process.exitCode = record.execution === "completed" ? (tool.mode === "enforced" && record.blocking > 0 ? 1 : 0) : 1;
  } else {
    throw new Error("usage: ci-quality-dependency-review.mjs <mode|record>");
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main(process.argv.slice(2));
}
