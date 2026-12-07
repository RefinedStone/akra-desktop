#!/usr/bin/env node
// Explicit administrator maintenance only. CI runs the fixture tests, never --apply.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const REPOSITORY = "RefinedStone/akra-desktop";
const REPOSITORY_ID = 1201646585;
const ADMINISTRATOR = { id: 113455892, login: "RefinedStone" };
const API_VERSION = "2026-03-10";
const ENVIRONMENT_ID = 29401290547;
const NAMES = ["Release tag immutability", "Release tag creation"];
const PREFIX = "repos/" + REPOSITORY;
const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const own = (value, key) => Object.prototype.hasOwnProperty.call(value, key);
const positiveId = value => Number.isSafeInteger(value) && value > 0;
const canonical = value => Array.isArray(value) ? value.map(canonical)
  : value !== null && typeof value === "object"
    ? Object.fromEntries(Object.keys(value).sort().map(key => [key, canonical(value[key])])) : value;
const same = (left, right) => JSON.stringify(canonical(left)) === JSON.stringify(canonical(right));
const digest = value => createHash("sha256").update(JSON.stringify(canonical(value))).digest("hex");

class PolicyError extends Error {
  constructor(code, message) { super(message); this.code = code; }
}
function requirePolicy(condition, code, message) {
  if (!condition) throw new PolicyError(code, message);
}
function exactKeys(value, keys, code) {
  requirePolicy(value !== null && typeof value === "object" && !Array.isArray(value)
    && same(Object.keys(value).sort(), [...keys].sort()), code, "Unexpected or missing policy fields.");
}
function desiredRulesets() {
  return NAMES.map((name, index) => ({
    name, target: "tag", enforcement: "active",
    conditions: { ref_name: { include: ["refs/tags/v*"], exclude: [] } },
    bypass_actors: index === 0 ? [] : [
      { actor_id: ADMINISTRATOR.id, actor_type: "User", bypass_mode: "always" },
    ],
    rules: (index === 0 ? ["update", "deletion"] : ["creation"]).map(type => ({ type })),
  }));
}

export function validateManifest(manifest) {
  exactKeys(manifest, ["schemaVersion", "apiVersion", "repository", "administrator", "environment", "rulesets"], "MANIFEST_INVALID");
  requirePolicy(manifest.schemaVersion === 1 && manifest.apiVersion === API_VERSION
    && same(manifest.repository, { id: REPOSITORY_ID, fullName: REPOSITORY, defaultBranch: "prerelease" })
    && same(manifest.administrator, ADMINISTRATOR)
    && same(manifest.environment, { id: ENVIRONMENT_ID, name: "npm-release", preventSelfReview: false })
    && same(manifest.rulesets, desiredRulesets()), "MANIFEST_INVALID",
  "The manifest must preserve the reviewed repository, administrator, environment, and two tag policies.");
  return structuredClone(manifest);
}
export function loadManifest() {
  return validateManifest(JSON.parse(readFileSync(new URL("./release-tag-rules.json", import.meta.url), "utf8")));
}
export function parseOptions(args) {
  requirePolicy(args.length === 0 || (args.length === 1 && args[0] === "--apply"), "USAGE",
    "Usage: node scripts/configure-release-tags.mjs [--apply]");
  return { apply: args.length === 1 };
}

export function createGitHubApi(execute = execFileSync) {
  return (method, endpoint, body, { paginate = false } = {}) => {
    const rulesetEndpoint = endpoint === PREFIX + "/rulesets"
      || new RegExp("^" + PREFIX + "/rulesets/[1-9][0-9]*$").test(endpoint);
    if (method !== "GET") {
      requirePolicy((method === "POST" && endpoint === PREFIX + "/rulesets")
        || (method === "PUT" && rulesetEndpoint && endpoint !== PREFIX + "/rulesets"),
      "WRITE_BOUNDARY", "Only repository tag ruleset creation and update are supported.");
      requirePolicy(desiredRulesets().some(expected => same(expected, body)) && !paginate,
        "WRITE_BOUNDARY", "Only the two exact reviewed tag payloads may be written.");
    } else {
      requirePolicy(body === undefined && (endpoint === "user" || endpoint === PREFIX
        || endpoint === PREFIX + "/environments/npm-release"
        || endpoint === PREFIX + "/environments/npm-release/deployment-branch-policies?per_page=100"
        || endpoint === PREFIX + "/rulesets?includes_parents=true&per_page=100"
        || (rulesetEndpoint && endpoint !== PREFIX + "/rulesets")),
      "READ_BOUNDARY", "Unexpected preflight endpoint.");
    }
    const args = ["api", "--hostname", "github.com", "--method", method,
      "-H", "Accept: application/vnd.github+json", "-H", "X-GitHub-Api-Version: " + API_VERSION,
      ...(paginate ? ["--paginate", "--slurp"] : []), endpoint];
    if (body !== undefined) args.push("--input", "-");
    let output;
    try {
      output = execute("gh", args, { encoding: "utf8", timeout: 45_000, maxBuffer: 8 * 1024 * 1024,
        stdio: ["pipe", "pipe", "pipe"], input: body === undefined ? undefined : JSON.stringify(body) });
    } catch (error) {
      // Never echo gh's raw response, credentials, or request/error body.
      const status = /\(HTTP (\d{3})\)/.exec(String(error.stderr ?? ""))?.[1];
      const safe = new PolicyError("API_REQUEST_FAILED", "GitHub API request failed; inspect state before another apply.");
      safe.httpStatus = status ? Number(status) : null;
      throw safe;
    }
    try { return JSON.parse(output); }
    catch { throw new PolicyError("API_RESPONSE_INVALID", "GitHub returned an unreadable response."); }
  };
}

