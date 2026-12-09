import assert from "node:assert/strict";
import { test } from "node:test";
import { createHash } from "node:crypto";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { annotations, install, installArchive, inventory, scan, selfTest } from "./ci-quality-actionlint.mjs";

const policy = JSON.parse(readFileSync(new URL("./ci-quality-policy.json", import.meta.url), "utf8"));
const actionlint = policy.tools.find((tool) => tool.id === "actionlint");
const temporary = () => mkdtempSync(join(tmpdir(), "akra-actionlint-test-"));

test("the policy pins actionlint and ShellCheck by checksum and keeps actionlint advisory", () => {
  assert.equal(actionlint.mode, "advisory");
  assert.match(actionlint.pin, /^sha256:[0-9a-f]{64}$/);
  assert.match(actionlint.download, new RegExp(`/v${actionlint.version}/actionlint_${actionlint.version}_linux_amd64\\.tar\\.gz$`));
  const shellcheck = actionlint.dependencies.find((entry) => entry.id === "shellcheck");
  assert.match(shellcheck.pin, /^sha256:[0-9a-f]{64}$/);
  assert.match(shellcheck.download, new RegExp(`/v${shellcheck.version}/shellcheck-v${shellcheck.version}\\.linux\\.x86_64\\.tar\\.gz$`));
  assert.deepEqual(actionlint.exitCodes, { clean: [0], findings: [1] });
});

