import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

import {
  libraryTestExecutable,
  parseContractArguments,
  runNativeContracts,
  testRuntimeEnvironment,
} from "./run_native_rust_contracts.mjs";

const packageId="opaque:root";
const metadata={workspace_root:process.cwd(),workspace_members:[packageId],packages:[{id:packageId,name:"akra-ade",manifest_path:process.cwd()+"/Cargo.toml",targets:[{name:"akra_ade",kind:["lib"],test:true}]}]};
const ownership={packages:[{name:"akra-ade",state:"active"}],transfers:[]};
const request={packageId,package:"akra-ade",target:{name:"akra_ade",kind:"lib"}};

const artifact = (executable, changes = {}) => ({
  reason: "compiler-artifact",
  package_id: packageId,
  target: { name: "akra_ade", kind: ["lib"] },
  profile: { test: true },
  executable,
  ...changes,
});
const json = (value) => JSON.stringify(value) + "\n";

test("prepares once and executes every filter with identical build options and environment", async () => {
  const calls = [];
  const options = ["--all-features", "--target", "native-host", "--profile", "debugging",
    "--target-dir", "target with spaces", "--timings"];
  const env = { CARGO_TARGET_DIR: "external target", AKRA_FIXTURE: "1", PATH: "original-bin", RUST_TEST_THREADS: "3" };
  let output = "";
  await runNativeContracts([...options, "--", "first::", "second::"], {
    env, metadata, ownership, platform: "win32",
    write(text) { output += text; },
    record() {},
    run(command, args, settings) {
      calls.push({ command, args, settings });
      if (command === "cargo") return { status: 0, stdout: json(artifact("/target/debug/deps/akra-tests")) };
      if (args.includes("--ignored")) return {status:0,stdout:""};
      if (args[0] === "--list") return { status: 0, stdout: "first::passes: test\nsecond::passes: test\n" };
      return { status: 0, stdout: "test result: ok. 1 passed; 0 failed; 0 ignored;\n" };
    },
  });
  assert.equal(calls.length, 5);
  assert.deepEqual(calls[0].args, ["test", "--locked", "--lib", "--package", packageId, "--no-run", "--message-format=json", ...options]);
  assert.deepEqual(calls[0].settings.env, env);
  assert.deepEqual(calls.slice(3).map((call) => call.args), [["first::passes", "--exact", "--nocapture"], ["second::passes", "--exact", "--nocapture"]]);
  assert.ok(calls.slice(1).every((call) => call.settings.env.CARGO_TARGET_DIR === env.CARGO_TARGET_DIR));
  assert.ok(calls.slice(1).every((call) => call.settings.env.AKRA_FIXTURE === "1"));
  assert.ok(calls.slice(1).every((call) => call.settings.env.RUST_TEST_THREADS === "3"));
  assert.match(output, /Native libtest workers: RUST_TEST_THREADS=3/);
});

test("rejects missing, empty, duplicate filters and option injection before compiling", () => {
  for (const args of [
    [], ["--"], ["--", ""], ["--", "--ignored"], ["--", "one", "one"],
    ["--release", "--", "one"], ["--target", "--", "one"],
    ["--target", "--all-features", "--", "one"],
    ["--all-features", "--all-features", "--", "one"],
    ["--all-features", "--features", "x", "--", "one"],
  ]) assert.throws(() => parseContractArguments(args));
  assert.deepEqual(parseContractArguments(["--no-default-features", "--features", "x,y", "--", "one"]),
    { options: ["--no-default-features", "--features", "x,y"], filters: ["one"] });
});

test("only accepts the unique Akra lib test artifact, not dependencies or production binaries", () => {
  const messages = [
    artifact("/other", { target: { name: "dependency", kind: ["lib"] } }),
    artifact("/bin", { target: { name: "akra_ade", kind: ["bin"] } }),
    artifact("/ordinary", { profile: { test: false } }),
    artifact("/actual"),
  ];
  assert.equal(libraryTestExecutable(messages.map(json).join(""), request), "/actual");
  assert.throws(() => libraryTestExecutable(json(messages[0]), request), /reported 0/);
  assert.throws(() => libraryTestExecutable(json(artifact("/one")) + json(artifact("/two")), request), /reported 2/);
  assert.throws(() => libraryTestExecutable("not cargo json\n", request));
});

