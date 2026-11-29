import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import test from "node:test";
import { collectPlanInput } from "./ci-plan-inputs.mjs";
import { createPlanFixture, fixtureGit, writeFixtureFile } from "./fixtures/ci-plan-fixture.mjs";

test("reads an immutable base archive and leaves the source/index/lock/target unchanged", () => {
  const fixture = createPlanFixture();
  try {
    const source = readFileSync(join(fixture.cwd, "crates/leaf/src/lib.rs"));
    const lock = readFileSync(join(fixture.cwd, "Cargo.lock"));
    const index = readFileSync(join(fixture.cwd, ".git/index"));
    const status = fixtureGit(fixture.cwd, ["status", "--porcelain"]);
    fixture.environment.CARGO_TARGET_DIR = join(fixture.cwd, "target/preserved");
    fixture.environment.CARGO_INCREMENTAL = "1";
    writeFixtureFile(fixture.cwd, "target/preserved/sentinel", "keep target\n");
    const request = collectPlanInput({ cwd: fixture.cwd, baseRef: "prerelease" }, fixture.services);
    assert.ok(request.base.metadata.resolve);
    assert.notEqual(resolve(request.base.metadata.workspace_root), resolve(fixture.cwd));
    assert.equal(existsSync(request.base.metadata.workspace_root), false, "temporary archive must be removed");
    assert.deepEqual(readFileSync(join(fixture.cwd, ".git/index")), index);
    assert.deepEqual(readFileSync(join(fixture.cwd, "Cargo.lock")), lock);
    assert.deepEqual(readFileSync(join(fixture.cwd, "crates/leaf/src/lib.rs")), source);
    assert.equal(fixtureGit(fixture.cwd, ["status", "--porcelain"]), status);
    assert.equal(readFileSync(join(fixture.cwd, "target/preserved/sentinel"), "utf8"), "keep target\n");
    assert.equal(fixture.environment.CARGO_INCREMENTAL, "1");
  } finally { fixture.cleanup(); }
});

test("real Cargo metadata does not populate an existing target's compiler cache", (context) => {
  if (["cargo", "rustc"].some((command) => spawnSync(command, ["--version"], { stdio: "ignore" }).error?.code === "ENOENT")) {
    context.skip("Cargo or rustc unavailable");
    return;
  }
  const fixture = createPlanFixture();
  try {
    const target = join(fixture.cwd, "target", "preserved directory");
    writeFixtureFile(fixture.cwd, "target/preserved directory/sentinel", "keep target\n");
    const request = collectPlanInput({
      cwd: fixture.cwd,
      baseRef: "prerelease",
      environment: { ...fixture.environment, CARGO_TARGET_DIR: target, CARGO_INCREMENTAL: "1", CARGO_CACHE_RUSTC_INFO: "1" },
    });
    assert.ok(request.base?.metadata?.resolve);
    assert.deepEqual(readdirSync(target), ["sentinel"]);
    assert.equal(readFileSync(join(target, "sentinel"), "utf8"), "keep target\n");
  } finally { fixture.cleanup(); }
});