test("inventory covers workflows and local action metadata only", () => {
  const root = temporary();
  try {
    mkdirSync(join(root, ".github", "workflows"), { recursive: true });
    mkdirSync(join(root, ".github", "actions", "setup"), { recursive: true });
    for (const name of ["b.yml", "a.yaml", "notes.md"]) writeFileSync(join(root, ".github", "workflows", name), "");
    writeFileSync(join(root, ".github", "actions", "setup", "action.yml"), "");
    writeFileSync(join(root, ".github", "actions", "setup", "README.md"), "");
    assert.deepEqual(inventory(root), [".github/workflows/a.yaml", ".github/workflows/b.yml", ".github/actions/setup/action.yml"]);
    assert.deepEqual(inventory(join(root, "missing")), []);
    // A link loop or a link out of the tree is not followed.
    symlinkSync("..", join(root, ".github", "actions", "loop"));
    symlinkSync(join(root, ".github", "workflows", "a.yaml"), join(root, ".github", "workflows", "link.yml"));
    assert.deepEqual(inventory(root), [".github/workflows/a.yaml", ".github/workflows/b.yml", ".github/actions/setup/action.yml"]);
    // A linked start directory (.github, .github/workflows, .github/actions) is not followed either.
    const linked = temporary();
    try {
      mkdirSync(join(linked, ".github"));
      symlinkSync(join(root, ".github", "workflows"), join(linked, ".github", "workflows"));
      symlinkSync(join(root, ".github", "actions"), join(linked, ".github", "actions"));
      assert.deepEqual(inventory(linked), []);
      rmSync(join(linked, ".github"), { recursive: true });
      symlinkSync(join(root, ".github"), join(linked, ".github"));
      assert.deepEqual(inventory(linked), []);
    } finally { rmSync(linked, { recursive: true, force: true }); }
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("annotations are warnings and escape workflow command syntax", () => {
  const [line] = annotations([{ filepath: "a:b,c.yml", line: 3, column: 9, kind: "expression", message: "bad 100%\nnext" }]);
  assert.equal(line, "::warning file=a%3Ab%2Cc.yml,line=3,col=9,title=actionlint expression::bad 100%25%0Anext");
});

test("a download with the wrong checksum is refused before extraction", async () => {
  const bytes = Buffer.from("archive");
  const fetchImpl = async () => ({ ok: true, arrayBuffer: async () => bytes });
  let extracted = 0;
  const extract = () => { extracted += 1; return "/bin/tool"; };
  const directory = temporary();
  try {
    const good = `sha256:${createHash("sha256").update(bytes).digest("hex")}`;
    assert.equal(await installArchive({ url: "u", pin: good, binary: "tool" }, directory, { fetchImpl, extract }), "/bin/tool");
    await assert.rejects(installArchive({ url: "u", pin: `sha256:${"0".repeat(64)}`, binary: "tool" }, directory, { fetchImpl, extract }), /checksum mismatch/);
    await assert.rejects(installArchive({ url: "u", pin: good, binary: "tool" }, directory,
      { fetchImpl: async () => ({ ok: false, status: 404 }), extract }), /download failed/);
    assert.equal(extracted, 1);
  } finally { rmSync(directory, { recursive: true, force: true }); }
});

test("a disabled actionlint installs and self-tests nothing", async () => {
  const disabled = { ...policy, tools: policy.tools.map((tool) => tool.id === "actionlint" ? { ...tool, mode: "disabled" } : tool) };
  assert.equal(await install(disabled, "/nonexistent", { fetchImpl: () => { throw new Error("no download expected"); } }), null);
  assert.equal(await selfTest(disabled, "/nonexistent"), null);
});

// A fake runTool prints the given stdout into the scan's collector.
const fakeRun = (stdout, record = {}, stderr = "") => async (tool, command, args, { stdout: sink, stderr: errors }) => {
  sink.write(stdout);
  errors.write(stderr);
  return { tool: tool.id, execution: "completed", findings: stdout.trim() === "[]" ? "none" : "present", coverage: "unverified",
    publish: "not-attempted", exitCode: 0, seconds: 0.1, args, ...record };
};
const fakeShellcheck = (directory, version) => {
  const path = join(directory, "shellcheck");
  writeFileSync(path, `#!/bin/sh\necho "ShellCheck - shell script analysis tool"\necho "version: ${version}"\n`);
  chmodSync(path, 0o755);
  return path;
};

test("scan reports complete coverage only when the pinned ShellCheck answers", async (t) => {
  if (process.platform === "win32") return t.skip("POSIX shell fixture");
  const directory = temporary();
  try {
    const lines = [];
    const finding = { filepath: ".github/workflows/a.yml", line: 1, column: 1, kind: "shellcheck", message: "SC2086" };
    const pinned = fakeShellcheck(directory, "0.11.0");
    const complete = await scan(policy, directory, { actionlint: "actionlint", shellcheck: pinned },
      { runToolImpl: fakeRun(JSON.stringify([finding])), write: (line) => lines.push(line) });
    assert.equal(complete.coverage, "complete");
    assert.equal(complete.findingCount, 1);
    assert.equal(complete.shellcheckFindingCount, 1);
    assert.ok(complete.args.includes(`-shellcheck=${pinned}`));
    assert.equal(lines.length, 1);
    for (const shellcheck of [join(directory, "missing"), fakeShellcheck(join(directory), "0.9.0")]) {
      const partial = await scan(policy, directory, { actionlint: "actionlint", shellcheck }, { runToolImpl: fakeRun("[]"), write: () => {} });
      assert.equal(partial.coverage, "partial");
      // Without the pinned ShellCheck, actionlint is told not to run any ShellCheck.
      assert.ok(partial.args.includes("-shellcheck="));
    }
  } finally { rmSync(directory, { recursive: true, force: true }); }
});

test("output that is not JSON and a failed run are failures, not clean results", async () => {
  const directory = temporary();
  try {
    const broken = await scan(policy, directory, { actionlint: "a", shellcheck: null }, { runToolImpl: fakeRun("panic: oops"), write: () => {} });
    assert.equal(broken.execution, "failed");
    assert.equal(broken.findings, "unknown");
    const failed = await scan(policy, directory, { actionlint: "a", shellcheck: null },
      { runToolImpl: fakeRun("", { execution: "failed", findings: "unknown" }), write: () => {} });
    assert.equal(failed.coverage, "unknown");
    assert.equal(failed.findingCount, 0);
    // Exit code and JSON must agree, and the JSON must be a list.
    const finding = JSON.stringify([{ filepath: "x", line: 1, column: 1, kind: "expression", message: "m" }]);
    for (const [stdout, record] of [["[]", { findings: "present", exitCode: 1 }], [finding, { findings: "none" }], ["{}", {}]]) {
      const result = await scan(policy, directory, { actionlint: "a", shellcheck: null }, { runToolImpl: fakeRun(stdout, record), write: () => {} });
      assert.equal(result.execution, "failed", stdout);
      assert.equal(result.findings, "unknown", stdout);
    }
  } finally { rmSync(directory, { recursive: true, force: true }); }
});

test("scan uses a trusted empty config and keeps tool stderr from issuing workflow commands", async () => {
  const directory = temporary();
  try {
    const lines = [];
    const record = await scan(policy, directory, { actionlint: "a", shellcheck: null },
      { runToolImpl: fakeRun("[]", {}, "::add-mask::x\n::warning::fake\na\r::stop-commands::t\n"), write: (line) => lines.push(line) });
    const config = record.args[record.args.indexOf("-config-file") + 1];
    assert.ok(config && !config.startsWith(directory), "the config must not come from the scanned tree");
    assert.deepEqual(lines, ["actionlint stderr: ::add-mask::x", "actionlint stderr: ::warning::fake", "actionlint stderr: a",
      "actionlint stderr: ::stop-commands::t"]);
    assert.ok(lines.every((line) => !line.startsWith("::")));
  } finally { rmSync(directory, { recursive: true, force: true }); }
});

test("scan reports the finding kinds that the self-test compares", async () => {
  const directory = temporary();
  try {
    const findings = [{ filepath: "x", line: 1, column: 1, kind: "job-needs", message: "m" },
      { filepath: "x", line: 2, column: 1, kind: "expression", message: "m" }, { filepath: "x", line: 3, column: 1, kind: "expression", message: "m" }];
    const record = await scan(policy, directory, { actionlint: "a", shellcheck: null }, { runToolImpl: fakeRun(JSON.stringify(findings)), write: () => {} });
    assert.deepEqual(record.kinds, ["expression", "job-needs"]);
  } finally { rmSync(directory, { recursive: true, force: true }); }
});
