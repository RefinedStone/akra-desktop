import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { newFeatures } from "./new-features.mjs";

// git 훅에서 돌리면 `GIT_DIR` 이 실제 저장소를 가리킨다. 그대로 두면 아래의 커밋이 그곳에 생긴다.
for (const name of Object.keys(process.env)) if (name.startsWith("GIT_")) delete process.env[name];

test("lists the Desktop features of the last 30 days, newest first", () => {
  const folder = mkdtempSync(join(tmpdir(), "akra-new-features-"));
  try {
    assert.deepEqual(newFeatures(folder), []);
    const git = (args, date) => execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@example.com", ...args],
      { cwd: folder, windowsHide: true, stdio: "ignore", env: { ...process.env, ...(date && { GIT_COMMITTER_DATE: date }) } });
    git(["init", "-q"]);
    const commit = (title, date) => git(["commit", "-q", "--allow-empty", "-m", title], date);
    commit("feat(desktop): old", new Date(Date.now() - 40 * 86_400_000).toISOString());
    for (const title of ["feat(desktop): first (#12)", "fix(desktop): a fix", "feat(cli): another part", "feat(desktop)!: second"]) commit(title);
    assert.deepEqual(newFeatures(folder).map(({ title }) => title), ["second", "first"]);
    assert.match(newFeatures(folder)[0].id, /^[0-9a-f]{40}$/);
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});
