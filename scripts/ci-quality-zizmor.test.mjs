import assert from "node:assert/strict";
import { test } from "node:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ZIZMOR_ARGS, annotations, install, normalize, scan, tokenFreeEnvironment, selfTest } from "./ci-quality-zizmor.mjs";

const policy = JSON.parse(readFileSync(new URL("./ci-quality-policy.json", import.meta.url), "utf8"));
const zizmor = policy.tools.find((tool) => tool.id === "zizmor");

const withWorkflow = (body = "on: push\n") => {
  const root = mkdtempSync(join(tmpdir(), "akra-zizmor-test-"));
  mkdirSync(join(root, ".github", "workflows"), { recursive: true });
  writeFileSync(join(root, ".github", "workflows", "w.yml"), body);
  return root;
};
// A zizmor JSON v1 finding, reduced to the fields the wrapper reads.
const finding = (ident, path, row, severity = "High") => ({
  ident, desc: `${ident} description`, determinations: { severity, confidence: "Medium" },
  locations: [{ symbolic: { key: { Local: { given_path: path } }, annotation: "this step", kind: "Primary" },
    concrete: { location: { start_point: { row, column: 6 } }, feature: "secret-looking snippet" } }],
});
const fakeRun = (stdout, record = {}, stderr = "") => async (tool, command, args, options) => {
  options.stdout.write(stdout);
  options.stderr.write(stderr);
  return { tool: tool.id, execution: "completed", findings: stdout.trim() === "[]" ? "none" : "present",
    coverage: "unverified", publish: "not-attempted", exitCode: 0, seconds: 0.1, args, options, ...record };
};

test("the policy pins zizmor by checksum, keeps it advisory and maps its severity exit codes", () => {
  assert.equal(zizmor.mode, "advisory");
  assert.match(zizmor.pin, /^sha256:[0-9a-f]{64}$/);
  assert.match(zizmor.download, new RegExp(`/v${zizmor.version}/zizmor-x86_64-unknown-linux-gnu\\.tar\\.gz$`));
  assert.deepEqual(zizmor.exitCodes, { clean: [0], findings: [10, 11, 12, 13, 14] });
});

test("zizmor runs offline and ignores config files and inline ignore comments of the scanned tree", () => {
  for (const flag of ["--offline", "--no-config", "--no-ignores", "--strict-collection"]) assert.ok(ZIZMOR_ARGS.includes(flag), flag);
  assert.deepEqual(ZIZMOR_ARGS.slice(ZIZMOR_ARGS.indexOf("--format"), ZIZMOR_ARGS.indexOf("--format") + 2), ["--format", "json"]);
});

