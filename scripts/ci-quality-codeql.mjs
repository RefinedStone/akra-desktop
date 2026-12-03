#!/usr/bin/env node
// CodeQL advisory (#3095). The pinned codeql-action creates the database, analyzes it and uploads SARIF.
// This script turns the analyze step outcome and the SARIF it wrote into a run record of the common
// quality contract (ci-quality-bench.mjs), so a missing or failed analysis is never read as "no alerts".
import { appendFileSync, existsSync, mkdirSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { RUN_SCHEMA, policyDigest, validatePolicy } from "./ci-quality-bench.mjs";

const DEFAULT_POLICY = join(dirname(fileURLToPath(import.meta.url)), "ci-quality-policy.json");
export const LANGUAGES = ["actions", "javascript-typescript", "rust"];

const findTool = (policy) => {
  const tool = policy.tools.find((entry) => entry.id === "codeql");
  if (!tool) throw new Error("the policy has no codeql entry");
  return tool;
};

const countBy = (values) => Object.fromEntries([...new Set(values)].sort()
  .map((value) => [value, values.filter((entry) => entry === value).length]));

/** Reads every .sarif file of <directory>. Returns null when there is none. */
export function readSarif(directory) {
  if (!directory || !existsSync(directory)) return null;
  const files = readdirSync(directory).filter((name) => name.endsWith(".sarif")).sort();
  if (!files.length) return null;
  return files.map((name) => JSON.parse(readFileSync(join(directory, name), "utf8")));
}

/**
 * Builds the run record. A completed analysis needs a successful step and SARIF with at least one run.
 * Coverage is "complete" only when every run reports a successful invocation without error notifications.
 */
export function summarize(tool, { language, outcome, sarif, upload }) {
  const common = { schema: RUN_SCHEMA, tool: tool.id, version: tool.version, mode: tool.mode, output: tool.output, language,
    publish: upload === "never" ? "not-attempted" : outcome === "success" ? "uploaded" : "unknown" };
  const failed = (error) => ({ ...common, execution: "failed", findings: "unknown", coverage: "unknown", error });
  if (!LANGUAGES.includes(language)) return failed(`unknown language: ${language || "missing"}`);
  if (outcome !== "success") return failed(`analyze step outcome: ${outcome || "missing"}`);
  if (sarif === null) return failed("analyze wrote no SARIF");
  const runs = sarif.flatMap((log) => (Array.isArray(log?.runs) ? log.runs : []));
  if (!runs.length || runs.some((run) => !Array.isArray(run.results))) return failed("SARIF has no runs or no results list");
  const results = runs.flatMap((run) => run.results);
  const invocations = runs.flatMap((run) => run.invocations ?? []);
  const errors = invocations.flatMap((invocation) => invocation.toolExecutionNotifications ?? [])
    .filter((note) => note.level === "error").length;
  const successful = invocations.length > 0 && invocations.every((invocation) => invocation.executionSuccessful === true);
  return {
    ...common, execution: "completed", findings: results.length ? "present" : "none",
    coverage: successful && errors === 0 ? "complete" : "partial",
    alertCount: results.length, rules: countBy(results.map((result) => result.ruleId ?? "unknown")),
    levels: countBy(results.map((result) => result.level ?? "warning")), extractionErrors: errors,
    codeqlVersion: runs[0]?.tool?.driver?.semanticVersion ?? null,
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
    let sarif;
    try { sarif = readSarif(environment.CODEQL_SARIF_DIR); } catch { sarif = undefined; }
    const record = {
      ...(sarif === undefined
        ? { schema: RUN_SCHEMA, tool: tool.id, language: environment.CODEQL_LANGUAGE, execution: "failed", findings: "unknown",
          coverage: "unknown", publish: "unknown", error: "SARIF is not JSON" }
        : summarize(tool, { language: environment.CODEQL_LANGUAGE, outcome: environment.CODEQL_OUTCOME, sarif,
          upload: environment.CODEQL_UPLOAD })),
      policyDigest: policyDigest(policy), commit: environment.CODEQL_SHA, ref: environment.GITHUB_REF,
      runId: environment.GITHUB_RUN_ID, attempt: environment.GITHUB_RUN_ATTEMPT,
    };
    const results = environment.AKRA_CI_QUALITY_RESULTS || "artifacts/ci-quality";
    mkdirSync(results, { recursive: true });
    appendFileSync(join(results, "runs.jsonl"), JSON.stringify(record) + "\n");
    const rules = Object.entries(record.rules ?? {}).map(([rule, n]) => `${rule} ${n}`).join(", ") || "none";
    const summary = [`### CodeQL ${record.language} (${tool.mode}, action ${tool.version})`, "",
      `- execution: ${record.execution}, findings: ${record.findings} (${record.alertCount ?? 0}: ${rules})`,
      `- coverage: ${record.coverage}, extraction errors: ${record.extractionErrors ?? "-"}, publish: ${record.publish}`,
      ...(record.error ? [`- error: ${record.error}`] : []), ""].join("\n");
    console.log(summary);
    if (environment.GITHUB_STEP_SUMMARY) appendFileSync(environment.GITHUB_STEP_SUMMARY, summary + "\n");
    // Advisory: alerts never fail the step. A failed analysis does.
    process.exitCode = record.execution === "completed" ? (tool.mode === "enforced" && record.findings === "present" ? 1 : 0) : 1;
  } else {
    throw new Error("usage: ci-quality-codeql.mjs <mode|record>");
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main(process.argv.slice(2));
}
