#!/usr/bin/env node
// GitHub Dependency Review, advisory (#3100). The pinned action does the API work; this script turns its
// step outcome and outputs into a run record of the common quality contract (ci-quality-bench.mjs), so a
// warn-only success is never read as a clean result.
import { RUN_SCHEMA, compareText, policyDigest } from "./ci-quality-bench.mjs";
import { appendRunRecord, findTool as findPolicyTool, isMain, loadPolicy, stepExitCode, writeStepSummary } from "./ci-quality-cli.mjs";

// The action's summary uses this heading when the dependency graph snapshot was incomplete.
const SNAPSHOT_WARNING_HEADING = "Snapshot Warnings";

const findTool = (policy) => findPolicyTool(policy, "dependency-review");

// Upstream severity order. With warn-only the action reports every severity ("low" and up); the
// enforcement threshold is a separate policy value (tool.failOnSeverity) that only counts toward "blocking".
export const SEVERITIES = ["low", "moderate", "high", "critical"];
export const COLLECT_FROM = "low";
const LICENSE_KINDS = ["forbidden", "unresolved", "unlicensed"];

const IDENTITY_FIELDS = ["change_type", "manifest", "ecosystem", "name", "version", "package_url", "scope", "source_repository_url"];
const REQUIRED_IDENTITY = new Set(["change_type", "manifest", "ecosystem", "name", "version"]);
const IDENTITY_LIMIT_BYTES = 4096;
const CONTROL = /[\u0000-\u001f\u007f-\u009f\u2028\u2029\u202a-\u202e\u2066-\u2069]/;
const URL_QUALIFIERS = new Set(["repository_url", "download_url", "vcs_url"]);
const CREDENTIAL_QUALIFIERS = new Set([
  "token", "access_token", "auth_token", "bearer_token", "auth", "authorization",
  "password", "passwd", "secret", "client_secret", "api_key", "apikey", "private_key",
  "signature", "credential", "credentials",
]);

const omitted = (reason) => ({ value: null, reason });
const checkedText = (value) => {
  if (value === undefined || value === null) return { value: null };
  if (typeof value !== "string") return omitted("type");
  if (!value.isWellFormed()) return omitted("unicode");
  if (Buffer.byteLength(value, "utf8") > IDENTITY_LIMIT_BYTES) return omitted("too-long");
  if (CONTROL.test(value)) return omitted("control");
  return { value };
};

// Decode only for validation. Public identities retain their exact supplied spelling.
const decodedComponent = (value) => {
  if (/%(?![0-9a-f]{2})/i.test(value)) return null;
  try {
    const decoded = decodeURIComponent(value);
    return !decoded.isWellFormed() || CONTROL.test(decoded) || decoded.includes("\\") ? null : decoded;
  } catch { return null; }
};

const URL_DECODE_LIMIT = 3;
// Each view is validation-only; incomplete or deeper encoding is not a public identity.
function decodedViews(value) {
  const views = [];
  for (let depth = 0; depth <= URL_DECODE_LIMIT; depth += 1) {
    if (checkedText(value).reason || value.includes("\\")) return null;
    views.push(value);
    if (!value.includes("%")) return views;
    if (depth === URL_DECODE_LIMIT) return null;
    value = decodedComponent(value);
    if (value === null) return null;
  }
  return null;
}
const looksLikeUrl = (value) => value.includes(":/")
  || /git\+[a-z][a-z0-9+.-]*:|(?:https?|ssh|sftp|ftp|git|file|data|github|gitlab|bitbucket):/i.test(value)
  || /(?:^|\s)\/\//.test(value)
  || (value.includes("@") && value.includes(":"));

