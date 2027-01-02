import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { decide, editedPaths } from "./guard-tool-use.mjs";

const root = "/repo";
// POSIX: the default gh is another account. Windows: the native gh is the repo login.
const otherAccount = () => ({ active: "someone-else", expected: "RefinedStone" });
const repoAccount = () => ({ active: "RefinedStone", expected: "RefinedStone" });
const bash = (command) => ({ tool_name: "Bash", tool_input: { command }, cwd: root });

const onFeature = () => "feat/x";
const onDev = () => "dev";
// The session runs on dev in /repo; /wt/main has main and every other checkout a feature branch.
const byCheckout = (dir = root) => ({ "/repo": "dev", "/wt/main": "main" })[dir.replaceAll("\\", "/").replace(/^[A-Za-z]:/, "")] ?? "feat/x";

const table = [
  // [command, identity, blocked?, reason pattern, checked-out branch]
  ["gh pr create --base dev --title-file t --body-file b", otherAccount, true, /would post as someone-else, not RefinedStone/],
  ["gh pr create --base dev --title-file t --body-file b", repoAccount, false],
  ["cd x && gh pr merge 1 --rebase", otherAccount, true, /gh pr merge/],
  ["gh issue comment 5 --body-file r", otherAccount, true, /gh issue comment/],
  ["gh api repos/o/n/issues/1/comments -f body=x", otherAccount, true, /gh api POST/],
  ["gh api -X PATCH repos/o/n/pulls/1", otherAccount, true, /gh api PATCH/],
  ["gh api graphql -f query='mutation{resolveReviewThread(input:{threadId:\"T\"}){thread{id}}}'", otherAccount, true, /mutation/],
  ["GH_TOKEN=abc gh pr comment 1 --body x", repoAccount, true, /sets its own token/],
  ["gh pr comment 1 --body ok && GH_TOKEN=other gh pr merge 1 --rebase", repoAccount, true, /gh pr merge sets its own token/],
  ["export GH_TOKEN=other; gh pr comment 1 --body ok", repoAccount, true, /sets its own token/],
  ["GITHUB_TOKEN=other\ngh pr comment 1 --body ok", repoAccount, true, /sets its own token/],
  // The repository option may come before the subcommand.
  ["gh -R RefinedStone/akra-desktop pr comment 1 --body-file r", otherAccount, true, /gh pr comment/],
  ["gh --repo=o/n issue comment 5 --body x", otherAccount, true, /gh issue comment/],
  ["gh -R o/n pr view 1", otherAccount, false],
  // Reads and the wrappers pass.
  ["gh pr view 1 --json headRefOid", otherAccount, false],
  ["gh pr checks 1 --watch", otherAccount, false],
  ["gh api repos/o/n/pulls/1/comments", otherAccount, false],
  ["gh api graphql -f query='query{viewer{login}}'", otherAccount, false],
  ["gh api graphql -F query=@request.graphql", otherAccount, true, /query from a file/],
  ["gh api graphql --input request.json", otherAccount, true, /query from a file/],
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
  ["git push --repo=origin HEAD:main", repoAccount, true, /git push to main/],
  ["git push --repo origin HEAD:main", repoAccount, true, /git push to main/],
  // A push without a branch name pushes the checked-out branch.
  ["git push", repoAccount, false, null, onFeature],
  ["git push", repoAccount, true, /git push to dev/, onDev],
  ["git push origin HEAD", repoAccount, true, /git push to dev/, onDev],
  ["git push -u origin \"$(git branch --show-current)\"", repoAccount, true, /git push to dev/, onDev],
  ["git push -u origin \"$(git branch --show-current)\"", repoAccount, false, null, onFeature],
  ["git push origin --tags", repoAccount, false, null, onDev],
  // Pushes of every branch can carry a protected one.
  ["git push --all origin", repoAccount, true, /every branch \(--all\)/],
  ["git push --mirror origin", repoAccount, true, /every branch \(--mirror\)/],
  // The branch is read in the checkout that the push uses.
  ["git -C /wt/feat push origin HEAD", repoAccount, false, null, byCheckout],
  ["git -C /wt/main push origin HEAD", repoAccount, true, /git push to main/, byCheckout],
  ["cd /wt/main && git push", repoAccount, true, /git push to main/, byCheckout],
  ["cd /wt/feat && git push -u origin HEAD", repoAccount, false, null, byCheckout],
  ["git push", repoAccount, true, /git push to dev/, byCheckout],
  // Heredoc bodies and quoted text are data, not commands.
  ["git commit -q -F - <<'EOF'\nfix: stop\n\ngh pr merge 12 --rebase\ngit push origin dev\nEOF", otherAccount, false],
  ["cat > notes.md <<-EOF\n\tgh pr comment 3 --body x\n\tEOF\ngit status", otherAccount, false],
  ["git commit -m \"fix; gh pr merge 1\ngit push origin main\"", otherAccount, false],
  ["git commit -q -F - <<'EOF'\nmsg\nEOF\ngh pr merge 1 --rebase", otherAccount, true, /gh pr merge/],
  ["gh api graphql -f query='\nmutation {\n  resolveReviewThread(input:{threadId:\"T\"}) { thread { id } }\n}'", otherAccount, true, /mutation/],
];

