#!/usr/bin/env node
// CodeQL advisory (#3095): findings and diagnostic evidence are independent from execution failure.
import { RUN_SCHEMA, policyDigest } from "./ci-quality-bench.mjs";
import { appendRunRecord, findTool as findPolicyTool, isMain, loadPolicy, stepExitCode, writeStepSummary } from "./ci-quality-cli.mjs";
import { boundEvidenceRecord, readSarifEvidence, safeCodeqlVersion, sourceRootIsValid, summarizeSarifEvidence } from "./ci-quality-codeql-sarif.mjs";

export const LANGUAGES = ["actions", "javascript-typescript", "rust"];
export const readSarif = readSarifEvidence;
const findTool = (policy) => findPolicyTool(policy, "codeql");
const sha = (value) => typeof value === "string" && /^[0-9a-f]{40}$/.test(value) ? value : null;
const numericId = (value) => typeof value === "string" && /^[1-9][0-9]{0,19}$/.test(value) ? value : null;
const safeRef = (value) => typeof value === "string" && value.length <= 192
  && /^refs\/(?:heads|tags|pull)\/[A-Za-z0-9][A-Za-z0-9._/-]*$/.test(value)
  && !value.split("/").some((part) => !part || part === "." || part === "..") ? value : null;
const safeRepository = (value) => typeof value === "string" && value.length <= 160
  && /^[A-Za-z0-9][A-Za-z0-9_.-]*\/[A-Za-z0-9][A-Za-z0-9_.-]*$/.test(value) ? value : null;
const safeOutcome = (value) => ["success", "failure", "cancelled", "skipped", "timeout"].includes(value) ? value : "unknown";
const safeReceipt = (value) => typeof value === "string"
  && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(value) ? value.toLowerCase() : null;

/** The upload receipt is a UUID, never arbitrary action output. */
export function publishState({ upload, outcome, sarifId }) {
  if (upload === "never") return { uploadRequested: false, sarifId: null, publish: "not-attempted" };
  const receipt = safeReceipt(sarifId);
  return { uploadRequested: true, sarifId: receipt, publish: upload === "always" && outcome === "success" && receipt ? "succeeded" : "failed" };
}

/** Checkout outputs are compared with event expectations; this is not a SARIF VCS attestation. */
export function provenance(tool, environment) {
  const errors = [];
  const binding = (actual, expected, code) => {
    const actualSha = sha(actual), expectedSha = sha(expected);
    const matched = actualSha !== null && expectedSha !== null && actualSha === expectedSha;
    if (!matched) errors.push(code);
    return { actualSha, expectedSha, matched };
  };
  const source = binding(environment.CODEQL_SHA, environment.CODEQL_EXPECTED_SHA, "CODEQL_SOURCE_BINDING_INVALID");
  const harness = binding(environment.CODEQL_HARNESS_SHA, environment.CODEQL_EXPECTED_HARNESS_SHA, "CODEQL_HARNESS_BINDING_INVALID");
  const action = binding(environment.CODEQL_ACTION_SHA, tool.pin, "CODEQL_ACTION_BINDING_INVALID");
  if (!sourceRootIsValid(environment.CODEQL_SOURCE_ROOT)) errors.push("CODEQL_SOURCE_ROOT_INVALID");
  const repository = safeRepository(environment.GITHUB_REPOSITORY);
  const prefix = repository ? `${repository}/.github/workflows/quality-codeql.yml@` : null;
  const workflowRef = prefix && typeof environment.GITHUB_WORKFLOW_REF === "string"
    && environment.GITHUB_WORKFLOW_REF.startsWith(prefix)
    && safeRef(environment.GITHUB_WORKFLOW_REF.slice(prefix.length)) ? environment.GITHUB_WORKFLOW_REF : null;
  const event = ["pull_request", "schedule", "workflow_dispatch"].includes(environment.GITHUB_EVENT_NAME) ? environment.GITHUB_EVENT_NAME : null;
  const producer = { repository, repositoryId: numericId(environment.GITHUB_REPOSITORY_ID),
    runId: numericId(environment.GITHUB_RUN_ID), attempt: numericId(environment.GITHUB_RUN_ATTEMPT),
    event, ref: safeRef(environment.GITHUB_REF), workflowRef, workflowSha: sha(environment.GITHUB_WORKFLOW_SHA) };
  if (Object.values(producer).some((value) => value === null)) errors.push("CODEQL_PRODUCER_BINDING_INVALID");
  return { binding: "workflow-checkout", source, harness, action, producer, errors };
}