function repositoryUrl(value) {
  const views = decodedViews(value);
  return views !== null && views.every((view) => {
    if (!/^https?:\/\//i.test(view) || /\s|\\/.test(view) || view.includes("?") || view.includes("#")) return false;
    const tail = view.slice(view.indexOf("://") + 3);
    const authority = tail.split("/")[0];
    if (authority.includes("@") || looksLikeUrl(tail)) return false;
    try {
      const parsed = new URL(view);
      return ["http:", "https:"].includes(parsed.protocol) && Boolean(parsed.hostname)
        && !parsed.username && !parsed.password && parsed.pathname.replaceAll("/", "").length > 0;
    } catch { return false; }
  });
}

function checkedVersion(value) {
  const views = decodedViews(value);
  if (views === null) return omitted("unsafe-url");
  if (/^git\+https:\/\//i.test(value)) {
    const separator = value.indexOf("#");
    const repository = value.slice(4, separator < 0 ? undefined : separator);
    const revision = separator < 0 ? null : value.slice(separator + 1);
    const revisions = revision === null ? [] : decodedViews(revision);
    if (!repositoryUrl(repository) || revisions === null
      || revisions.some((view) => !view || /[\s\\?#:]/.test(view) || looksLikeUrl(view))) return omitted("unsafe-url");
    const commit = revision?.length === 40 && !/[^0-9a-f]/i.test(revision) ? revision.toLowerCase() : null;
    return { value, gitDeclaration: commit ? { source: "version", repository, commit } : null };
  }
  if (/^https?:\/\//i.test(value)) return repositoryUrl(value) ? { value } : omitted("unsafe-url");
  if (views.some(looksLikeUrl)) return omitted("unsupported-url");
  return { value };
}

function safeQualifierValue(value, urlRequired) {
  const views = decodedViews(value);
  if (views === null || views.some((view) => !view)) return false;
  const urls = views.filter(looksLikeUrl);
  if (urlRequired && !urls.length) return false;
  return urls.every((view) => /^git\+https:\/\//i.test(view)
    ? checkedVersion(view).value !== null : repositoryUrl(view));
}

function safePurlSegment(value) {
  const views = decodedViews(value);
  return views !== null && views.every((view) => view !== "" && ![".", ".."].includes(view)
    && !view.includes("/") && !looksLikeUrl(view));
}

function packageUrl(value) {
  if (!value.startsWith("pkg:") || /\s|\\/.test(value) || decodedComponent(value) === null) return false;
  const fragments = value.slice(4).split("#");
  if (fragments.length > 2) return false;
  const [location, subpath] = fragments;
  const queries = location.split("?");
  if (queries.length > 2) return false;
  const [path, query] = queries;
  const parts = path.split("/");
  if (parts.length < 2 || !/^[a-z][a-z0-9.+-]*$/.test(parts.shift())) return false;
  const last = parts.pop();
  const separator = last.lastIndexOf("@");
  const name = separator < 0 ? last : last.slice(0, separator);
  const rawVersion = separator < 0 ? null : last.slice(separator + 1);
  const version = rawVersion === null ? null : decodedComponent(rawVersion);
  if (rawVersion !== null && (decodedViews(rawVersion) === null || !version || checkedVersion(version).value === null)) return false;
  if (![...parts, name].every(safePurlSegment)) return false;
  if (query !== undefined) {
    if (!query) return false;
    const keys = new Set();
    for (const pair of query.split("&")) {
      const equals = pair.indexOf("=");
      if (equals < 1 || equals === pair.length - 1) return false;
      const key = pair.slice(0, equals);
      const normalizedKey = key.toLowerCase();
      if (!/^[a-z][a-z0-9._-]*$/i.test(key) || keys.has(normalizedKey)
        || CREDENTIAL_QUALIFIERS.has(normalizedKey)
        || !safeQualifierValue(pair.slice(equals + 1), URL_QUALIFIERS.has(normalizedKey))) return false;
      keys.add(normalizedKey);
    }
  }
  if (subpath !== undefined && (!subpath || !subpath.split("/").every(safePurlSegment))) return false;
  return true;
}

function identity(change) {
  const result = {};
  const identityIssues = [];
  let gitDeclaration = null;
  for (const field of IDENTITY_FIELDS) {
    let checked = checkedText(change[field]);
    if (checked.value !== null) {
      if (field === "version") checked = checkedVersion(checked.value);
      else if (field === "source_repository_url" && !repositoryUrl(checked.value)) checked = omitted("unsafe-url");
      else if (field === "package_url" && !packageUrl(checked.value)) checked = omitted("unsafe-purl");
    }
    if (!checked.reason && REQUIRED_IDENTITY.has(field) && !checked.value?.trim()) checked = omitted("missing");
    if (field === "change_type" && checked.value !== null && !["added", "removed"].includes(checked.value)) {
      checked = omitted("invalid-value");
    }
    result[field] = checked.value;
    if (checked.reason) identityIssues.push({ field, reason: checked.reason });
    if (checked.gitDeclaration) gitDeclaration = checked.gitDeclaration;
  }
  return { ...result, gitDeclaration, identityIssues };
}

class ActionOutputError extends Error {
  constructor(output, reason) {
    super("invalid action output");
    this.output = output;
    this.reason = reason;
  }
}


/** Parses one action output. An unset output (the action did not reach that check) is null. */
const parseOutput = (name, text, check) => {
  if (text === undefined || text === null || text === "") return null;
  if (typeof text !== "string") throw new ActionOutputError(name, "invalid-type");
  let value;
  try { value = JSON.parse(text); } catch { throw new ActionOutputError(name, "invalid-json"); }
  if (!check(value)) throw new ActionOutputError(name, "invalid-shape");
  return value;
};
const isList = Array.isArray;
const isObject = (value) => value !== null && typeof value === "object" && !Array.isArray(value);
// Preserve independently valid license buckets if another bucket is malformed.
const isLicenseRecord = isObject;

const countBy = (values) => Object.fromEntries([...new Set(values)].sort(compareText)
  .map((value) => [value, values.filter((entry) => entry === value).length]));
const atLeast = (severity, threshold) => SEVERITIES.includes(severity) && SEVERITIES.indexOf(severity) >= SEVERITIES.indexOf(threshold);

/** Record only fixed shape errors; retain independently observed valid findings. */
function collect(tool, lists, errors) {
  const invalid = (output) => errors.add("invalid action output: " + output + " (invalid-shape)");
  const rows = (value, output) => {
    if (!Array.isArray(value)) { invalid(output); return []; }
    return value.filter((entry) => {
      if (isObject(entry)) return true;
      invalid(output);
      return false;
    });
  };
  const advisories = rows(lists.vulnerable ?? [], "vulnerable-changes").flatMap((change) =>
    rows(change.vulnerabilities, "vulnerable-changes").map((vulnerability) => {
      const severity = SEVERITIES.includes(vulnerability.severity) ? vulnerability.severity : "unknown";
      const ghsa = typeof vulnerability.advisory_ghsa_id === "string"
        && /^GHSA-[A-Za-z0-9-]{1,120}$/.test(vulnerability.advisory_ghsa_id) ? vulnerability.advisory_ghsa_id : null;
      if (severity === "unknown" || ghsa === null) invalid("vulnerable-changes");
      return { ...identity(change), ghsa, severity };
    }));
  const licenses = Object.fromEntries(LICENSE_KINDS.map((kind) => [kind,
    rows(lists.licenses === null ? [] : lists.licenses[kind], "invalid-license-changes").map((change) => {
      const license = checkedText(change.license);
      if (license.reason) invalid("invalid-license-changes");
      return { ...identity(change), license: license.value };
    })]));
  const denied = rows(lists.denied ?? [], "denied-changes").map(identity);
  const changes = rows(lists.changes ?? [], "dependency-changes").map(identity);
  const identityPartial = [...changes, ...advisories, ...Object.values(licenses).flat(), ...denied]
    .some((entry) => entry.identityIssues.length > 0);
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
    changes: { added: changes.filter((change) => change.change_type === "added").length,
      removed: changes.filter((change) => change.change_type === "removed").length },
    identityPartial,
    results: { advisories, licenses, denied, changes },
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
  const errors = new Set();
  const read = (name, text, check) => {
    try { return parseOutput(name, text, check); }
    catch (error) {
      errors.add(error instanceof ActionOutputError
        ? "invalid action output: " + error.output + " (" + error.reason + ")" : "invalid action output");
      return null;
    }
  };
  const lists = {
    changes: read("dependency-changes", dependencyChanges, isList),
    vulnerable: read("vulnerable-changes", vulnerableChanges, isList),
    licenses: read("invalid-license-changes", invalidLicenseChanges, isLicenseRecord),
    denied: read("denied-changes", deniedChanges, isList),
  };
  const collected = collect(tool, lists, errors);
  const failed = (error) => ({ ...common, ...collected, execution: "failed",
    findings: collected.findings === "present" ? "present" : "unknown", coverage: "unknown", error });
  if (errors.size) return failed([...errors].join("; "));
  const missing = lists.changes === null ? []
    : [["vulnerable-changes", lists.vulnerable], ["invalid-license-changes", lists.licenses]].filter(([, value]) => value === null).map(([name]) => name);
  if (missing.length) return failed(`missing action output: ${missing.join(", ")}`);
  if (outcome !== "success") {
    const explained = outcome === "failure" && lists.changes !== null && collected.licenses.unresolved > 0;
    if (!explained) {
      const state = !outcome ? "missing" : ["failure", "cancelled", "skipped"].includes(outcome) ? outcome : "unknown";
      return failed("action step outcome: " + state);
    }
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
  if (typeof commentContent !== "string") return failed("invalid action output: comment-content (invalid-type)");
  const snapshotWarning = commentContent.includes(SNAPSHOT_WARNING_HEADING);
  return { ...common, ...collected, execution: "completed",
    coverage: snapshotWarning || collected.identityPartial ? "unverified" : "complete",
    ...(snapshotWarning ? { note: "dependency graph snapshot warning" }
      : collected.identityPartial ? { note: "some dependency identity fields were omitted" } : {}) };
}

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
    appendRunRecord(record, environment);
    const severities = Object.entries(record.severities ?? {}).map(([name, n]) => `${name} ${n}`).join(", ") || "none";
    const summary = [`### Dependency Review ${tool.version} (${tool.mode})`, "",
      `- execution: ${record.execution}, findings: ${record.findings}, coverage: ${record.coverage}${record.note ? ` (${record.note})` : ""}`,
      `- changes: +${record.changes?.added ?? 0} / -${record.changes?.removed ?? 0}`,
      ...(record.identityPartial ? ["- dependency identity: partial (invalid fields omitted)"] : []),
      `- vulnerabilities: ${record.vulnerabilities ?? 0} (${severities}; collected from ${record.collectFrom ?? COLLECT_FROM}, blocking from ${record.enforceFrom ?? "-"}: ${record.blocking ?? 0})`,
      `- licenses: forbidden ${record.licenses?.forbidden ?? 0}, unresolved ${record.licenses?.unresolved ?? 0}, unlicensed ${record.licenses?.unlicensed ?? 0}; denied: ${record.denied ?? 0}`,
      ...(record.error ? [`- error: ${record.error}`] : []), ""].join("\n");
    console.log(summary);
    writeStepSummary(summary, environment);
    // Advisory: findings never fail the step. A tool failure does. Enforced fails only on blocking findings.
    process.exitCode = stepExitCode(tool, record, record.blocking > 0);
  } else {
    throw new Error("usage: ci-quality-dependency-review.mjs <mode|record>");
  }
}
if (isMain(import.meta.url)) {
  main(process.argv.slice(2));
}