function rulesetList(api) {
  const pages = api("GET", PREFIX + "/rulesets?includes_parents=true&per_page=100", undefined, { paginate: true });
  requirePolicy(Array.isArray(pages) && pages.length > 0
    && pages.every(page => Array.isArray(page) && page.length <= 100), "RULESET_PAGES", "Ruleset pagination is incomplete.");
  const rows = pages.flat();
  requirePolicy(rows.every(row => positiveId(row?.id) && typeof row.name === "string"
    && typeof row.source === "string" && typeof row.source_type === "string"
    && ["branch", "tag", "push"].includes(row.target))
    && new Set(rows.map(row => row.id)).size === rows.length, "RULESET_LIST", "Ruleset inventory is malformed or duplicated.");
  requirePolicy(!rows.some(row => row.target === "tag" && !NAMES.includes(row.name)),
    "UNMANAGED_TAG_RULESET", "An additional tag ruleset requires independent review before this migration.");
  for (const name of NAMES) {
    requirePolicy(rows.filter(row => row.name === name).length <= 1, "DUPLICATE_RULESET", "A managed ruleset name is duplicated.");
  }
  return rows;
}

export function normalizeOwnedRuleset(detail, expected, summary = detail) {
  requirePolicy(positiveId(detail?.id) && detail.id === summary.id
    && detail.name === expected.name && summary.name === expected.name
    && detail.target === "tag" && summary.target === "tag"
    && detail.source_type === "Repository" && summary.source_type === "Repository"
    && detail.source === REPOSITORY && summary.source === REPOSITORY,
  "RULESET_IDENTITY", "The managed ruleset ID, name, source, or tag target does not match.");
  requirePolicy(["active", "disabled", "evaluate"].includes(detail.enforcement)
    && detail.enforcement === summary.enforcement, "RULESET_ENFORCEMENT", "Ruleset enforcement changed or is unreadable.");
  requirePolicy(own(detail, "bypass_actors") && Array.isArray(detail.bypass_actors)
    && Array.isArray(detail.rules), "RULESET_UNREADABLE", "Rule and bypass arrays must be visible, including an explicit empty bypass list.");
  exactKeys(detail.conditions, ["ref_name"], "RULESET_CONDITIONS");
  exactKeys(detail.conditions.ref_name, ["include", "exclude"], "RULESET_CONDITIONS");
  requirePolicy(same(detail.conditions, expected.conditions), "RULESET_CONDITIONS",
    "The existing ruleset must cover exactly refs/tags/v* without exclusions.");
  const allowedTypes = expected.rules.map(rule => rule.type);
  const rules = detail.rules.map(rule => {
    requirePolicy(rule !== null && typeof rule === "object" && allowedTypes.includes(rule.type),
      "RULESET_RULE", "An unsupported rule must be reviewed instead of silently replaced.");
    if (own(rule, "parameters")) {
      exactKeys(rule, ["type", "parameters"], "RULESET_RULE");
      requirePolicy(rule.type === "update" && same(rule.parameters, { update_allows_fetch_and_merge: false }),
        "RULESET_RULE", "An unsupported rule parameter must be reviewed instead of silently replaced.");
    } else exactKeys(rule, ["type"], "RULESET_RULE");
    return { type: rule.type };
  });
  requirePolicy(new Set(rules.map(rule => rule.type)).size === rules.length, "RULESET_RULE", "Duplicate rules are not supported.");
  const bypass = detail.bypass_actors.map(actor => {
    exactKeys(actor, ["actor_id", "actor_type", "bypass_mode"], "RULESET_BYPASS");
    requirePolicy(expected.bypass_actors.some(approved => same(approved, actor)),
      "RULESET_BYPASS", "An unapproved bypass actor requires separate review; no broad actor replacement is allowed.");
    return actor;
  });
  requirePolicy(bypass.length <= expected.bypass_actors.length, "RULESET_BYPASS", "Duplicate bypass actors are not supported.");
  return { id: detail.id, payload: { name: detail.name, target: detail.target,
    enforcement: detail.enforcement, conditions: structuredClone(detail.conditions),
    bypass_actors: structuredClone(bypass), rules: rules.sort((a, b) => a.type.localeCompare(b.type, "en")) } };
}
function normalizedDesired(payload) {
  return { ...structuredClone(payload), rules: [...payload.rules].sort((a, b) => a.type.localeCompare(b.type, "en")) };
}