for (const [command, identity, blocked, pattern, branch = onFeature] of table) {
  test(`${blocked ? "blocks" : "allows"}: ${JSON.stringify(command)} (${identity === repoAccount ? "repo login" : "other login"}, on ${branch()})`, () => {
    const decision = decide(bash(command), { root, identity, branch });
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
  const shellPatch = bash(`apply_patch <<'EOF'\n${patch}EOF`);
  assert.match(decide(shellPatch, { root, identity: repoAccount }).reason, /generate:kernel-protocol/);
  // A shell patch path is relative to the directory that a cd before apply_patch names.
  const fromDesktop = "*** Begin Patch\n*** Update File: src/shared/protocol/generated/Thread.ts\n@@\n-a\n+b\n*** End Patch\n";
  const cdPatch = bash(`cd desktop && apply_patch <<'PATCH'\n${fromDesktop}PATCH`);
  assert.deepEqual(editedPaths(cdPatch, root), ["desktop/src/shared/protocol/generated/Thread.ts"]);
  assert.match(decide(cdPatch, { root, identity: repoAccount }).reason, /generate:protocol/);
  // A patch quoted in a review comment is data, not an edit.
  const quoted = bash(`gh pr comment 1 --body "${patch}"`);
  assert.deepEqual(editedPaths(quoted, root), []);
  assert.equal(decide(quoted, { root, identity: repoAccount }).block, false);
});

test("the hook matchers send every edit tool to the guard", () => {
  const repo = fileURLToPath(new URL("../..", import.meta.url));
  const matcher = (file, read) => new RegExp(`^(?:${read(JSON.parse(readFileSync(join(repo, file), "utf8")))})$`);
  const codex = matcher(".codex/hooks.json", (config) => config.hooks.PreToolUse[0].matcher);
  for (const tool of ["Bash", "Edit", "Write", "apply_patch"]) assert.match(tool, codex);
  const claude = matcher(".claude/settings.json", (config) => config.hooks.PreToolUse[0].matcher);
  for (const tool of ["Bash", "PowerShell", "Edit", "Write", "MultiEdit", "NotebookEdit"]) assert.match(tool, claude);
});

test("a PowerShell git push is checked the same way as Bash", () => {
  const push = { tool_name: "PowerShell", tool_input: { command: "git push origin main" }, cwd: root };
  assert.equal(decide(push, { root, identity: repoAccount, branch: onFeature }).block, true);
  const status = { tool_name: "PowerShell", tool_input: { command: "git status" }, cwd: root };
  assert.equal(decide(status, { root, identity: repoAccount, branch: onFeature }).block, false);
});

test("a generated file in a linked worktree is blocked when the session runs in the main checkout", () => {
  const place = realpathSync(mkdtempSync(join(tmpdir(), "akra-guard-")));
  try {
    const main = join(place, "main"), worktree = join(place, "worktrees", "slot");
    mkdirSync(join(main, ".git"), { recursive: true });
    mkdirSync(join(worktree, "schema"), { recursive: true });
    writeFileSync(join(worktree, ".git"), "gitdir: ../../main/.git/worktrees/slot\n");
    const edit = { tool_name: "Edit", tool_input: { file_path: join(worktree, "schema/akra-kernel-spec.json") }, cwd: main };
    assert.match(decide(edit, { root: main, identity: repoAccount }).reason, /schema\/akra-kernel-spec\.json is generated/);
    const outside = { tool_name: "Edit", tool_input: { file_path: join(place, "loose/schema/akra-kernel-spec.json") }, cwd: main };
    assert.equal(decide(outside, { root: main, identity: repoAccount }).block, false);
  } finally {
    rmSync(place, { recursive: true, force: true });
  }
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