test("missing filters, all-ignored results, failing builds and failed or signalled tests fail closed", async () => {
  const check = ({ buildStatus = 0, listing = "one::test: test\n", testResult = {} } = {}) => {
    const calls = [];
    const operation = () => runNativeContracts(["--", "one::"], {
      metadata, ownership, write() {},
    record() {},
      run(command, args) {
        calls.push(args);
        if (command === "cargo") return { status: buildStatus, stdout: json(artifact("/test")) };
        if (args.includes("--ignored")) return {status:0,stdout:""};
      if (args[0] === "--list") return { status: 0, stdout: listing };
        return { status: 0, stdout: "test result: ok. 1 passed; 0 failed;\n", ...testResult };
      },
    });
    return { operation, calls };
  };
  for (const scenario of [
    { buildStatus: 1 }, { listing: "other::test: test\n" },
    { testResult: { stdout: "test result: ok. 0 passed; 0 failed; 1 ignored;\n" } },
    { testResult: { status: 1 } },
    { testResult: { status: null, signal: "SIGTERM" } },
    { testResult: { error: new Error("spawn failed") } },
  ]) {
    const { operation, calls } = check(scenario);
    await assert.rejects(operation);
    if (scenario.buildStatus) assert.equal(calls.length, 1);
    if (scenario.listing) assert.equal(calls.length, 3);
  }
});

test("runtime loader paths preserve caller directories and macOS fallback defaults", () => {
  const windows = testRuntimeEnvironment("C:/target/debug/deps/test.exe", { Path: "C:/tools", EXTRA: "yes" }, "win32");
  assert.ok(windows.Path.endsWith(";C:/tools"));
  assert.equal(windows.EXTRA, "yes");
  assert.ok(!("PATH" in windows));
  const mac = testRuntimeEnvironment("/target/debug/deps/test", { HOME: "/Users/test" }, "darwin");
  assert.ok(mac.DYLD_FALLBACK_LIBRARY_PATH.endsWith("/Users/test/lib:/usr/local/lib:/usr/lib"));
});

test("Windows libtest defaults to at most four workers without changing caller overrides", () => {
  const executable = "C:/target/debug/deps/test.exe";
  for (const [parallelism, expected] of [[1, "1"], [2, "2"], [24, "4"]]) {
    const env = { Path: "C:/tools" };
    const runtime = testRuntimeEnvironment(executable, env, "win32", parallelism);
    assert.equal(runtime.RUST_TEST_THREADS, expected);
    assert.deepEqual(env, { Path: "C:/tools" });
  }
  for (const key of ["RUST_TEST_THREADS", "rust_test_threads"]) {
    for (const value of ["1", "16", ""]) {
      const runtime = testRuntimeEnvironment(executable, { Path: "C:/tools", [key]: value }, "win32", 24);
      assert.equal(runtime[key], value);
      assert.deepEqual(Object.keys(runtime).filter((name) => name.toUpperCase() === "RUST_TEST_THREADS"), [key]);
    }
  }
  for (const platform of ["linux", "darwin"]) {
    assert.equal(testRuntimeEnvironment("/target/debug/deps/test", {}, platform, 24).RUST_TEST_THREADS, undefined);
    assert.equal(testRuntimeEnvironment("/target/debug/deps/test", { RUST_TEST_THREADS: "8" }, platform, 24).RUST_TEST_THREADS, "8");
  }
});