test("native release shell steps pass expression values through environment variables and quoted arguments", () => {
  const workflow = readFileSync(new URL("../.github/workflows/release-native-assets.yml", import.meta.url), "utf8")
    .replaceAll("\r\n", "\n");
  const blocks = workflow.split(/^      - name: /m).slice(1);
  const contracts = [
    { name: "Build distributable bundle",
      environment: { RELEASE_TARGET: "${{ matrix.target }}" },
      arguments: ['--target "${RELEASE_TARGET}"'] },
    { name: "Verify packaged bundle",
      environment: { RELEASE_ARCHIVE: "${{ steps.package.outputs.archive }}",
        RELEASE_BUNDLE_DIR: "${{ steps.package.outputs.bundle_dir }}", RELEASE_TARGET: "${{ matrix.target }}" },
      arguments: ['--archive "${RELEASE_ARCHIVE}"', '--bundle-dir "${RELEASE_BUNDLE_DIR}"', '--target "${RELEASE_TARGET}"'] },
    { name: "Smoke test the verified native launcher in an isolated profile",
      environment: { RELEASE_ARCHIVE: "${{ steps.package.outputs.archive }}", RELEASE_TARGET: "${{ matrix.target }}" },
      arguments: ['"$(dirname "${RELEASE_ARCHIVE}")"', '"${RELEASE_TARGET}"'] },
  ];
  for (const contract of contracts) {
    const matches = blocks.filter((block) => block.startsWith(contract.name + "\n"));
    assert.equal(matches.length, 1, contract.name + " must identify one release step");
    const [metadata, ...runBlocks] = matches[0].split(/^        run: \|\n/m);
    assert.equal(runBlocks.length, 1, contract.name + " must have one shell run block");
    assert.match(metadata, /^        shell: bash$/m);
    const environment = metadata.match(/^        env:\n((?:          [^\n]+\n)+)/m)?.[1];
    assert.ok(environment, contract.name + " must bind values in its step environment");
    for (const [name, expression] of Object.entries(contract.environment)) {
      assert.ok(environment.split("\n").includes("          " + name + ": " + expression), name);
    }
    const run = runBlocks[0].split(/\n(?= {0,9}\S)/, 1)[0];
    assert.doesNotMatch(run, /\$\{\{/, contract.name + " must not interpolate expressions into shell source");
    for (const argument of contract.arguments) assert.ok(run.includes(argument), argument);
  }
});

test("the tool environment has no GitHub token", () => {
  const environment = tokenFreeEnvironment({ PATH: "/bin", GITHUB_TOKEN: "x", GH_TOKEN: "y", ZIZMOR_GITHUB_TOKEN: "z",
    ACTIONS_RUNTIME_TOKEN: "r", ACTIONS_ID_TOKEN_REQUEST_TOKEN: "o" });
  assert.deepEqual(environment, { PATH: "/bin", ZIZMOR_OFFLINE: "true" });
});

test("findings become 1-based warning annotations without file snippets", () => {
  const normalized = normalize(finding("cache-poisoning", ".github/workflows/a.yml", 31));
  assert.deepEqual({ ...normalized, message: undefined }, { rule: "cache-poisoning", severity: "High", confidence: "Medium",
    file: ".github/workflows/a.yml", line: 32, column: 7, message: undefined });
  const [line] = annotations([normalized]);
  assert.match(line, /^::warning file=.github\/workflows\/a.yml,line=32,col=7,title=zizmor cache-poisoning \(High\/Medium\)::/);
  assert.ok(!line.includes("secret-looking snippet"));
});

test("a finding without a row or column still gets line and column 1", () => {
  const shape = finding("x", "w.yml", 0);
  delete shape.locations[0].concrete.location.start_point.row;
  assert.deepEqual([normalize(shape).line, normalize(shape).column], [1, 7]);
  shape.locations[0].concrete = undefined;
  assert.deepEqual([normalize(shape).line, normalize(shape).column], [1, 1]);
});

test("a disabled zizmor installs and self-tests nothing", async () => {
  const disabled = { ...policy, tools: policy.tools.map((tool) => tool.id === "zizmor" ? { ...tool, mode: "disabled" } : tool) };
  assert.equal(await install(disabled, "/nonexistent", { fetchImpl: () => { throw new Error("no download expected"); } }), null);
  assert.equal(await selfTest(disabled, "/nonexistent"), null);
});

test("scan counts rules and severities, keeps only locations, and passes a token-free environment", async () => {
  const root = withWorkflow();
  try {
    const lines = [];
    const output = JSON.stringify([finding("cache-poisoning", ".github/workflows/w.yml", 1),
      finding("cache-poisoning", ".github/workflows/w.yml", 5), finding("self-repository", ".github/workflows/w.yml", 2, "Low")]);
    const record = await scan(policy, root, "zizmor", { runToolImpl: fakeRun(output, {}, "::add-mask::x\nfile a\r::stop-commands::t\r\n"), write: (line) => lines.push(line) });
    assert.equal(record.coverage, "offline");
    assert.equal(record.findingCount, 3);
    assert.deepEqual(record.rules, { "cache-poisoning": 2, "self-repository": 1 });
    assert.deepEqual(record.severities, { High: 2, Low: 1 });
    assert.ok(!JSON.stringify(record.results).includes("snippet"));
    assert.equal(record.options.env.GITHUB_TOKEN, undefined);
    assert.equal(record.options.cwd, root);
    assert.deepEqual(record.args.slice(-1), [".github/workflows/w.yml"]);
    // A lone CR ends a line for the runner, so it must split here too.
    assert.deepEqual(lines.slice(0, 3), ["zizmor stderr: ::add-mask::x", "zizmor stderr: file a", "zizmor stderr: ::stop-commands::t"]);
    assert.ok(lines.every((line) => !/^::(add-mask|stop-commands)/.test(line)));
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("no inventory, output that is not JSON, and a failed run are failures, not clean results", async () => {
  const empty = mkdtempSync(join(tmpdir(), "akra-zizmor-empty-"));
  const root = withWorkflow();
  try {
    let started = 0;
    const none = await scan(policy, empty, "zizmor", { runToolImpl: async () => { started += 1; }, write: () => {} });
    assert.equal(none.execution, "failed");
    assert.equal(started, 0);
    const broken = await scan(policy, root, "zizmor", { runToolImpl: fakeRun("thread panicked"), write: () => {} });
    assert.equal(broken.execution, "failed");
    assert.equal(broken.findings, "unknown");
    const failed = await scan(policy, root, "zizmor", { runToolImpl: fakeRun("", { execution: "failed", findings: "unknown" }), write: () => {} });
    assert.equal(failed.coverage, "unknown");
    // Exit code says findings, JSON says none (and the reverse): not trusted.
    const mismatch = await scan(policy, root, "zizmor", { runToolImpl: fakeRun("[]", { findings: "present", exitCode: 13 }), write: () => {} });
    assert.equal(mismatch.execution, "failed");
    const reverse = await scan(policy, root, "zizmor", { runToolImpl: fakeRun(JSON.stringify([finding("x", "w.yml", 0)]), { findings: "none" }), write: () => {} });
    assert.equal(reverse.execution, "failed");
  } finally {
    rmSync(empty, { recursive: true, force: true });
    rmSync(root, { recursive: true, force: true });
  }
});
