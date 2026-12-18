import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { decide, editedPaths } from "./guard-tool-use.mjs";

const root = "/repo";
// POSIX: the default gh is another account. Windows: the native gh is the repo login.
const otherAccount = () => ({ active: "someone-else", expected: "RefinedStone" });
const repoAccount = () => ({ active: "RefinedStone", expected: "RefinedStone" });
const bash = (command) => ({ tool_name: "Bash", tool_input: { command }, cwd: root });

const table = [
  // [command, identity, blocked?, reason pattern]
  ["gh pr create --base dev --title-file t --body-file b", otherAccount, true, /would post as someone-else, not RefinedStone/],
  ["gh pr create --base dev --title-file t --body-file b", repoAccount, false],
  ["cd x && gh pr merge 1 --rebase", otherAccount, true, /gh pr merge/],
  ["gh issue comment 5 --body-file r", otherAccount, true, /gh issue comment/],
  ["gh api repos/o/n/issues/1/comments -f body=x", otherAccount, true, /gh api POST/],
  ["gh api -X PATCH repos/o/n/pulls/1", otherAccount, true, /gh api PATCH/],
  ["gh api graphql -f query='mutation{resolveReviewThread(input:{threadId:\"T\"}){thread{id}}}'", otherAccount, true, /mutation/],
  ["GH_TOKEN=abc gh pr comment 1 --body x", repoAccount, true, /sets its own token/],
  // Reads and the wrappers pass.
  ["gh pr view 1 --json headRefOid", otherAccount, false],
  ["gh pr checks 1 --watch", otherAccount, false],
  ["gh api repos/o/n/pulls/1/comments", otherAccount, false],
  ["gh api graphql -f query='query{viewer{login}}'", otherAccount, false],
  ["gh api -X GET search/code -f q=x", otherAccount, false],
  ["bash scripts/gh-akra.sh pr create --base dev", otherAccount, false],
  ["bash .agents/skills/akra-deliver/scripts/gh-write.sh pr merge 1 --rebase", otherAccount, false],
  // Pushes.
  ["git push origin feat/x", otherAccount, false],
  ["git push -u origin HEAD", otherAccount, false],
  ["git push origin main", repoAccount, true, /git push to main/],
  ["git push origin HEAD:dev", repoAccount, true, /git push to dev/],
  ["git push --force origin +feat/x:refs/heads/prerelease", repoAccount, true, /git push to prerelease/],
  ["git -c core.fsmonitor=false push origin dev", repoAccount, true, /git push to dev/],
  ["git push origin feat/dev-tools", repoAccount, false],
];

for (const [command, identity, blocked, pattern] of table) {
  test(`${blocked ? "blocks" : "allows"}: ${command} (${identity === repoAccount ? "repo login" : "other login"})`, () => {
    const decision = decide(bash(command), { root, identity });
    assert.equal(decision.block, blocked, decision.reason);
    if (pattern) assert.match(decision.reason, pattern);
  });
}

test("a missing repo login blocks a write", () => {
  const decision = decide(bash("gh pr comment 1 --body x"), { root, identity: () => ({ active: "RefinedStone", expected: null }) });
  assert.match(decision.reason, /akra\.githubLogin is not set/);
});

test("edits of generated files are blocked for Claude and Codex", () => {
  const claudeEdit = { tool_name: "Edit", tool_input: { file_path: "/repo/schema/akra-kernel-spec.json" }, cwd: root };
  assert.match(decide(claudeEdit, { root, identity: repoAccount }).reason, /refresh_akra_kernel_spec\.sh/);
  const claudeWrite = { tool_name: "Write", tool_input: { file_path: "docs/plan/README.md" }, cwd: root };
  assert.match(decide(claudeWrite, { root, identity: repoAccount }).reason, /check-agent-docs\.mjs --write/);
  const patch = "*** Begin Patch\n*** Update File: desktop/src/shared/kernel-protocol/generated/index.ts\n@@\n-a\n+b\n*** End Patch\n";
  const codexPatch = { tool_name: "apply_patch", tool_input: { command: patch }, cwd: "/repo/desktop" };
  assert.deepEqual(editedPaths({ ...codexPatch, cwd: root }, root), ["desktop/src/shared/kernel-protocol/generated/index.ts"]);
  assert.match(decide({ ...codexPatch, cwd: root }, { root, identity: repoAccount }).reason, /generate:kernel-protocol/);
  const ordinary = { tool_name: "Edit", tool_input: { file_path: "/repo/src/lib.rs" }, cwd: root };
  assert.equal(decide(ordinary, { root, identity: repoAccount }).block, false);
});

test("the command blocks with exit 2 and a reason, and allows with exit 0", () => {
  const script = fileURLToPath(new URL("./guard-tool-use.mjs", import.meta.url));
  const run = (input) => spawnSync(process.execPath, [script], { input: JSON.stringify(input), encoding: "utf8" });
  const blocked = run(bash("git push origin main"));
  assert.equal(blocked.status, 2);
  assert.match(blocked.stderr, /git push to main is not allowed/);
  const allowed = run(bash("git status"));
  assert.equal(allowed.status, 0);
  assert.equal(allowed.stderr, "");
});
