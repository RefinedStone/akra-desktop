import test from "node:test";
import assert from "node:assert/strict";
import { chmodSync, mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { configureReleaseTags, createGitHubApi, loadManifest, localIdentity, parseOptions, resolveOperatorContext } from "./configure-release-tags.mjs";

const manifest = loadManifest();
const prefix = "repos/" + manifest.repository.fullName;
const clone = value => structuredClone(value);
function owned(index, id = 101 + index) {
  return { id, source: manifest.repository.fullName, source_type: "Repository", ...clone(manifest.rulesets[index]) };
}
function fixture({ rulesets = [], intercept = () => undefined } = {}) {
  const state = {
    repository: { id: 1201646585, full_name: "RefinedStone/akra-desktop", default_branch: "prerelease",
      permissions: { admin: true }, archived: false },
    operator: { id: 113455892, login: "RefinedStone" },
    environment: { id: 29401290547, name: "npm-release", can_admins_bypass: false,
      deployment_branch_policy: { protected_branches: false, custom_branch_policies: true },
      protection_rules: [
        { type: "required_reviewers", prevent_self_review: false,
          reviewers: [{ type: "User", reviewer: { id: 113455892, login: "RefinedStone" } }] },
        { type: "branch_policy" },
      ] },
    policies: [{ total_count: 1, branch_policies: [{ id: 7, name: "v*", type: "tag" }] }],
    rulesets: clone(rulesets), calls: [], afterWrite: null,
  };
  const api = (method, endpoint, body, options) => {
    const call = { method, endpoint, body: clone(body), options: clone(options) };
    state.calls.push(call);
    const intercepted = intercept(call, state);
    if (intercepted !== undefined) return clone(intercepted);
    if (method === "GET") {
      if (endpoint === prefix) return clone(state.repository);
      if (endpoint === "user") return clone(state.operator);
      if (endpoint === prefix + "/environments/npm-release") return clone(state.environment);
      if (endpoint.includes("/deployment-branch-policies?")) return clone(state.policies);
      if (endpoint.includes("/rulesets?")) return [state.rulesets.map(row =>
        Object.fromEntries(["id", "name", "target", "source_type", "source", "enforcement"].map(key => [key, row[key]])))];
      const row = state.rulesets.find(rule => endpoint === prefix + "/rulesets/" + rule.id);
      if (row) return clone(row);
    } else if (method === "POST" || method === "PUT") {
      assert.equal(body.target, "tag");
      const id = method === "POST" ? 1000 + state.rulesets.length : Number(endpoint.split("/").at(-1));
      const next = { id, source: manifest.repository.fullName, source_type: "Repository", ...clone(body) };
      if (method === "POST") state.rulesets.push(next);
      else {
        const index = state.rulesets.findIndex(rule => rule.id === id);
        assert.notEqual(index, -1);
        state.rulesets[index] = next;
      }
      return clone(state.afterWrite?.(next, state) ?? next);
    }
    throw new Error("Unexpected fixture request: " + method + " " + endpoint);
  };
  return { state, run: (options = {}) => configureReleaseTags({
    manifest: clone(manifest), localLogin: "RefinedStone", api, ...options,
  }) };
}
const writes = state => state.calls.filter(call => call.method !== "GET");
function blocked(f, options = {}) {
  const receipt = f.run({ apply: true, ...options });
  assert.equal(receipt.status, "blocked");
  assert.equal(receipt.applied, false);
  assert.equal(receipt.writesAttempted, 0);
  assert.equal(writes(f.state).length, 0);
  return receipt;
}

test("default execution is a complete GET-only plan with exact separated payloads", () => {
  const f = fixture();
  const receipt = f.run();
  assert.equal(receipt.status, "planned");
  assert.equal(receipt.applied, false);
  assert.equal(writes(f.state).length, 0);
  assert.deepEqual(receipt.operations.map(row => row.action), ["create", "create"]);
  assert.deepEqual(receipt.operations[0].desired.rules, [{ type: "update" }, { type: "deletion" }]);
  assert.deepEqual(receipt.operations[0].desired.bypass_actors, []);
  assert.deepEqual(receipt.operations[1].desired.bypass_actors,
    [{ actor_id: 113455892, actor_type: "User", bypass_mode: "always" }]);
  assert.ok(f.state.calls.some(call => call.endpoint.includes("includes_parents=true") && call.options.paginate));
  assert.ok(f.state.calls.some(call => call.endpoint.includes("/deployment-branch-policies?") && call.options.paginate));
});

test("explicit apply confirms immutability before creation and reads the full final policy", () => {
  const f = fixture();
  const receipt = f.run({ apply: true });
  assert.equal(receipt.status, "complete");
  assert.equal(receipt.applied, true);
  assert.deepEqual(writes(f.state).map(call => call.body.name), manifest.rulesets.map(row => row.name));
  assert.equal(receipt.writesAttempted, 2);
  assert.deepEqual(receipt.operations.map(row => row.status), ["confirmed", "confirmed"]);
  const [first, second] = f.state.calls.flatMap((call, index) => call.method === "POST" ? [index] : []);
  assert.ok(f.state.calls.slice(0, first).some(call => call.endpoint.includes("/deployment-branch-policies?")));
  assert.ok(f.state.calls.slice(first + 1, second).some(call => call.endpoint.endsWith("/rulesets/1000")));
  assert.ok(f.state.calls.slice(second + 1).some(call => call.endpoint.endsWith("/rulesets/1001")));
  assert.ok(receipt.lastConfirmedSha256);
});

test("already matching policies are rechecked without a POST or PUT", () => {
  const f = fixture({ rulesets: [owned(0), owned(1)] });
  const receipt = f.run({ apply: true });
  assert.equal(receipt.status, "complete");
  assert.deepEqual(receipt.operations.map(row => [row.action, row.status]),
    [["unchanged", "confirmed"], ["unchanged", "confirmed"]]);
  assert.equal(writes(f.state).length, 0);
});

test("recognized inactive or incomplete policies update only their preflighted IDs", () => {
  const immutable = owned(0);
  immutable.enforcement = "disabled";
  immutable.rules = [{ type: "deletion" }];
  const creation = owned(1);
  creation.enforcement = "evaluate";
  creation.bypass_actors = [];
  const f = fixture({ rulesets: [immutable, creation] });
  const receipt = f.run({ apply: true });
  assert.equal(receipt.status, "complete");
  assert.deepEqual(writes(f.state).map(call => [call.method, call.endpoint]),
    [["PUT", prefix + "/rulesets/101"], ["PUT", prefix + "/rulesets/102"]]);
});

test("explicit false update parameter and rule ordering are semantically unchanged", () => {
  const immutable = owned(0);
  immutable.rules = [{ type: "deletion" }, { type: "update", parameters: { update_allows_fetch_and_merge: false } }];
  const f = fixture({ rulesets: [immutable, owned(1)] });
  assert.equal(f.run({ apply: true }).status, "complete");
  assert.equal(writes(f.state).length, 0);
});

for (const [name, mutate] of [
  ["repository ID", state => { state.repository.id++; }],
  ["legacy canonical alias", state => { state.repository.full_name = "RefinedStone/codex-exec-loop"; }],
  ["default branch", state => { state.repository.default_branch = "main"; }],
  ["administrator permission", state => { state.repository.permissions.admin = false; }],
  ["archived repository", state => { state.repository.archived = true; }],
  ["administrator user ID", state => { state.operator.id++; }],
  ["administrator login", state => { state.operator.login = "other"; }],
  ["environment replacement", state => { state.environment.id++; }],
  ["environment bypass", state => { state.environment.can_admins_bypass = true; }],
  ["unreadable environment bypass", state => { delete state.environment.can_admins_bypass; }],
  ["self-review exception", state => { state.environment.protection_rules[0].prevent_self_review = true; }],
  ["missing self-review flag", state => { delete state.environment.protection_rules[0].prevent_self_review; }],
  ["team reviewer", state => { state.environment.protection_rules[0].reviewers[0].type = "Team"; }],
  ["another reviewer", state => { state.environment.protection_rules[0].reviewers[0].reviewer.id++; }],
  ["additional reviewer", state => { state.environment.protection_rules[0].reviewers.push(clone(state.environment.protection_rules[0].reviewers[0])); }],
  ["additional protection", state => { state.environment.protection_rules.push({ type: "wait_timer", wait_timer: 1 }); }],
  ["branch deployment", state => { state.policies[0].branch_policies[0].type = "branch"; }],
  ["broad deployment tag", state => { state.policies[0].branch_policies[0].name = "*"; }],
  ["truncated deployment policies", state => { state.policies[0].total_count = 2; }],
  ["duplicate deployment pages", state => { state.policies.push(clone(state.policies[0])); }],
]) {
  test("preflight blocks " + name + " before any write", () => {
    const f = fixture(); mutate(f.state); blocked(f);
  });
}

for (const [name, mutate] of [
  ["branch with the same name", rows => { rows[1].target = "branch"; }],
  ["inherited organization policy", rows => { rows[1].source_type = "Organization"; rows[1].source = "RefinedStone"; }],
  ["noncanonical source", rows => { rows[1].source = "RefinedStone/codex-exec-loop"; }],
  ["duplicate name", rows => { rows.push({ ...clone(rows[1]), id: 103 }); }],
  ["duplicate ID", rows => { rows[1].id = rows[0].id; }],
  ["missing bypass visibility", rows => { delete rows[1].bypass_actors; }],
  ["null bypass visibility", rows => { rows[1].bypass_actors = null; }],
  ["broader actor", rows => { rows[1].bypass_actors = [{ actor_id: 5, actor_type: "RepositoryRole", bypass_mode: "always" }]; }],
  ["immutability bypass", rows => { rows[0].bypass_actors = clone(rows[1].bypass_actors); }],
  ["unrecognized rule", rows => { rows[1].rules.push({ type: "required_signatures" }); }],
  ["extra rule field", rows => { rows[1].rules[0].unreviewed = true; }],
  ["weaker update parameter", rows => { rows[0].rules[0].parameters = { update_allows_fetch_and_merge: true }; }],
  ["unexpected condition", rows => { rows[1].conditions.repository_name = { include: ["~ALL"] }; }],
  ["tag exclusion", rows => { rows[1].conditions.ref_name.exclude = ["refs/tags/v0*"]; }],
  ["broader tag pattern", rows => { rows[1].conditions.ref_name.include = ["~ALL"]; }],
  ["unmanaged tag policy", rows => { rows.push({ ...owned(0, 103), name: "Other tag policy" }); }],
]) {
  test("both full rulesets are preflighted: reject " + name + " without changing the first", () => {
    const rows = [owned(0), owned(1)]; rows[0].enforcement = "disabled"; mutate(rows);
    const f = fixture({ rulesets: rows }); blocked(f);
  });
}

test("an unrelated branch policy is preserved and never fetched as a write target", () => {
  const branch = { ...owned(0, 50), name: "Protect dev", target: "branch" };
  const f = fixture({ rulesets: [branch] });
  assert.equal(f.run({ apply: true }).status, "complete");
  assert.deepEqual(f.state.rulesets[0], branch);
  assert.equal(f.state.calls.some(call => call.endpoint.endsWith("/rulesets/50")), false);
});

for (const field of ["id", "source", "target", "enforcement"]) {
  test("list/detail " + field + " disagreement blocks apply", () => {
    const f = fixture({ rulesets: [owned(0), owned(1)], intercept: call => {
      if (!call.endpoint.endsWith("/rulesets/102")) return;
      const detail = owned(1);
      detail[field] = field === "id" ? 999 : "unexpected";
      return detail;
    } });
    blocked(f);
  });
}

test("drift in the second policy after complete preflight prevents the first write", () => {
  let inventories = 0;
  const immutable = owned(0); immutable.enforcement = "disabled";
  const creation = owned(1); creation.enforcement = "disabled";
  const f = fixture({ rulesets: [immutable, creation], intercept: (call, state) => {
    if (call.endpoint.includes("/rulesets?") && ++inventories === 2) state.rulesets[1].enforcement = "active";
  } });
  assert.equal(blocked(f).failure.code, "PREFLIGHT_CHANGED");
});

test("a competing create discovered before the first write is not overwritten", () => {
  let inventories = 0;
  const f = fixture({ intercept: (call, state) => {
    if (call.endpoint.includes("/rulesets?") && ++inventories === 2) state.rulesets.push(owned(0));
  } });
  assert.equal(blocked(f).failure.code, "PREFLIGHT_CHANGED");
});

test("first write response loss is unknown, leaves the actual first policy, and never retries", () => {
  const f = fixture();
  f.state.afterWrite = () => { throw new Error("private response text"); };
  const receipt = f.run({ apply: true });
  assert.equal(receipt.status, "partial");
  assert.equal(receipt.applied, false);
  assert.deepEqual(receipt.operations.map(row => row.status), ["outcome_unknown", "not_attempted"]);
  assert.equal(writes(f.state).length, 1);
  assert.equal(f.state.rulesets.length, 1);
  assert.equal(JSON.stringify(receipt).includes("private response text"), false);
});

for (const status of [403, 422]) {
  test("HTTP " + status + " rejects without retry, rollback, or actor substitution", () => {
    const f = fixture({ intercept: call => {
      if (call.method === "POST") throw Object.assign(new Error("untrusted diagnostic"), { httpStatus: status });
    } });
    const receipt = f.run({ apply: true });
    assert.equal(receipt.status, "partial");
    assert.equal(receipt.failure.httpStatus, status);
    assert.deepEqual(receipt.operations.map(row => row.status), ["rejected", "not_attempted"]);
    assert.equal(writes(f.state).length, 1);
  });
}

test("readback failure after a successful first response prevents creation", () => {
  const f = fixture({ intercept: (call, state) => {
    if (call.method === "GET" && call.endpoint.endsWith("/rulesets/1000") && writes(state).length > 0) {
      throw new Error("readback unavailable");
    }
  } });
  const receipt = f.run({ apply: true });
  assert.deepEqual(receipt.operations.map(row => row.status), ["outcome_unknown", "not_attempted"]);
  assert.equal(writes(f.state).length, 1);
});

test("wrong readback policy stops before creation even though POST returned the requested payload", () => {
  const f = fixture({ intercept: (call, state) => {
    if (call.method === "GET" && call.endpoint.includes("/rulesets?") && writes(state).length > 0) {
      state.rulesets[0].enforcement = "disabled";
    }
  } });
  const receipt = f.run({ apply: true });
  assert.equal(receipt.failure.code, "READBACK_MISMATCH");
  assert.deepEqual(receipt.operations.map(row => row.status), ["outcome_unknown", "not_attempted"]);
  assert.equal(writes(f.state).length, 1);
});

test("second write response loss preserves the confirmed first result and reports partial state", () => {
  const f = fixture();
  f.state.afterWrite = (_row, state) => {
    if (writes(state).length === 2) throw new Error("transport timeout");
  };
  const receipt = f.run({ apply: true });
  assert.deepEqual(receipt.operations.map(row => row.status), ["confirmed", "outcome_unknown"]);
  assert.equal(receipt.status, "partial");
  assert.equal(writes(f.state).length, 2);
});

test("environment drift during write readback is not reported as complete", () => {
  const f = fixture();
  f.state.afterWrite = (_row, state) => { state.environment.can_admins_bypass = true; };
  const receipt = f.run({ apply: true });
  assert.equal(receipt.status, "partial");
  assert.equal(receipt.failure.code, "ENVIRONMENT_POLICY");
  assert.equal(writes(f.state).length, 1);
});

test("unsafe manifest broadening and a mismatched local identity produce no API writes", () => {
  const f = fixture();
  const changed = clone(manifest);
  changed.rulesets[0].bypass_actors = clone(changed.rulesets[1].bypass_actors);
  assert.equal(blocked(f, { manifest: changed }).failure.code, "MANIFEST_INVALID");
  assert.equal(f.state.calls.length, 0);
  assert.equal(blocked(f, { localLogin: "other" }).failure.code, "LOCAL_IDENTITY");
  assert.equal(f.state.calls.length, 0);
});

test("CLI permits only a default read or one explicit --apply", () => {
  assert.deepEqual(parseOptions([]), { apply: false });
  assert.deepEqual(parseOptions(["--apply"]), { apply: true });
  for (const args of [["--dry-run"], ["--apply", "--apply"], ["--repo", "other"], ["--force"]]) {
    assert.throws(() => parseOptions(args), /Usage:/);
  }
});

test("GitHub adapter pins host/version and pagination, sends exact JSON, and exposes no raw errors", t => {
  const { context } = operatorFixture(t);
  const calls = [];
  const api = createGitHubApi((binary, args, options) => {
    calls.push({ binary, args, options }); return "[]";
  }, context);
  api("GET", prefix + "/rulesets?includes_parents=true&per_page=100", undefined, { paginate: true });
  api("POST", prefix + "/rulesets", manifest.rulesets[0]);
  assert.equal(calls[0].binary, context.executables.gh);
  assert.deepEqual(calls[0].args.slice(0, 5), ["api", "--hostname", "github.com", "--method", "GET"]);
  assert.equal(calls[0].args.at(-1), prefix + "/rulesets?includes_parents=true&per_page=100");
  assert.ok(calls[0].args.includes("X-GitHub-Api-Version: 2026-03-10"));
  assert.ok(calls[0].args.includes("--paginate") && calls[0].args.includes("--slurp"));
  assert.deepEqual(JSON.parse(calls[1].options.input), manifest.rulesets[0]);
  for (const [method, endpoint, body] of [
    ["PATCH", prefix, {}], ["DELETE", prefix + "/rulesets/1"],
    ["PUT", prefix + "/environments/npm-release", {}],
    ["POST", prefix + "/rulesets", { ...manifest.rulesets[0], target: "branch" }],
  ]) assert.throws(() => api(method, endpoint, body));
  assert.equal(calls.length, 2);
  const failing = createGitHubApi(() => {
    throw { stderr: "secret diagnostic (HTTP 422)", stdout: "private response" };
  }, context);
  assert.throws(() => failing("POST", prefix + "/rulesets", manifest.rulesets[0]), error => {
    assert.equal(error.httpStatus, 422);
    assert.equal(String(error).includes("secret"), false);
    assert.equal(String(error).includes("private"), false);
    return true;
  });
});

function paginatedFixture(changeSecondPage = page => page) {
  const branches = Array.from({ length: 100 }, (_, index) => ({
    ...owned(0, 2000 + index), name: "Unrelated branch " + index, target: "branch",
  }));
  const managed = [owned(0), owned(1)].map(row => ({ ...row, enforcement: "disabled" }));
  return fixture({ rulesets: [...branches, ...managed], intercept: (call, state) => {
    if (!call.endpoint.includes("/rulesets?")) return;
    const summaries = state.rulesets.map(row => Object.fromEntries(
      ["id", "name", "target", "source_type", "source", "enforcement"].map(key => [key, row[key]])));
    return [summaries.slice(0, 100), changeSecondPage(summaries.slice(100), summaries[0])];
  } });
}

test("managed policies on the second inventory page update their verified IDs without duplicate creation", () => {
  const f = paginatedFixture();
  const receipt = f.run({ apply: true });
  assert.equal(receipt.status, "complete");
  assert.deepEqual(writes(f.state).map(call => [call.method, call.endpoint]),
    [["PUT", prefix + "/rulesets/101"], ["PUT", prefix + "/rulesets/102"]]);
  const firstWrite = f.state.calls.findIndex(call => call.method !== "GET");
  assert.ok(f.state.calls.slice(0, firstWrite).some(call => call.endpoint.endsWith("/rulesets/101")));
  assert.ok(f.state.calls.slice(0, firstWrite).some(call => call.endpoint.endsWith("/rulesets/102")));
});

test("a malformed or duplicated second inventory page blocks every write", () => {
  for (const [mutate, code] of [
    [() => ({ incomplete: true }), "RULESET_PAGES"],
    [(page, duplicate) => [...page, duplicate], "RULESET_LIST"],
  ]) {
    const f = paginatedFixture(mutate);
    assert.equal(blocked(f).failure.code, code);
  }
});

function nativeFixtureHeader() {
  const header = Buffer.alloc(132);
  if (process.platform === "win32") {
    header.writeUInt16LE(0x5a4d, 0);
    header.writeUInt32LE(128, 60);
    header.set([0x50, 0x45, 0, 0], 128);
  } else {
    header.writeUInt32BE(process.platform === "darwin" ? 0xcffaedfe : 0x7f454c46, 0);
  }
  return header;
}
function operatorFixture(t) {
  const root = mkdtempSync(join(tmpdir(), "akra-release-tools-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const cwd = join(root, "current");
  const repositoryRoot = join(root, "repository");
  const bin = join(root, "installed");
  for (const directory of [cwd, repositoryRoot, bin]) mkdirSync(directory);
  const filename = name => name + (process.platform === "win32" ? ".exe" : "");
  const writeCli = (directory, name, contents = nativeFixtureHeader()) => {
    mkdirSync(directory, { recursive: true });
    const path = join(directory, filename(name));
    writeFileSync(path, contents);
    chmodSync(path, 0o755);
    return path;
  };
  for (const name of ["git", "gh"]) writeCli(bin, name);
  const env = { PATH: bin, GIT_DIR: "redirected", gIt_WoRk_TrEe: "redirected",
    Git_Config_Count: "1", GIT_CONFIG_KEY_0: "akra.githubLogin", GIT_CONFIG_VALUE_0: "other", SAFE_MARKER: "preserved" };
  const options = { env, cwd, repositoryRoot };
  return { root, cwd, repositoryRoot, bin, env, options, filename, writeCli,
    context: resolveOperatorContext(options) };
}

test("operator context freezes canonical executables and strips every Git environment case", t => {
  const f = operatorFixture(t);
  assert.deepEqual(f.context.executables, {
    git: realpathSync(join(f.bin, f.filename("git"))),
    gh: realpathSync(join(f.bin, f.filename("gh"))),
  });
  assert.deepEqual(Object.keys(f.context.env).sort((left, right) => left < right ? -1 : left > right ? 1 : 0),
    ["PATH", "SAFE_MARKER"]);
  f.env.PATH = f.repositoryRoot;
  f.env.GIT_DIR = "changed-after-selection";
  const calls = [];
  const execute = (binary, args, options) => {
    calls.push({ binary, args, options });
    return args[0] === "-C" ? "RefinedStone\n" : "[]";
  };
  assert.equal(localIdentity(f.context, execute), "RefinedStone");
  createGitHubApi(execute, f.context)("GET", "user");
  assert.equal(calls[0].binary, f.context.executables.git);
  assert.deepEqual(calls[0].args, ["-C", realpathSync(f.repositoryRoot), "config", "--local", "--get", "akra.githubLogin"]);
  assert.equal(calls[1].binary, f.context.executables.gh);
  for (const call of calls) {
    assert.equal(call.options.env, f.context.env);
    assert.equal(call.options.env.PATH, f.bin);
    assert.equal(Object.keys(call.options.env).some(key => /^GIT_/i.test(key)), false);
  }
  assert.throws(() => { f.context.executables.git = "replacement"; }, TypeError);
  assert.throws(() => { f.context.env.PATH = "replacement"; }, TypeError);
});

test("empty relative current-directory and repository candidates cannot select a CLI", t => {
  const f = operatorFixture(t);
  for (const directory of [f.cwd, f.repositoryRoot, join(f.repositoryRoot, "tools")]) {
    for (const name of ["git", "gh"]) f.writeCli(directory, name);
  }
  const invalidEntries = ["", ".", "installed", f.cwd, f.repositoryRoot, join(f.repositoryRoot, "tools")];
  if (process.platform === "win32") {
    invalidEntries.push(f.bin.replace(/^[A-Za-z]:/, ""), "C:installed");
  }
  assert.throws(() => resolveOperatorContext({ ...f.options, env: { PATH: invalidEntries.join(delimiter) } }),
    error => error.code === "CLI_EXECUTABLE_UNAVAILABLE" && !error.message.includes(f.root));
  const selected = resolveOperatorContext({ ...f.options, env: { PATH: [...invalidEntries, f.bin].join(delimiter) } });
  assert.deepEqual(selected.executables, f.context.executables);
});

test("canonical directory aliases into the repository or cwd remain excluded", t => {
  const f = operatorFixture(t);
  for (const [index, target] of [f.cwd, f.repositoryRoot].entries()) {
    for (const name of ["git", "gh"]) f.writeCli(target, name);
    const alias = join(f.root, "alias-" + index);
    symlinkSync(target, alias, process.platform === "win32" ? "junction" : "dir");
    assert.throws(() => resolveOperatorContext({ ...f.options, env: { PATH: alias } }),
      error => error.code === "CLI_EXECUTABLE_UNAVAILABLE");
  }
});

test("repository-name prefixes do not exclude an independent installed directory", t => {
  const f = operatorFixture(t);
  const sibling = f.repositoryRoot + "-tools";
  for (const name of ["git", "gh"]) f.writeCli(sibling, name);
  const selected = resolveOperatorContext({ ...f.options, env: { PATH: sibling } });
  assert.equal(selected.executables.git, realpathSync(join(sibling, f.filename("git"))));
});

test("script wrappers malformed native files and directories are never CLI candidates", t => {
  const f = operatorFixture(t);
  for (const contents of [Buffer.from("#!/bin/sh\nexit 0\n"), Buffer.alloc(132)]) {
    f.writeCli(f.bin, "gh", contents);
    assert.throws(() => resolveOperatorContext(f.options), error => error.code === "CLI_EXECUTABLE_UNAVAILABLE");
  }
  const ghPath = join(f.bin, f.filename("gh"));
  rmSync(ghPath);
  mkdirSync(ghPath);
  assert.throws(() => resolveOperatorContext(f.options), error => error.code === "CLI_EXECUTABLE_UNAVAILABLE");
});

test("missing or ambiguous operator PATH and local identity failures stay generic", t => {
  const f = operatorFixture(t);
  const environments = [{}, { PATH: "" }];
  if (process.platform === "win32") environments.push({ PATH: f.bin, Path: f.bin });
  for (const env of environments) {
    assert.throws(() => resolveOperatorContext({ ...f.options, env }),
      error => error.code === "CLI_EXECUTABLE_UNAVAILABLE" && !error.message.includes(f.root));
  }
  assert.throws(() => localIdentity(f.context, () => { throw new Error("private subprocess diagnostic"); }),
    error => error.code === "LOCAL_IDENTITY" && !error.message.includes("private"));
});

test("reordered object fields retain the same manifest and preflight fingerprints", () => {
  const reorder = value => Array.isArray(value) ? value.map(reorder)
    : value !== null && typeof value === "object"
      ? Object.fromEntries(Object.entries(value).reverse().map(([key, child]) => [key, reorder(child)])) : value;
  const original = fixture({ rulesets: [owned(0), owned(1)] });
  const reordered = fixture({ rulesets: [owned(0), owned(1)], intercept: (call, state) =>
    call.endpoint === prefix ? reorder(state.repository) : undefined });
  const expected = original.run();
  const observed = reordered.run({ manifest: reorder(manifest) });
  assert.equal(observed.status, "planned");
  assert.equal(observed.manifestSha256, expected.manifestSha256);
  assert.equal(observed.preflightSha256, expected.preflightSha256);
});