test("Windows evidence gate schedules independent fixtures serially without changing other contracts or caller overrides", async (t) => {
  const evidence = "application::service::parallel_mode::tests::distributor::evidence_gate::";
  const postTurn = "application::service::post_turn_evaluation::tests::automatic_verification::";
  const similar = "application::service::parallel_mode::tests::distributor::evidence_gate_extra::";
  const cases = [evidence + "one", evidence + "two", postTurn + "one", similar + "one"];
  const executable = "C:/target/debug/deps/akra-tests.exe";
  const scenarios = [
    { platform: "win32", env: {}, expected: "1" },
    { platform: "win32", env: {}, expected: "1", streaming: true },
    { platform: "win32", env: { RUST_TEST_THREADS: "8" }, expected: "8" },
    { platform: "win32", env: { rust_test_threads: "16" }, expected: "16" },
    { platform: "win32", env: { RUST_TEST_THREADS: "" }, expected: "" },
    { platform: "win32", env: { rust_test_threads: "" }, expected: "" },
    { platform: "linux", env: {}, expected: undefined },
    { platform: "darwin", env: {}, expected: undefined },
    { platform: "linux", env: { RUST_TEST_THREADS: "8" }, expected: "8" },
  ];
  for (const [index, scenario] of scenarios.entries()) {
    await t.test(scenario.platform + " scenario " + index, async () => {
      const env = Object.freeze({ ...scenario.env });
      const executions = [];
      let inventoryEnv;
      let output = "";
      const execute = (args, settings) => {
        executions.push({ args, env: settings.env });
        const names = cases.filter((name) => args.includes("--exact") ? name === args[0] : name.includes(args[0]));
        return { status: 0, stdout: `test result: ok. ${names.length} passed; 0 failed; 0 ignored;\n` };
      };
      const result = await runNativeContracts(["--", evidence, postTurn, similar], {
        env, metadata, ownership, platform: scenario.platform,
        write(text) { output += text; }, record() {},
        ...(scenario.streaming ? { stream: async (_command, args, settings) => execute(args, settings) } : {}),
        run(command, args, settings) {
          if (command === "cargo") return { status: 0, stdout: json(artifact(executable)) };
          if (args.includes("--list")) {
            inventoryEnv = Object.freeze(settings.env);
            return { status: 0, stdout: args.includes("--ignored") ? "" : cases.map((name) => name + ": test\n").join("") };
          }
          return execute(args, settings);
        },
      });
      const evidenceEnv = executions[0].env;
      const keys = Object.keys(evidenceEnv).filter((name) => name.toUpperCase() === "RUST_TEST_THREADS");
      const expectedKey = Object.keys(env).find((name) => name.toUpperCase() === "RUST_TEST_THREADS")
        ?? (scenario.platform === "win32" ? "RUST_TEST_THREADS" : undefined);
      assert.deepEqual(keys, expectedKey ? [expectedKey] : []);
      assert.equal(expectedKey ? evidenceEnv[expectedKey] : undefined, scenario.expected);
      assert.deepEqual(executions.slice(1).map((call) => call.env), [inventoryEnv, inventoryEnv]);
      assert.deepEqual(env, scenario.env);
      assert.deepEqual(result, { preparedTargets: 1, executedGroups: 3, executedTests: 4 });
      if (scenario.platform === "win32") {
        assert.ok(output.includes("Native libtest workers: RUST_TEST_THREADS=" + scenario.expected + "\n"));
      }
    });
  }
});

test("Windows portable entrypoint retains the complete inventory including Vault restore", () => {
  const shell = readFileSync(new URL("./check_windows_portable.sh", import.meta.url), "utf8");
  const powershell = readFileSync(new URL("./check_native_pr.ps1", import.meta.url), "utf8");
  assert.ok(powershell.includes('"scripts/native-rust-contracts.test.mjs"'));
  const filters = [...shell.matchAll(/^\s+'([^']+)'/gm)].map((match) => match[1]);
  assert.equal(filters.length, 129);
  assert.ok(filters.includes("filesystem::issue_creation_journal::"));
  assert.ok(filters.includes("application::service::parallel_mode::tests::issue_automation_flow::"));
  assert.ok(filters.includes("adapter::outbound::issue_code_validator::windows::"));
  assert.equal(new Set(filters).size, 129);
  assert.ok(filters.includes("process_liveness::tests::"));
  assert.ok(filters.includes("adapter::outbound::github::automation::tests::windows_temp::"));
  assert.ok(filters.includes("private_fs::shared_directory_tests::"));
  assert.ok(filters.includes("application::service::evidence_vault_unlock::"));
  for (const filter of [
    "filesystem::vault_fs::",
    "filesystem::evidence_vault_store::",
    "filesystem::evidence_vault_backup::",
    "filesystem::vault_restore_workspace::",
    "adapter::outbound::native_vault_confirmation::",
    "application::port::outbound::vault_native_confirmation_port::",
    "adapter::inbound::desktop_restore_bridge::",
    "application::service::evidence_vault_restore::",
    "application::service::desktop_vault_restore::",
    "composition::desktop_restore::",
  ]) {
    assert.ok(filters.includes(filter), `Windows portable gate is missing ${filter}`);
  }
  assert.ok(filters.includes("host_owned_worker_commit_"));
  assert.ok(filters.includes("provider_credentials"));
  assert.ok(filters.includes("provider_http"));
  assert.ok(filters.includes("adapter::outbound::jira::issue_source::tests::"));
  assert.ok(filters.includes("application::service::issue_collection::tests::jira::"));
  assert.match(shell, /cargo check --workspace --locked --all-features/);
  assert.match(shell, /run_native_rust_contracts\.mjs/);
});