/** A failed analyze step still retains its bounded diagnostic evidence. */
export function summarize(tool, { language, outcome, sarif, upload, sarifId, seconds = null, sourceRoot } = {}) {
  const input = Array.isArray(sarif) ? { files: sarif, errors: [] } : sarif ?? { files: [], errors: ["SARIF_MISSING"] };
  const evidence = summarizeSarifEvidence(input, { language, sourceRoot });
  const errors = [...evidence.errors];
  const selectedLanguage = LANGUAGES.includes(language) ? language : "unknown";
  if (selectedLanguage === "unknown") errors.unshift("CODEQL_LANGUAGE_INVALID");
  if (outcome !== "success") errors.unshift("CODEQL_ANALYZE_NOT_SUCCESSFUL");
  const { valid, ...publicEvidence } = evidence;
  const failed = errors.length > 0 || !valid;
  return boundEvidenceRecord({
    ...publicEvidence, schema: RUN_SCHEMA, tool: "codeql", version: safeCodeqlVersion(tool.version),
    mode: ["disabled", "advisory", "enforced"].includes(tool.mode) ? tool.mode : "unknown", output: "public",
    language: selectedLanguage, analyzeOutcome: safeOutcome(outcome), ...publishState({ upload, outcome, sarifId }),
    seconds: Number.isFinite(seconds) && seconds >= 0 && seconds <= 86_400 ? seconds : null,
    execution: failed ? "failed" : "completed", findings: failed ? "unknown" : evidence.alertCount > 0 ? "present" : "none",
    coverage: failed ? "unknown" : evidence.coverage, errors: [...new Set(errors)], error: errors[0] ?? null,
  });
}

export function elapsedSeconds(startedAt, now = Date.now() / 1000) {
  const start = Number(startedAt);
  return Number.isFinite(start) && start > 0 && now >= start && now - start <= 86_400 ? Math.round((now - start) * 10) / 10 : null;
}

export function markdown(record) {
  const findings = record.findings === "unknown" ? `unknown (observed results: ${record.observedAlertCount})`
    : `${record.findings} (${record.alertCount})`;
  const observed = (value) => record.countsComplete ? value : `unknown (observed ${value})`;
  const lines = [`### CodeQL ${record.language} (${record.mode}, action ${record.version ?? "unknown"})`, "",
    `- execution: ${record.execution}, findings: ${findings}`,
    `- extraction evidence: ${record.coverage}; execution error notifications: ${observed(record.extractionErrors)}; unsuccessful runs: ${observed(record.unsuccessfulRuns)}`,
    `- diagnostics: ${record.diagnostics.count ?? "unknown"}; public locations: ${record.diagnostics.locations.length}; omitted or sampled: ${record.diagnostics.omittedLocations + record.diagnostics.sampledOutLocations}`,
    `- CLI version: ${record.codeqlVersion ?? "unknown"}; publish: ${record.publish}; job seconds: ${record.seconds ?? "unknown"}`];
  if (record.language === "rust") for (const run of record.extraction.runs) {
    const values = run.metrics;
    lines.push(`- Rust run ${run.file}/${run.run}: successfully extracted files ${values.successfullyExtractedFiles.value ?? "unknown"}; files extracted with errors or warnings ${values.filesExtractedWithErrors.value ?? "unknown"}`);
  }
  if (record.errors.length) lines.push(`- error codes: ${record.errors.join(", ")}`);
  lines.push("", "Reported metrics do not establish coverage of every repository file. Full sanitized evidence is in runs.jsonl.", "");
  return lines.join("\n");
}

function failRecord(record, code) {
  record.execution = "failed";
  record.findings = "unknown";
  record.coverage = "unknown";
  record.errors = [...new Set([...record.errors, code])];
  record.error ??= code;
}

export function main(args, environment = process.env) {
  try {
    const [command] = args;
    const policy = loadPolicy(environment.AKRA_CI_QUALITY_POLICY);
    const tool = findTool(policy);
    if (command === "mode") { console.log(tool.mode); return null; }
    if (command !== "record") throw new Error("CODEQL_COMMAND_INVALID");
    const record = summarize(tool, { language: environment.CODEQL_LANGUAGE, outcome: environment.CODEQL_OUTCOME,
      sarif: readSarifEvidence(environment.CODEQL_SARIF_DIR), upload: environment.CODEQL_UPLOAD,
      sarifId: environment.CODEQL_SARIF_ID, seconds: elapsedSeconds(environment.CODEQL_STARTED_AT), sourceRoot: environment.CODEQL_SOURCE_ROOT });
    record.provenance = provenance(tool, environment);
    for (const error of record.provenance.errors) failRecord(record, error);
    record.policyDigest = policyDigest(policy);
    record.commit = record.provenance.source.actualSha;
    record.ref = record.provenance.producer.ref;
    record.runId = record.provenance.producer.runId;
    record.attempt = record.provenance.producer.attempt;
    boundEvidenceRecord(record);
    let summary = markdown(record);
    try { writeStepSummary(summary, environment); } catch {
      failRecord(record, "CODEQL_SUMMARY_WRITE_FAILED");
      summary = markdown(record);
    }
    try { appendRunRecord(record, environment); } catch {
      failRecord(record, "CODEQL_RECORD_WRITE_FAILED");
      summary = markdown(record);
    }
    console.log(summary);
    // Advisory findings alone do not fail this recorder. GitHub's separate code scanning check is unchanged.
    process.exitCode = stepExitCode(tool, record);
    return record;
  } catch {
    console.error("CODEQL_RECORDER_FAILED");
    process.exitCode = 1;
    return null;
  }
}
if (isMain(import.meta.url)) main(process.argv.slice(2));