function environmentSnapshot(api, manifest) {
  const environment = api("GET", PREFIX + "/environments/npm-release");
  requirePolicy(environment?.id === manifest.environment.id && environment.name === "npm-release"
    && environment.can_admins_bypass === false
    && same(environment.deployment_branch_policy, { protected_branches: false, custom_branch_policies: true }),
  "ENVIRONMENT_POLICY", "npm-release identity, administrator bypass, or deployment policy differs from the approved policy.");
  requirePolicy(Array.isArray(environment.protection_rules)
    && environment.protection_rules.length === 2
    && environment.protection_rules.filter(rule => rule.type === "branch_policy").length === 1
    && environment.protection_rules.filter(rule => rule.type === "required_reviewers").length === 1,
  "ENVIRONMENT_REVIEWERS", "npm-release protection rules require independent review.");
  const reviewerRule = environment.protection_rules.find(rule => rule.type === "required_reviewers");
  requirePolicy(reviewerRule.prevent_self_review === manifest.environment.preventSelfReview
    && Array.isArray(reviewerRule.reviewers) && reviewerRule.reviewers.length === 1
    && reviewerRule.reviewers[0].type === "User"
    && reviewerRule.reviewers[0].reviewer?.id === ADMINISTRATOR.id
    && reviewerRule.reviewers[0].reviewer?.login === ADMINISTRATOR.login,
  "ENVIRONMENT_REVIEWERS", "The approved single-maintainer reviewer/self-review exception must match exactly.");
  const pages = api("GET", PREFIX + "/environments/npm-release/deployment-branch-policies?per_page=100",
    undefined, { paginate: true });
  requirePolicy(Array.isArray(pages) && pages.length > 0
    && pages.every(page => page?.total_count === 1 && Array.isArray(page.branch_policies)),
  "ENVIRONMENT_TAGS", "Deployment policy pagination is incomplete.");
  const policies = pages.flatMap(page => page.branch_policies);
  requirePolicy(policies.length === 1 && positiveId(policies[0].id)
    && policies[0].name === "v*" && policies[0].type === "tag",
  "ENVIRONMENT_TAGS", "Only the v* tag deployment policy is approved.");
  return { id: environment.id, name: environment.name, canAdminsBypass: false,
    preventSelfReview: reviewerRule.prevent_self_review, reviewer: ADMINISTRATOR,
    deploymentPolicy: { id: policies[0].id, name: policies[0].name, type: policies[0].type } };
}

export function collectPreflight(api, manifest, localLogin) {
  requirePolicy(localLogin === ADMINISTRATOR.login, "LOCAL_IDENTITY", "The repository-local GitHub delivery identity must be RefinedStone.");
  const repository = api("GET", PREFIX);
  const operator = api("GET", "user");
  requirePolicy(repository?.id === REPOSITORY_ID && repository.full_name === REPOSITORY
    && repository.default_branch === manifest.repository.defaultBranch
    && repository.permissions?.admin === true && repository.archived === false,
  "REPOSITORY_IDENTITY", "The canonical repository, default branch, active state, or administrator permission differs.");
  requirePolicy(operator?.id === ADMINISTRATOR.id && operator.login === ADMINISTRATOR.login,
    "OPERATOR_IDENTITY", "The authenticated administrator must be the approved RefinedStone user.");
  const environment = environmentSnapshot(api, manifest);
  const inventory = rulesetList(api);
  const rulesets = manifest.rulesets.map(expected => {
    const summary = inventory.find(row => row.name === expected.name);
    if (!summary) return null;
    return normalizeOwnedRuleset(api("GET", PREFIX + "/rulesets/" + summary.id), expected, summary);
  });
  return { repository: { id: repository.id, fullName: repository.full_name, defaultBranch: repository.default_branch },
    operator: { id: operator.id, login: operator.login }, environment, rulesets };
}