for (const [target, platform] of [["x86_64-pc-windows-msvc", "win32"], ["aarch64-apple-darwin", "darwin"]]) test(target + " portable shards preserve exact cases and run member doctests only once", async () => {
  const evidence = "application::service::parallel_mode::tests::distributor::evidence_gate::";
  const postTurn = "application::service::post_turn_evaluation::tests::automatic_verification::";
  const remainder = "other::";
  const member = {
    id: "opaque:member", name: "member", manifest_path: process.cwd() + "/crates/member/Cargo.toml",
    targets: [{ name: "member", kind: ["lib"], test: true, doctest: true }],
  };
  const rootCases = [evidence + "one", evidence + "two", postTurn + "one", remainder + "one"];
  const memberCases = ["member::ordinary", "member::ignored"];
  const execute = async (shard) => {
    const observed = [];
    const options = shard ? ["--portable-shard", shard] : [];
    await runNativeContracts([
      "--include-members", "--all-features", "--target", target,
      ...options, "--", evidence, postTurn, remainder,
    ], {
      platform, write() {}, record() {},
      metadata: { ...metadata, workspace_members: [packageId, member.id], packages: [...metadata.packages, member] },
      ownership: { ...ownership, packages: [...ownership.packages, { name: member.name, state: "active" }] },
      run(command, args) {
        if (command === "cargo" && args.includes("--doc")) {
          observed.push("member doctest");
          return { status: 0, stdout: "" };
        }
        if (command === "cargo") return { status: 0, stdout: json(artifact("C:/root.exe"))
          + json(artifact("C:/member.exe", { package_id: member.id, target: member.targets[0] })) };
        const root = command === "C:/root.exe";
        const ignored = root ? [] : [memberCases[1]];
        const inventory = root ? rootCases : memberCases;
        if (args.includes("--list")) {
          return { status: 0, stdout: (args.includes("--ignored") ? ignored : inventory).map((name) => name + ": test\n").join("") };
        }
        const prefix = args[0].startsWith("--") ? "" : args[0];
        const cases = inventory.filter((name) => !ignored.includes(name) && (!prefix
          || (args.includes("--exact") ? name === prefix : name.includes(prefix))));
        observed.push(...cases);
        return { status: 0, stdout: `test result: ok. ${cases.length} passed; 0 failed;\n` };
      },
    });
    return observed;
  };
  const verification = await execute("verification");
  const remaining = await execute("remaining");
  assert.deepEqual(verification, rootCases.slice(0, 3));
  assert.deepEqual(remaining, [rootCases[3], memberCases[0], "member doctest"]);
  assert.deepEqual([...verification, ...remaining].sort(), (await execute()).sort());
});

test("portable shards refuse another host and a target without shards", async () => {
  const filters = ["application::service::parallel_mode::tests::distributor::evidence_gate::",
    "application::service::post_turn_evaluation::tests::automatic_verification::"];
  const args = (target) => ["--include-members", "--all-features", "--target", target, "--portable-shard", "remaining", "--", ...filters];
  await assert.rejects(runNativeContracts(args("aarch64-apple-darwin"), { platform: "win32" }), /host of their target/);
  assert.throws(() => parseContractArguments(args("x86_64-unknown-linux-gnu")), /portable target/);
});

test("the native workflow runs both shards of each portable target", () => {
  const workflow = readFileSync(new URL("../.github/workflows/native-pr-checks.yml", import.meta.url), "utf8");
  const shards = [...workflow.matchAll(/- \{ runner: \S+, target: (\S+), label: \S+, shard: (\w+) \}/g)].map(([, target, shard]) => target + " " + shard);
  assert.deepEqual(shards, ["x86_64-pc-windows-msvc remaining", "x86_64-pc-windows-msvc verification",
    "aarch64-apple-darwin remaining", "aarch64-apple-darwin verification"]);
  assert.match(workflow, /--portable-shard "\$AKRA_PORTABLE_SHARD"/);
  assert.match(workflow, /AKRA_WINDOWS_PORTABLE_SHARD: \$\{\{ matrix\.shard \}\}/);
});
