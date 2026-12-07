#!/usr/bin/env node
// Explicit real-tool acceptance, never part of the ordinary fast Node suite.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import {
  existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync,
  realpathSync, writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { runStreamingCommand } from "./ci-process-progress.mjs";
import { exactTestExecutable, parseTestInventory } from "./ci-contract-targets.mjs";
import {
  PRODUCTION_SOURCES, addDirtyCargoInputs, createRealCargoFixture, introduceFailingTest,
} from "./fixtures/ci-plan-real-cargo-fixture.mjs";

const SOURCE_ROOT = realpathSync(resolve(dirname(fileURLToPath(import.meta.url)), ".."));
const hash = value => createHash("sha256").update(value).digest("hex");
const sorted = values => [...values].sort((a, b) => a < b ? -1 : a > b ? 1 : 0);
const readJson = path => JSON.parse(readFileSync(path, "utf8"));
const writeJson = (path, value) => writeFileSync(path, JSON.stringify(value, null, 2) + "\n");
function below(root, path) {
  const child = relative(root, path);
  return child !== "" && !isAbsolute(child) && child !== ".." && !child.startsWith(".." + sep);
}
function ownedPath(root, path) {
  const target = resolve(path);
  assert(below(root, target), "Acceptance output must stay under its new owned directory.");
  let cursor = root;
  for (const part of relative(root, target).split(sep)) {
    cursor = join(cursor, part);
    if (existsSync(cursor)) assert(!lstatSync(cursor).isSymbolicLink(), "Acceptance outputs cannot follow directory aliases.");
  }
  return target;
}
function createOutputDirectory() {
  let current = SOURCE_ROOT;
  for (const part of ["artifacts", "ci-local-cargo-acceptance"]) {
    current = join(current, part);
    if (existsSync(current)) assert(lstatSync(current).isDirectory() && !lstatSync(current).isSymbolicLink(),
      "Acceptance artifact parent must be a real directory.");
    else mkdirSync(current);
  }
  return mkdtempSync(join(current, "run-"));
}
function cleanEnvironment() {
  return Object.fromEntries(Object.entries(process.env).filter(([key]) =>
    !/^(?:GIT_|GITHUB_|GH_TOKEN$|AKRA_CI_|AKRA_NATIVE_PROGRESS_FILE$)/i.test(key)));
}
function fileInventory(directory) {
  if (!existsSync(directory)) return [];
  return readdirSync(directory, { withFileTypes: true }).flatMap(entry => {
    const path = join(directory, entry.name);
    assert(!entry.isSymbolicLink(), "Acceptance inventory cannot traverse aliases.");
    return entry.isDirectory() ? fileInventory(path) : [path];
  });
}
function fileSnapshot(paths) {
  return sorted(paths).map(path => [path, hash(readFileSync(path))]);
}
function readJsonLines(path) {
  return existsSync(path) ? readFileSync(path, "utf8").trim().split(/\r?\n/).filter(Boolean).map(JSON.parse) : [];
}
function plannedTargets(plan) {
  return plan.testPackages.flatMap(pkg => pkg.targets.flatMap(target => [
    ...(target.test ? [{ package: pkg.name, kind: target.kind, name: target.name }] : []),
    ...(target.kind === "lib" && target.doctest ? [{ package: pkg.name, kind: "doc", name: target.name }] : []),
  ]));
}
const targetFeatureKey = row => JSON.stringify([row.package, row.target.kind, row.target.name, row.features]);
function nativeEvidence(stdout, plan, { contract = false } = {}) {
  const groups = [], cases = [], ignored = [];
  let active;
  for (const line of stdout.split(/\r?\n/)) {
    if (line.startsWith("AKRA_NATIVE_PROGRESS ")) {
      const event = JSON.parse(line.slice("AKRA_NATIVE_PROGRESS ".length));
      if (event.phase === "started") {
        assert.equal(active, undefined, "Native groups must execute serially.");
        active = { ...event, observedPassed: 0 };
      } else if (event.phase === "finished") {
        assert(active && active.package === event.package && active.features === event.features
          && active.target.kind === event.target.kind && active.target.name === event.target.name,
        "Native progress must match its started target.");
        groups.push({ package: event.package, target: event.target, features: event.features, profile: event.profile,
          targetTriple: event.targetTriple, contract: event.contractId, status: event.status,
          expectedTests: active.expectedTests ?? null, passed: event.passed ?? active.observedPassed });
        active = undefined;
      }
      continue;
    }
    if (!active) continue;
    const summary = /^test result: ok\. (\d+) passed; 0 failed;/.exec(line);
    if (summary) active.observedPassed += Number(summary[1]);
    const testcase = /^test (.+) \.\.\. (ok|ignored)$/.exec(line);
    if (testcase) {
      const row = { package: active.package, target: active.target, features: active.features, name: testcase[1] };
      (testcase[2] === "ok" ? cases : ignored).push(row);
    }
  }
  assert.equal(active, undefined, "No successful invocation may have unfinished native progress.");
  assert(groups.length > 0 && groups.every(row => row.status === "passed" && row.passed > 0),
    "Every selected native target, including doctests, must run positive tests.");
  const expected = plannedTargets(plan).flatMap(target => plan.configuration.features.map(features =>
    targetFeatureKey({ package: target.package, target, features })));
  assert.deepEqual(sorted(new Set(groups.map(targetFeatureKey))), sorted(expected),
    "Every selected package/target/feature must run, including an explicit older base's other member.");
  for (const feature of plan.configuration.features) {
    const leaf = groups.filter(row => row.package === "leaf" && row.features === feature);
    if (contract) {
      assert(leaf.some(row => row.contract === "tests::contract_case"));
      assert(leaf.some(row => row.target.kind === "lib" && row.contract === "member remainder"));
    }
  }
  const keys = cases.map(row => JSON.stringify([row.package, row.target.kind, row.target.name, row.features, row.name]));
  assert.equal(new Set(keys).size, keys.length, "A test may run only once per target and feature mode.");
  assert(cases.some(row => row.package === "leaf" && row.features === "all" && row.name === "tests::all_feature_only"));
  assert(!cases.some(row => row.features === "default" && row.name === "tests::all_feature_only"));
  assert(!cases.some(row => row.name === "tests::ignored_sentinel"));
  assert(ignored.some(row => row.name === "tests::ignored_sentinel"));
  return { groups, cases, ignored };
}