function planOperations(manifest, preflight, apply) {
  return manifest.rulesets.map((desired, index) => {
    const before = preflight.rulesets[index];
    return { name: desired.name, action: !before ? "create" : same(before.payload, normalizedDesired(desired)) ? "unchanged" : "update",
      id: before?.id ?? null, before: before?.payload ?? null, desired: structuredClone(desired),
      status: apply ? "not_attempted" : "planned", writeAttempted: false };
  });
}
const safeFailure = error => ({ code: error instanceof PolicyError ? error.code : "PREFLIGHT_FAILED",
  message: error instanceof PolicyError ? error.message : "Unable to verify release protection; no further writes are allowed.",
  ...(Number.isInteger(error?.httpStatus) ? { httpStatus: error.httpStatus } : {}) });

export function configureReleaseTags({ manifest = loadManifest(), apply = false, api = createGitHubApi(), localLogin } = {}) {
  const receipt = { schemaVersion: 1, observedAt: new Date().toISOString(), repository: REPOSITORY,
    apiVersion: API_VERSION, applyRequested: apply, applied: false, status: "blocked",
    writesAttempted: 0, operations: [], atomic: false };
  let currentIndex = -1;
  try {
    requirePolicy(typeof apply === "boolean", "USAGE", "Apply must be an explicit boolean option.");
    manifest = validateManifest(manifest);
    let expected = collectPreflight(api, manifest, localLogin);
    receipt.preflight = structuredClone(expected);
    receipt.preflightSha256 = digest(expected);
    receipt.manifestSha256 = digest(manifest);
    receipt.operations = planOperations(manifest, expected, apply);
    if (!apply) { receipt.status = "planned"; return receipt; }
    for (const [index, operation] of receipt.operations.entries()) {
      currentIndex = index;
      // Check BOTH complete policies and npm-release before each write. This detects drift;
      // GitHub does not document atomic conditional writes for this endpoint.
      const beforeWrite = collectPreflight(api, manifest, localLogin);
      requirePolicy(same(beforeWrite, expected), "PREFLIGHT_CHANGED", "Policy state changed since preflight; inspect it and prepare a new plan.");
      if (operation.action === "unchanged") {
        operation.status = "confirmed";
        continue;
      }
      operation.writeAttempted = true;
      receipt.writesAttempted++;
      let response;
      try {
        response = api(operation.action === "create" ? "POST" : "PUT",
          PREFIX + "/rulesets" + (operation.action === "create" ? "" : "/" + operation.id), operation.desired);
      } catch (error) {
        operation.status = [400, 401, 403, 404, 422].includes(error?.httpStatus) ? "rejected" : "outcome_unknown";
        throw error;
      }
      operation.status = "outcome_unknown";
      const returned = normalizeOwnedRuleset(response, operation.desired);
      requirePolicy((operation.id === null || returned.id === operation.id)
        && same(returned.payload, normalizedDesired(operation.desired)), "WRITE_RESPONSE_MISMATCH",
      "The write response does not match the exact requested ruleset.");
      operation.id = returned.id;
      expected = structuredClone(expected);
      expected.rulesets[index] = returned;
      const readback = collectPreflight(api, manifest, localLogin);
      requirePolicy(same(readback, expected), "READBACK_MISMATCH",
        "Full readback did not confirm the policy; inspect partial state before another apply.");
      operation.status = "confirmed";
      receipt.lastConfirmedSha256 = digest(readback);
    }
    receipt.lastConfirmedSha256 = digest(expected);
    receipt.applied = true;
    receipt.status = "complete";
    return receipt;
  } catch (error) {
    receipt.status = receipt.writesAttempted > 0 ? "partial" : "blocked";
    receipt.failure = { ...safeFailure(error), operation: currentIndex < 0 ? null : NAMES[currentIndex] };
    return receipt;
  }
}

function localIdentity() {
  try { return execFileSync("git", ["-C", ROOT, "config", "--get", "akra.githubLogin"],
    { encoding: "utf8", timeout: 10_000, stdio: ["ignore", "pipe", "pipe"] }).trim(); }
  catch { throw new PolicyError("LOCAL_IDENTITY", "The repository-local GitHub delivery identity is unavailable."); }
}
function main() {
  try {
    const options = parseOptions(process.argv.slice(2));
    const receipt = configureReleaseTags({ ...options, localLogin: localIdentity() });
    console.log(JSON.stringify(receipt, null, 2));
    if (receipt.status !== "planned" && receipt.status !== "complete") process.exitCode = 1;
  } catch (error) {
    console.error(JSON.stringify({ applied: false, writesAttempted: 0, failure: safeFailure(error) }));
    process.exitCode = 1;
  }
}
if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) main();
