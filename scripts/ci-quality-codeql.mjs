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

// Code-unit order: deterministic for rule IDs and levels on every platform and locale.
const byCodeUnit = (left, right) => (left < right ? -1 : left > right ? 1 : 0);
const countBy = (values) => Object.fromEntries([...new Set(values)].sort(byCodeUnit)
  .map((value) => [value, values.filter((entry) => entry === value).length]));
const isObject = (value) => value !== null && typeof value === "object" && !Array.isArray(value);

/** Reads every .sarif file of <directory> as [{ name, log }]. Returns null when there is none; throws on bad JSON. */
export function readSarif(directory) {
  if (!directory || !existsSync(directory)) return null;
  const files = readdirSync(directory).filter((name) => name.endsWith(".sarif")).sort(byCodeUnit);
  if (!files.length) return null;
  return files.map((name) => ({ name, log: JSON.parse(readFileSync(join(directory, name), "utf8")) }));
}

/**
 * Checks the structure of every file and every run. Returns an error text, or null when each file has
 * at least one run and each run has a results list and at least one invocation with a boolean executionSuccessful.
 */
function structureError(files) {
  for (const { name, log } of files) {
    if (!isObject(log) || !Array.isArray(log.runs) || !log.runs.length) return `${name}: no runs`;
    for (const [index, run] of log.runs.entries()) {
      if (!isObject(run) || !Array.isArray(run.results)) return `${name} run ${index}: no results list`;
      const invocations = run.invocations;
      if (!Array.isArray(invocations) || !invocations.length) return `${name} run ${index}: no invocation`;
      if (invocations.some((invocation) => typeof invocation?.executionSuccessful !== "boolean")) {
        return `${name} run ${index}: invocation without executionSuccessful`;
      }
    }
  }
  return null;
}

/**
 * Upload state from the action's own receipt. `never` (fork, Dependabot) is not attempted. A requested
 * upload counts as succeeded only when the action returned a sarif-id; it waits for processing by default,
 * so a processing error fails the analyze step.
 */
export function publishState({ upload, outcome, sarifId }) {
  if (upload === "never") return { uploadRequested: false, sarifId: null, publish: "not-attempted" };
  const receipt = typeof sarifId === "string" && sarifId.trim() ? sarifId.trim() : null;
  return { uploadRequested: true, sarifId: receipt, publish: outcome === "success" && receipt ? "succeeded" : "failed" };
}

/**
 * Builds the run record. Execution (did CodeQL run and write a valid SARIF per file and run) is separate from
 * extraction completeness (did every run succeed without error notifications): the second is `coverage`.
 */
export function summarize(tool, { language, outcome, sarif, upload, sarifId, seconds = null }) {
  const common = { schema: RUN_SCHEMA, tool: tool.id, version: tool.version, mode: tool.mode, output: tool.output, language,
    ...publishState({ upload, outcome, sarifId }), seconds };
  const failed = (error) => ({ ...common, execution: "failed", findings: "unknown", coverage: "unknown", error });
  if (!LANGUAGES.includes(language)) return failed(`unknown language: ${language || "missing"}`);
  if (outcome !== "success") return failed(`analyze step outcome: ${outcome || "missing"}`);
  if (sarif === null) return failed("analyze wrote no SARIF");
  const error = structureError(sarif);
  if (error) return failed(`SARIF structure: ${error}`);
  const runs = sarif.flatMap(({ log }) => log.runs);
  const results = runs.flatMap((run) => run.results);
  const invocations = runs.flatMap((run) => run.invocations);
  const extractionErrors = invocations.flatMap((invocation) => invocation.toolExecutionNotifications ?? [])
    .filter((note) => note?.level === "error").length;
  const unsuccessfulRuns = runs.filter((run) => run.invocations.some((invocation) => invocation.executionSuccessful !== true)).length;
  return {
    ...common, execution: "completed", findings: results.length ? "present" : "none",
    coverage: unsuccessfulRuns === 0 && extractionErrors === 0 ? "complete" : "partial",
    sarifFiles: sarif.length, runCount: runs.length, unsuccessfulRuns, extractionErrors,
    alertCount: results.length, rules: countBy(results.map((result) => result.ruleId ?? "unknown")),
    levels: countBy(results.map((result) => result.level ?? "warning")),
    codeqlVersion: runs[0]?.tool?.driver?.semanticVersion ?? null,
  };
}

/** Seconds since the job's start mark (epoch seconds), or null when the mark is missing. */
export function elapsedSeconds(startedAt, now = Date.now() / 1000) {
  const start = Number(startedAt);
  return Number.isFinite(start) && start > 0 && now >= start ? Math.round((now - start) * 10) / 10 : null;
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
    const input = { language: environment.CODEQL_LANGUAGE, outcome: environment.CODEQL_OUTCOME, upload: environment.CODEQL_UPLOAD,
      sarifId: environment.CODEQL_SARIF_ID, seconds: elapsedSeconds(environment.CODEQL_STARTED_AT) };
    const summarized = sarif === undefined
      ? { ...summarize(tool, { ...input, sarif: null }), error: "SARIF is not JSON" }
      : summarize(tool, { ...input, sarif });
    const record = { ...summarized, policyDigest: policyDigest(policy), commit: environment.CODEQL_SHA, ref: environment.GITHUB_REF,
      runId: environment.GITHUB_RUN_ID, attempt: environment.GITHUB_RUN_ATTEMPT };
    const results = environment.AKRA_CI_QUALITY_RESULTS || "artifacts/ci-quality";
    mkdirSync(results, { recursive: true });
    appendFileSync(join(results, "runs.jsonl"), JSON.stringify(record) + "\n");
    const rules = Object.entries(record.rules ?? {}).map(([rule, n]) => `${rule} ${n}`).join(", ") || "none";
    const summary = [`### CodeQL ${record.language} (${tool.mode}, action ${tool.version})`, "",
      `- execution: ${record.execution}, findings: ${record.findings} (${record.alertCount ?? 0}: ${rules})`,
      `- coverage: ${record.coverage}, extraction errors: ${record.extractionErrors ?? "-"}, unsuccessful runs: ${record.unsuccessfulRuns ?? "-"}`,
      `- publish: ${record.publish}${record.sarifId ? ` (sarif-id ${record.sarifId})` : ""}, job seconds: ${record.seconds ?? "-"}`,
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