export async function main(args = process.argv.slice(2)) {
  if (args.length === 1 && args[0] === "--help") {
    console.log("node scripts/agent-plan-cargo-acceptance.mjs\nRuns real Git/Cargo in a new temporary workspace; receipts stay in ignored artifacts.");
    return;
  }
  assert.equal(args.length, 0, "This acceptance command takes no path or target overrides.");
  assert(["win32", "linux"].includes(process.platform), "This receipt covers Windows and native Linux only.");
  const runRoot = createOutputDirectory(), raw = join(runRoot, "raw");
  mkdirSync(raw);
  // Outside the product checkout: its ancestor Cargo configuration must not affect a tiny fixture.
  const workRoot = realpathSync(mkdtempSync(join(realpathSync(tmpdir()), "akra-cargo-acceptance-")));
  assert(!below(SOURCE_ROOT, workRoot) && workRoot !== SOURCE_ROOT);
  writeJson(join(raw, "locations.json"), { source: SOURCE_ROOT, artifacts: runRoot, workspace: workRoot });
  const baseEnvironment = cleanEnvironment();
  const toolchain = /channel\s*=\s*"([^"]+)"/.exec(readFileSync(join(SOURCE_ROOT, "rust-toolchain.toml"), "utf8"))?.[1];
  assert(toolchain, "The repository must declare a Rust toolchain.");
  Object.assign(baseEnvironment, { RUSTUP_TOOLCHAIN: toolchain, CARGO_NET_OFFLINE: "true",
    CARGO_INCREMENTAL: "1", CARGO_CACHE_RUSTC_INFO: "0", CARGO_TERM_COLOR: "never" });
  const result = { schemaVersion: 1, issue: 2906, platform: process.platform, architecture: process.arch,
    status: "running", startedAt: new Date().toISOString(), source: {}, fixtures: [], scenarios: [],
    limitations: ["Local acceptance is not a hosted CI run.", "Independent fixture selection is not product CI reduction.",
      "All current product members retain their root-consumer full fallback.",
      "Raw logs and temporary fixture targets are retained; no product target is cleaned.",
      "Deadlines use the existing owned-process supervisor; cleanup failures are reported, not assumed successful."] };
  const sourcePaths = [...PRODUCTION_SOURCES, "scripts/agent-plan-cargo-acceptance.mjs",
    "scripts/fixtures/ci-plan-real-cargo-fixture.mjs", "scripts/fixtures/ci-plan-fixture.mjs"];
  const sourceFiles = sourcePaths.map(path => ({ path, sha256: hash(readFileSync(join(SOURCE_ROOT, path))) }));
  result.source.files = sourceFiles;
  result.source.digest = hash(JSON.stringify(sourceFiles));
  const slash = text => String(text).replaceAll("\\", "/");
  const aliases = new Map([[process.execPath, "$node"], [runRoot, "$acceptance"],
    [workRoot, "$fixture-root"], [SOURCE_ROOT, "$source"]]);
  // A PATH alias is a display alias only when it resolves to this exact Node installation.
  const nodeRealPath = realpathSync(process.execPath);
  const comparable = path => process.platform === "win32" ? slash(path).toLowerCase() : path;
  aliases.set(nodeRealPath, "$node");
  const pathKey = Object.keys(baseEnvironment).find(key =>
    process.platform === "win32" ? key.toUpperCase() === "PATH" : key === "PATH");
  for (let directory of (baseEnvironment[pathKey] ?? "").split(delimiter)) {
    if (process.platform === "win32" && directory.startsWith('"') && directory.endsWith('"')) directory = directory.slice(1, -1);
    if (!isAbsolute(directory)) continue;
    const candidate = join(directory, process.platform === "win32" ? "node.exe" : "node");
    try {
      if (comparable(realpathSync(candidate)) === comparable(nodeRealPath)) aliases.set(candidate, "$node");
    } catch { /* Missing or inaccessible candidates do not establish an alias. */ }
  }
  function publicPath(value) {
    let text = slash(value);
    for (const [path, label] of [...aliases].sort((a, b) => b[0].length - a[0].length)) {
      const escaped = slash(path).replace(/[.*+?^{}$()|[\]\\]/g, "\\$&");
      text = text.replace(new RegExp(escaped, process.platform === "win32" ? "gi" : "g"), () => label);
    }
    return text;
  }
  function measurementSummary(records) {
    const lines = values => values.map(line => {
      assert(typeof line === "string" && line.length < 512 && /^(?:Finished\s|test result:)/.test(line),
        "Measurements must use the existing bounded Cargo summary-line schema.");
      return publicPath(line);
    });
    return records.map(record => {
      const command = publicPath(record.command);
      assert(!isAbsolute(command), "An unverified absolute executable path cannot enter the public receipt.");
      return {
        label: record.label, command, seconds: record.seconds,
        exitCode: record.exitCode, childExitCode: record.childExitCode,
        target: record.target, features: record.features, profile: record.profile,
        cargo: { compilingUnits: record.cargo.compilingUnits, checkingUnits: record.cargo.checkingUnits,
          freshUnits: record.cargo.freshUnits, finished: lines(record.cargo.finished), testResults: lines(record.cargo.testResults) },
      };
    });
  }
  let commandNumber = 0, currentScenario = "preflight";
  const commands = [];
  async function invoke(command, argv, { cwd = SOURCE_ROOT, env = baseEnvironment,
    label = "command", allowFailure = false, timeoutMs = 60_000 } = {}) {
    const number = ++commandNumber, started = performance.now(), controller = new AbortController();
    let deadlineExceeded = false, outputLimitExceeded = false, bytes = 0, error, output;
    const stdout = [], stderr = [];
    const collect = chunks => chunk => {
      bytes += Buffer.byteLength(chunk);
      if (bytes > 64 * 1024 * 1024) { outputLimitExceeded = true; controller.abort(); }
      else chunks.push(chunk);
    };
    const deadline = setTimeout(() => { deadlineExceeded = true; controller.abort(); }, timeoutMs);
    try {
      output = await runStreamingCommand(command, argv, { cwd, env, signal: controller.signal,
        write: collect(stdout), writeError: collect(stderr) });
    } catch (failure) {
      error = failure;
    } finally {
      clearTimeout(deadline);
    }
    const out = stdout.join(""), err = stderr.join("");
    writeFileSync(join(raw, number + "-stdout.log"), out);
    writeFileSync(join(raw, number + "-stderr.log"), err);
    if (error) writeFileSync(join(raw, number + "-supervisor-error.log"), String(error.stack ?? error));
    commands.push({ number, scenario: currentScenario, label, command: publicPath(command),
      args: argv.map(publicPath), cwd: publicPath(cwd), exitCode: output?.status ?? null,
      signal: output?.signal ?? null, aborted: output?.aborted ?? false,
      supervisorError: Boolean(error), timeoutMs, deadlineExceeded, outputLimitExceeded,
      seconds: (performance.now() - started) / 1000, stdoutSha256: hash(out), stderrSha256: hash(err) });
    assert(!error && !deadlineExceeded && !outputLimitExceeded && !output?.aborted
      && !output?.signal && Number.isInteger(output?.status),
    "Real command did not exit normally; inspect ignored raw log number " + number + ".");
    if (!allowFailure) assert.equal(output.status, 0, "Real command failed; inspect ignored raw log number " + number + ".");
    return { status: output.status, stdout: out, stderr: err, signal: output.signal, error };
  }
  function scenarioEnvironment(fixtureName, scenario) {
    const directory = ownedPath(runRoot, join(runRoot, "evidence", fixtureName, scenario));
    assert(!existsSync(directory), "Every scenario must own a new measurement directory.");
    mkdirSync(directory, { recursive: true });
    const target = ownedPath(workRoot, join(workRoot, "targets", fixtureName + " target 한글"));
    mkdirSync(target, { recursive: true });
    const sentinel = join(target, "acceptance-sentinel");
    if (!existsSync(sentinel)) writeFileSync(sentinel, "preserve this fixture target\n");
    return { ...baseEnvironment, CARGO_TARGET_DIR: target,
      AKRA_CI_MEASUREMENTS: ownedPath(runRoot, join(directory, "measurements")),
      AKRA_NATIVE_PROGRESS_FILE: ownedPath(runRoot, join(directory, "native-progress.jsonl")) };
  }
  function publicReceipt() {
    // Only structured, allowlisted fields are published. Absolute host paths stay in raw logs.
    const normalized = JSON.stringify(result, (_key, value) => typeof value === "string" ? publicPath(value) : value, 2) + "\n";
    for (const path of [SOURCE_ROOT, workRoot, runRoot, process.execPath, process.env.USERPROFILE,
      process.env.HOME, process.env.CARGO_HOME, process.env.RUSTUP_HOME].filter(path => path && isAbsolute(path) && path.length > 1)) {
      assert(!normalized.toLowerCase().includes(slash(path).toLowerCase()),
        "The public receipt must not disclose an absolute host path.");
    }
    return normalized;
  }
  const record = value => { result.scenarios.push(value); writeFileSync(join(runRoot, "receipt.json"), publicReceipt()); };
  try {
    const git = async argv => (await invoke("git", argv, { label: "source-git" })).stdout.trim();
    result.source.repositoryHead = await git(["rev-parse", "HEAD"]);
    result.source.dirty = (await git(["status", "--porcelain"])).length > 0;
    result.source.exactHarnessCommitClaimed = false;
    result.tools = { node: process.version, cargo: (await invoke("cargo", ["--version"])).stdout.trim(),
      rustc: (await invoke(baseEnvironment.RUSTC || "rustc", ["-vV"])).stdout.trim(),
      git: await git(["--version"]) };
    assert(result.tools.cargo.includes(toolchain) && result.tools.rustc.includes(toolchain),
      "Acceptance must use the repository's installed Rust toolchain.");
    const host = /^host: (.+)$/m.exec(result.tools.rustc)?.[1];
    assert(host && (process.platform === "win32" ? host === "x86_64-pc-windows-msvc" : host === "x86_64-unknown-linux-gnu"),
      "Acceptance must use the supported native host.");
    let bash = "bash", powershell;
    if (process.platform === "win32") {
      bash = resolve(await git(["--exec-path"]), "..", "..", "..", "bin", "bash.exe");
      const systemRoot = process.env.SystemRoot ?? process.env.SYSTEMROOT;
      assert(systemRoot && isAbsolute(systemRoot), "Windows SystemRoot must be available.");
      powershell = join(systemRoot, "System32", "WindowsPowerShell", "v1.0", "powershell.exe");
      aliases.set(bash, "$git-bash");
      aliases.set(powershell, "$powershell");
    }
    result.tools.bash = (await invoke(bash, ["--version"])).stdout.split(/\r?\n/)[0];
    result.environment = { gitVariablesRemoved: !Object.keys(baseEnvironment).some(key => /^GIT_/i.test(key)),
      cargoHomePreserved: baseEnvironment.CARGO_HOME === process.env.CARGO_HOME,
      rustupHomePreserved: baseEnvironment.RUSTUP_HOME === process.env.RUSTUP_HOME,
      targetOwnedByAcceptance: true, inheritedMeasurementPathsUsed: false };
    async function nodeCommand(fixture, argv, env, label, allowFailure = false) {
      // Match the native Bash wrapper's Cargo environment when generating/recollecting saved plans.
      const prefix = 'if [[ -f "$HOME/.cargo/env" ]]; then . "$HOME/.cargo/env"; fi; exec "$@"';
      return process.platform === "linux"
        ? invoke(bash, ["-c", prefix, "acceptance-node", process.execPath, ...argv],
          { cwd: fixture.directory, env, label, allowFailure })
        : invoke(process.execPath, argv, { cwd: fixture.directory, env, label, allowFailure });
    }
    async function jsonPlan(fixture, env, extra = []) {
      return JSON.parse((await nodeCommand(fixture, ["scripts/agent-plan.mjs", "--json", ...extra], env, "plan-only")).stdout);
    }
    async function wrapper(fixture, env, kind, { base, savedPlan, allowFailure = false } = {}) {
      let command, argv;
      if (kind === "powershell") {
        command = powershell;
        argv = ["-NoProfile", "-File", join(fixture.directory, "scripts/check_native_pr.ps1"), "-Mode", "Changed",
          ...(savedPlan ? ["-PlanFile", savedPlan] : ["-TargetTriple", host, ...(base ? ["-Base", base] : [])])];
      } else {
        command = bash;
        const script = kind === "portable" ? "check_windows_portable.sh" : "check_native_pr.sh";
        argv = [join(fixture.directory, "scripts", script), "--changed",
          ...(savedPlan ? ["--plan", savedPlan] : [...(kind === "portable" ? [] : ["--target", host]),
            ...(base ? ["--base", base] : [])])];
      }
      return invoke(command, argv, { cwd: fixture.directory, env, label: kind + "-changed", allowFailure, timeoutMs: 180_000 });
    }
    async function fixture(name, contracts = false) {
      currentScenario = name + "-setup";
      console.log("Preparing " + name + " with real Git/Cargo.");
      const env = scenarioEnvironment(name, "setup");
      const f = await createRealCargoFixture({
        directory: ownedPath(workRoot, join(workRoot, "fixtures", name + " workspace 한글")),
        sourceRoot: SOURCE_ROOT, env, invoke, contracts });
      f.name = name;
      const copied = PRODUCTION_SOURCES.map(path => ({ path, sha256: hash(readFileSync(join(f.directory, path))) }));
      assert.deepEqual(copied, sourceFiles.slice(0, PRODUCTION_SOURCES.length));
      result.fixtures.push({ name, head: f.head, tree: f.tree, dev: f.dev, prerelease: f.prerelease,
        contracts, copiedSourceDigest: hash(JSON.stringify(copied)), gitHooksSigningFsmonitorDisabledLocally: true });
      return f;
    }
    async function ciPlan(f, env) {
      const directory = join(f.directory, "artifacts", "ci-plan");
      await nodeCommand(f, ["scripts/ci-workflow-plan.mjs", "create", "--directory", directory], {
        ...env, GITHUB_SHA: f.head, GITHUB_EVENT_NAME: "pull_request", AKRA_CI_BASE_SHA: f.dev,
      }, "real-ci-planner");
      return { plan: readJson(join(directory, "plan.json")), matrix: readJson(join(directory, "matrix.json")) };
    }
    async function verifySuccess(f, env, kind, expectedPackages, options = {}) {
      currentScenario = f.name + "-" + kind + (options.base ? "-explicit-base" : "");
      console.log("Running " + currentScenario + " with real production scripts.");
      const plan = await jsonPlan(f, env, ["--target", host, ...(options.base ? ["--base", options.base] : [])]);
      assert.equal(plan.mode, "selective");
      assert.deepEqual(sorted(plan.testPackages.map(pkg => pkg.name)), sorted(expectedPackages));
      const output = await wrapper(f, env, kind, options);
      assert(output.stdout.includes("Selected validation passed."));
      assert(!output.stdout.includes("Full validation passed"));
      const evidence = nativeEvidence(output.stdout, plan, { contract: f.ownership.contracts.length > 0 });
      const measurements = readJsonLines(join(env.AKRA_CI_MEASUREMENTS, "steps.jsonl"));
      const announced = output.stdout.split(/\r?\n/).map(line =>
        /^Validation plan ([a-f0-9]{64}) \(selective\)$/.exec(line)?.[1]).filter(Boolean);
      assert.equal(announced.length, 1, "The actual wrapper must announce exactly one complete selective plan hash.");
      const executionPlanHash = announced[0];
      assert(measurements.length > 0 && measurements.every(row =>
        row.label.startsWith("local-" + executionPlanHash.slice(0, 12) + "-")),
      "Every measurement must belong to the plan announced by the actual wrapper.");
      for (const pkg of expectedPackages) for (const feature of plan.configuration.features) {
        assert(measurements.some(row => row.label.endsWith("-tests-" + pkg + "-" + feature)));
      }
      assert(measurements.every(row => row.exitCode === 0));
      assert.equal(readFileSync(join(env.CARGO_TARGET_DIR, "acceptance-sentinel"), "utf8"), "preserve this fixture target\n");
      assert(fileInventory(env.CARGO_TARGET_DIR).some(path => path.split(sep).includes("incremental")),
        "Actual incremental artifacts must exist.");
      record({ id: currentScenario, wrapper: kind, expectedPackages, exitCode: output.status,
        inspectedPlanHash: plan.planHash, executionPlanHash,
        evidence, measurements: measurementSummary(measurements), targetSentinelPreserved: true,
        incrementalFilesObserved: true });
      return evidence;
    }

    const parity = await fixture("clean-parity");
    currentScenario = "plan-only-and-clean-parity";
    const planEnv = scenarioEnvironment(parity.name, "plan-only");
    const watched = [...(await parity.git(["ls-files", "-z"])).split("\0").filter(Boolean).map(path => join(parity.directory, path)),
      join(parity.directory, ".git", "index"), ...fileInventory(planEnv.CARGO_TARGET_DIR)];
    const before = fileSnapshot(watched);
    const local = await jsonPlan(parity, planEnv);
    await nodeCommand(parity, ["scripts/agent-plan.mjs", "--explain"], planEnv, "explain-only");
    assert.deepEqual(fileSnapshot(watched), before);
    assert.deepEqual(fileInventory(planEnv.CARGO_TARGET_DIR), [join(planEnv.CARGO_TARGET_DIR, "acceptance-sentinel")]);
    assert.equal(local.mode, "selective");
    assert.equal(local.baseSha, parity.dev);
    assert.deepEqual(local.testPackages.map(pkg => pkg.name), ["leaf"]);
    const olderBase = await jsonPlan(parity, planEnv, ["--base", "origin/prerelease"]);
    assert.deepEqual(sorted(olderBase.testPackages.map(pkg => pkg.name)), ["leaf", "other"]);
    const ci = await ciPlan(parity, planEnv);
    assert.equal(ci.matrix.mode, "selective");
    assert.equal(ci.plan.sourceSha, local.sourceSha);
    assert.equal(ci.plan.baseSha, local.baseSha);
    assert.deepEqual(ci.plan.testPackages, local.testPackages);
    const os = process.platform === "win32" ? "windows" : "linux";
    const actualRows = ci.matrix.rows.filter(row => row.os === os);
    const targets = plannedTargets(local);
    const expectedRows = targets.flatMap(target => local.configuration.features.map(feature =>
      JSON.stringify([target.package, target.kind, target.name, feature])));
    assert.deepEqual(sorted(actualRows.map(row => JSON.stringify([row.package, row.target.kind, row.target.name, row.features]))),
      sorted(expectedRows));
    record({ id: currentScenario, noBuildOrTrackedMutation: true, base: local.baseSha, source: local.sourceSha,
      localPlanHash: local.planHash, ciPlanHash: ci.plan.planHash, ciMatrixHash: ci.matrix.matrixHash,
      matchedHostRows: actualRows.length, packageTargets: targets, explicitOlderBasePackages: ["leaf", "other"] });
    const primary = process.platform === "win32" ? "powershell" : "bash";
    const observed = await verifySuccess(parity, scenarioEnvironment(parity.name, "default"), primary, ["leaf"]);
    await verifySuccess(parity, scenarioEnvironment(parity.name, "explicit-base"), primary, ["leaf", "other"], { base: "origin/prerelease" });
    if (process.platform === "win32") {
      await verifySuccess(parity, scenarioEnvironment(parity.name, "git-bash"), "bash", ["leaf"]);
      await verifySuccess(parity, scenarioEnvironment(parity.name, "git-bash-portable"), "portable", ["leaf"]);
    }

    // Supplement the unmodified wrapper runs with real warm Cargo JSON and libtest --list evidence.
    currentScenario = "actual-artifact-inventory";
    const inventoryEnv = scenarioEnvironment(parity.name, currentScenario), inventories = [];
    const metadata = JSON.parse((await invoke("cargo", ["metadata", "--locked", "--format-version", "1", "--all-features"],
      { cwd: parity.directory, env: inventoryEnv, label: "actual-metadata" })).stdout);
    const leafPackage = metadata.packages.find(pkg => pkg.name === "leaf");
    for (const target of targets.filter(row => row.kind !== "doc")) {
      const request = { packageId: leafPackage.id, package: "leaf", target };
      const built = await invoke("cargo", ["test", "--locked", "--package", leafPackage.id,
        ...(target.kind === "lib" ? ["--lib"] : ["--" + target.kind, target.name]), "--all-features",
        "--target", host, "--no-run", "--message-format=json"],
      { cwd: parity.directory, env: inventoryEnv, label: "actual-cargo-json", timeoutMs: 120_000 });
      const executable = exactTestExecutable(built.stdout, request);
      assert(below(inventoryEnv.CARGO_TARGET_DIR, executable), "Cargo test executable must belong to the fixture target.");
      const names = parseTestInventory((await invoke(executable, ["--list", "--format", "terse"],
        { cwd: parity.directory, env: inventoryEnv, label: "actual-test-inventory" })).stdout);
      const ignored = parseTestInventory((await invoke(executable, ["--list", "--ignored", "--format", "terse"],
        { cwd: parity.directory, env: inventoryEnv, label: "actual-ignored-inventory" })).stdout);
      const passed = observed.cases.filter(row => row.features === "all" && row.target.kind === target.kind
        && row.target.name === target.name).map(row => row.name);
      assert.deepEqual(sorted(passed), sorted(names.filter(name => !ignored.includes(name))));
      inventories.push({ target, executable: publicPath(executable), names, ignored });
    }
    record({ id: currentScenario, supplementalWarmObservation: true, productionWrapperUnmodified: true, inventories });

    const contracts = await fixture("local-contracts", true);
    currentScenario = "unsupported-ci-contract";
    const contractPlanEnv = scenarioEnvironment(contracts.name, "ci-full");
    const unsupported = await ciPlan(contracts, contractPlanEnv);
    assert.equal(unsupported.matrix.mode, "full");
    assert(unsupported.matrix.fallbackReasons.some(reason => reason.startsWith("unsupported-contract-condition:")));
    record({ id: currentScenario, fixtureHead: contracts.head, fallbackReasons: unsupported.matrix.fallbackReasons,
      rows: unsupported.matrix.rows.length });
    await addDirtyCargoInputs(contracts);
    await invoke("cargo", ["fmt", "--all"], { cwd: contracts.directory, env: contractPlanEnv, label: "dirty-fixture-format" });
    currentScenario = "dirty-union";
    const dirtyEnv = scenarioEnvironment(contracts.name, "dirty-union");
    const collectCode = 'import {collectPlanInput} from "../../scripts/ci-plan-inputs.mjs"; '
      + 'console.log(JSON.stringify(collectPlanInput({cwd:process.cwd(),environment:process.env,offline:true}).changes));';
    const collectPath = "artifacts/acceptance/collect-dirty-inputs.mjs";
    contracts.write(collectPath, collectCode + "\n");
    const changes = JSON.parse((await nodeCommand(contracts, [collectPath], dirtyEnv, "actual-dirty-inputs")).stdout);
    const paths = new Set(changes.flatMap(change => [change.path, change.oldPath].filter(Boolean)));
    for (const path of ["committed.rs", "staged.rs", "unstaged.rs", "deleted.rs", "rename me.rs", "이름 changed.rs", "untracked 한글.rs"]) {
      assert(paths.has("crates/leaf/src/" + path), "Dirty inventory must include " + path);
    }
    assert(changes.some(change => change.status.startsWith("R") && change.oldPath.endsWith("rename me.rs")
      && change.path.endsWith("이름 changed.rs")));
    assert(changes.some(change => change.status === "D" && change.path.endsWith("deleted.rs")));
    const dirtyPlan = await jsonPlan(contracts, dirtyEnv);
    assert.equal(dirtyPlan.mode, "selective");
    assert.deepEqual(dirtyPlan.testPackages.map(pkg => pkg.name), ["leaf"]);
    record({ id: currentScenario, changes, planHash: dirtyPlan.planHash, sourceSha: dirtyPlan.sourceSha,
      observer: { path: collectPath, sha256: hash(collectCode + "\n") } });
    await verifySuccess(contracts, scenarioEnvironment(contracts.name, "dirty-run"), primary, ["leaf"]);

    for (const mutation of ["source", "manifest", "index"]) {
      currentScenario = "stale-" + mutation;
      const env = scenarioEnvironment(parity.name, currentScenario);
      const saved = await jsonPlan(parity, env, ["--target", host]);
      const savedPath = ownedPath(runRoot, join(raw, currentScenario + "-plan.json"));
      writeJson(savedPath, saved);
      const path = mutation === "manifest" ? "crates/leaf/Cargo.toml" : "crates/leaf/src/staged.rs";
      const old = readFileSync(join(parity.directory, path));
      parity.write(path, Buffer.concat([old, Buffer.from(mutation === "manifest" ? "\n# stale manifest\n" : "\n// stale source\n")]));
      if (mutation === "index") { await parity.git(["add", path]); parity.write(path, old); }
      const output = await wrapper(parity, env, primary, { savedPlan: savedPath, allowFailure: true });
      assert(output.status > 0 && (output.stdout + output.stderr).includes("stale validation plan"));
      assert(!output.stdout.includes("argv: "));
      assert.equal(readJsonLines(join(env.AKRA_CI_MEASUREMENTS, "steps.jsonl")).length, 0);
      assert.equal(readJsonLines(env.AKRA_NATIVE_PROGRESS_FILE).length, 0);
      parity.write(path, old);
      if (mutation === "index") await parity.git(["reset", "-q", "HEAD", "--", path]);
      record({ id: currentScenario, wrapperExitCode: output.status, validationCommands: 0,
        metadataRecollectionMaySpawn: true });
    }

    currentScenario = "real-test-failure";
    introduceFailingTest(parity);
    const failureEnv = scenarioEnvironment(parity.name, currentScenario);
    const failure = await wrapper(parity, failureEnv, primary, { allowFailure: true });
    const failedMeasurements = readJsonLines(join(failureEnv.AKRA_CI_MEASUREMENTS, "steps.jsonl"));
    const failedProgress = readJsonLines(failureEnv.AKRA_NATIVE_PROGRESS_FILE);
    assert(failure.status > 0);
    assert(failedMeasurements.some(row => /-tests-leaf-/.test(row.label) && Number.isInteger(row.exitCode) && row.exitCode > 0));
    assert(failedProgress.some(row => row.phase === "finished" && row.status === "failed" && row.package === "leaf"));
    assert(!failedMeasurements.some(row => row.label.includes("-clippy-")));
    assert(!failure.stdout.includes("Selected validation passed."));
    record({ id: currentScenario, wrapperExitCode: failure.status, reachedNativeTestFailure: true,
      laterClippyRan: false, measurements: measurementSummary(failedMeasurements) });

    currentScenario = "source-stability";
    assert.deepEqual(sourcePaths.map(path => ({ path, sha256: hash(readFileSync(join(SOURCE_ROOT, path))) })), sourceFiles);
    result.status = "passed";
  } catch (error) {
    result.status = "failed";
    result.failure = { code: "ACCEPTANCE_FAILED", scenario: currentScenario };
    writeFileSync(join(raw, "failure.txt"), String(error.stack ?? error));
    process.exitCode = 1;
  } finally {
    result.finishedAt = new Date().toISOString();
    result.commands = commands;
    writeFileSync(join(runRoot, "receipt.json"), publicReceipt());
    console.log("Acceptance " + result.status + ": " + relative(SOURCE_ROOT, join(runRoot, "receipt.json")).split(sep).join("/"));
  }
  return result;
}
if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  main().catch(() => { console.error("Acceptance failed before a complete receipt could be written."); process.exitCode = 1; });
}
