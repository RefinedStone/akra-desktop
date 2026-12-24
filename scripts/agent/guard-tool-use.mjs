#!/usr/bin/env node
// PreToolUse guard for Claude Code (.claude/settings.json) and Codex (.codex/hooks.json) (plan 46 §7.3).
// It reads the hook JSON on stdin and blocks three mistakes with exit 2 and a fix on stderr:
// a GitHub write from a gh login that is not the repo-local login, a push to main, prerelease, or dev,
// and an edit of a generated file. It prevents mistakes; it is not a security boundary.
// Usage: node scripts/agent/guard-tool-use.mjs < hook-input.json. Exit 0 allow, 2 block.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { fixedSystemGit } from "../ci-quality-bench.mjs";

const PROTECTED_BRANCHES = new Set(["main", "prerelease", "dev"]);
const GENERATED = [
  { prefix: "desktop/src/shared/protocol/generated/", fix: "run cd desktop && npm run generate:protocol after a Codex upgrade" },
  { prefix: "desktop/src/shared/kernel-protocol/generated/", fix: "run cd desktop && npm run generate:kernel-protocol" },
  { prefix: "assets/app-server/hub-skills/akra-kernel/SKILL.md", fix: "change scripts/generate-kernel-skill.mjs or the kernel spec, then run node scripts/generate-kernel-skill.mjs" },
  { prefix: "schema/akra-kernel-spec.json", fix: "change the kernel protocol, then run bash scripts/refresh_akra_kernel_spec.sh" },
  { prefix: "docs/plan/README.md", fix: "change the plans, then run node scripts/agent/check-agent-docs.mjs --write" },
];
const GH_WRITE_SUBCOMMANDS = {
  pr: ["create", "merge", "comment", "review", "edit", "close", "reopen", "ready", "lock", "unlock"],
  issue: ["create", "comment", "edit", "close", "reopen", "delete", "lock", "unlock", "transfer", "pin", "unpin"],
  release: ["create", "edit", "delete", "upload"],
  label: ["create", "edit", "delete", "clone"],
  repo: ["edit", "delete", "rename", "archive"],
};
// Known install places, so the guard does not resolve gh through PATH (S4036).
const GH_PATHS = ["/opt/homebrew/bin/gh", "/usr/local/bin/gh", "/usr/bin/gh", "C:/Program Files/GitHub CLI/gh.exe"];

/** Shell words of one command segment; quotes are removed. Enough for the patterns below, not a shell parser. */
function words(segment) {
  return [...segment.matchAll(/"([^"]*)"|'([^']*)'|(\S+)/g)].map((match) => match[1] ?? match[2] ?? match[3]);
}

/** The command without heredoc bodies: their lines are data, such as a commit message, not commands. */
function withoutHeredocs(command) {
  const lines = command.split("\n"), kept = [];
  for (let index = 0; index < lines.length; index += 1) {
    kept.push(lines[index]);
    for (const [, dash, word] of lines[index].matchAll(/(?<!<)<<(?!<)(-?)\s*['"]?([A-Za-z_]\w*)['"]?/g)) {
      while (index + 1 < lines.length && (dash ? lines[index + 1].trim() : lines[index + 1]) !== word) index += 1;
      index += 1;
    }
  }
  return kept.join("\n");
}

/** Simple commands of a shell line: split on ;, &&, ||, |, and new lines outside quotes and heredocs. */
function segments(command) {
  const text = withoutHeredocs(command), parts = [];
  let current = "", quote = null;
  for (let index = 0; index < text.length; index += 1) {
    const char = text[index];
    if (char === "\\" && quote !== "'") {
      current += char + (text[index + 1] ?? "");
      index += 1;
    } else if (quote) {
      if (char === quote) quote = null;
      current += char;
    } else if (char === '"' || char === "'") {
      quote = char;
      current += char;
    } else if (char === ";" || char === "\n" || char === "|" || (char === "&" && text[index + 1] === "&")) {
      parts.push(current);
      current = "";
      if (char !== ";" && char !== "\n" && text[index + 1] === char) index += 1;
    } else {
      current += char;
    }
  }
  parts.push(current);
  return parts.map((part) => words(part.trim())).filter((list) => list.length);
}

/** The words after leading VAR=value assignments and `env`. */
function program(list) {
  let index = 0;
  while (index < list.length && (/^[A-Za-z_][A-Za-z0-9_]*=/.test(list[index]) || list[index] === "env")) index += 1;
  return { assignments: list.slice(0, index), rest: list.slice(index) };
}

/** Each simple command with the directory it runs in: a `cd` carries to the commands after it. */
function commandsIn(command, cwd) {
  let dir = cwd;
  return segments(command).map((list) => {
    const { assignments, rest } = program(list);
    const at = dir;
    if (rest[0] === "cd" && rest[1]) dir = resolve(dir, rest[1]);
    return { assignments, rest, dir: at };
  });
}

/** The git subcommand, its arguments, and the directory after the global options (-C moves it, -c is skipped). */
function gitCall(rest, dir) {
  let index = 1;
  while (index < rest.length && rest[index].startsWith("-")) {
    if (rest[index] === "-C") dir = resolve(dir, rest[index + 1] ?? ".");
    index += rest[index] === "-C" || rest[index] === "-c" ? 2 : 1;
  }
  return { subcommand: rest[index], args: rest.slice(index + 1), dir };
}

/**
 * The protected branch a git push would update, or null. `branch(dir)` gives the branch checked out in dir.
 * A push runs in the checkout that a leading `cd` or `git -C` names, not always in the hook's `cwd`.
 */
export function protectedPush(command, branch, cwd) {
  for (const { rest, dir } of commandsIn(command, cwd)) {
    if (rest[0] !== "git") continue;
    const git = gitCall(rest, dir);
    if (git.subcommand !== "push") continue;
    const { args } = git;
    // These push every local branch, so main, prerelease, or dev may go with them.
    const every = args.find((word) => word === "--all" || word === "--mirror" || word === "--branches");
    if (every) return `every branch (${every})`;
    // The first word is the remote, unless --repo=<remote> names it.
    const refspecs = args.filter((word) => !word.startsWith("-")).slice(args.some((word) => word.startsWith("--repo=")) ? 0 : 1);
    // No refspec pushes the current branch; --tags pushes tags only.
    if (!refspecs.length && !args.includes("--tags")) refspecs.push("HEAD");
    for (const refspec of refspecs) {
      let target = refspec.replace(/^\+/, "").split(":").pop().replace(/^refs\/heads\//, "");
      if (target === "HEAD" || target === "@" || /\$\(|`/.test(target)) target = branch(git.dir);
      if (PROTECTED_BRANCHES.has(target)) return target;
    }
  }
  return null;
}

/** Every gh call in the command that writes to GitHub; a later call may set its own token. */
export function ghWrites(command) {
  const writes = [];
  const isToken = (word) => /^(GH_TOKEN|GITHUB_TOKEN|GH_ENTERPRISE_TOKEN)=/.test(word);
  // An earlier `export GH_TOKEN=...` or `GH_TOKEN=...` line applies to the gh calls after it.
  let tokenSet = false;
  for (const list of segments(command)) {
    const { assignments, rest } = program(list);
    if ((rest[0] === "export" && rest.slice(1).some(isToken)) || (!rest.length && assignments.some(isToken))) tokenSet = true;
    if (rest[0] !== "gh" && !/[\\/]gh(?:\.exe)?$/.test(rest[0] ?? "")) continue;
    // -R or --repo may come before the subcommand: gh -R owner/name pr comment 1.
    const ghWords = rest.slice(1).filter((word, index, all) => !/^(-R|--repo)$/.test(all[index - 1]) && !/^(-R|--repo)(=|$)/.test(word));
    const [group, action] = ghWords;
    const tokenOverride = tokenSet || assignments.some(isToken);
    if (GH_WRITE_SUBCOMMANDS[group]?.includes(action)) {
      writes.push({ call: `gh ${group} ${action}`, tokenOverride });
      continue;
    }
    if (group !== "api") continue;
    const args = ghWords.slice(1);
    if (args.includes("graphql")) {
      // A query read from a file or stdin cannot be checked here, so it counts as a write.
      const fromFile = args.some((word) => /^--input(=|$)/.test(word) || /=@/.test(word));
      if (fromFile) writes.push({ call: "gh api graphql with a query from a file", tokenOverride });
      else if (/\bmutation\b/.test(args.join(" "))) writes.push({ call: "gh api graphql mutation", tokenOverride });
      continue;
    }
    const methodAt = args.findIndex((word) => word === "-X" || word === "--method");
    const method = (methodAt >= 0 ? args[methodAt + 1] : args.find((word) => /^(-X|--method=)/.test(word))?.replace(/^(-X|--method=)/, ""))?.toUpperCase();
    const hasFields = args.some((word) => /^(-f|-F|--field|--raw-field|--input)(=|$)/.test(word) || /^-[fF]\S/.test(word));
    if ((method && method !== "GET") || (!method && hasFields)) writes.push({ call: `gh api ${method ?? "POST"}`, tokenOverride });
  }
  return writes;
}

/** Repository-relative paths that an edit tool or an apply_patch text changes. */
export function editedPaths(input, root) {
  const toolInput = input.tool_input ?? {};
  const base = input.cwd ?? root;
  const paths = [toolInput.file_path, toolInput.notebook_path].filter(Boolean).map((path) => resolve(base, path));
  const command = typeof toolInput.command === "string" ? toolInput.command : "";
  // A shell command applies a patch only when it runs apply_patch, in the directory of its `cd`; quoted patch text is data.
  const patchDir = input.tool_name === "apply_patch"
    ? base
    : command.includes("*** Begin Patch") && commandsIn(command, base).find(({ rest }) => /^(apply_patch|applypatch)$/.test(rest[0] ?? ""))?.dir;
  if (patchDir) {
    for (const [, path] of command.matchAll(/^\*\*\* (?:Update File|Add File|Delete File|Move to): (.+)$/gm)) paths.push(resolve(patchDir, path.trim()));
  }
  return paths.map((absolute) => {
    const top = /^\.\.(?:[\\/]|$)/.test(relative(root, absolute)) ? checkoutOf(absolute, root) : root;
    return relative(top, absolute).replaceAll("\\", "/");
  });
}

/** The checkout that holds a path outside the hook's root, such as a linked worktree edited from the main checkout. */
function checkoutOf(path, fallback) {
  for (let dir = dirname(path); dirname(dir) !== dir; dir = dirname(dir)) {
    if (existsSync(join(dir, ".git"))) return dir;
  }
  return fallback;
}

/** The decision for one hook input. `identity()` gives { active, expected } GitHub logins; `branch(dir)` the branch in dir. */
export function decide(input, { root, identity, branch }) {
  const toolInput = input.tool_input ?? {};
  for (const path of editedPaths(input, root)) {
    const generated = GENERATED.find(({ prefix }) => path === prefix || path.startsWith(prefix));
    if (generated) return { block: true, reason: `${path} is generated. Do not edit it by hand. Fix: ${generated.fix}.` };
  }
  if ((input.tool_name !== "Bash" && input.tool_name !== "PowerShell") || typeof toolInput.command !== "string") return { block: false };
  const command = toolInput.command;
  const pushed = protectedPush(command, branch, input.cwd ?? root);
  if (pushed) {
    return { block: true, reason: `git push to ${pushed} is not allowed. Fix: push a branch and open a PR to dev (skill akra-deliver).` };
  }
  const writes = ghWrites(command);
  if (!writes.length) return { block: false };
  const fix = "Fix: run it through bash .agents/skills/akra-deliver/scripts/gh-write.sh (it calls scripts/gh-akra.sh with the repo-local login).";
  const override = writes.find((write) => write.tokenOverride);
  if (override) return { block: true, reason: `${override.call} sets its own token, so the guard cannot check the login. ${fix}` };
  const [write] = writes;
  const { active, expected } = identity();
  if (!expected) return { block: true, reason: `${write.call}: git config akra.githubLogin is not set. ${fix}` };
  if (active !== expected) {
    return { block: true, reason: `${write.call} would post as ${active ?? "an unknown gh login"}, not ${expected}. ${fix}` };
  }
  return { block: false };
}

function run(file, args, cwd) {
  try {
    return execFileSync(file, args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], timeout: 10_000 }).trim() || null;
  } catch {
    return null;
  }
}

function systemIdentity(root) {
  const gh = GH_PATHS.find((path) => existsSync(path));
  return {
    active: gh ? run(gh, ["api", "user", "--jq", ".login"], root) : null,
    expected: run(fixedSystemGit(), ["-C", root, "config", "--get", "akra.githubLogin"], root),
  };
}

function main() {
  const input = JSON.parse(readFileSync(0, "utf8") || "{}");
  const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
  const branch = (dir) => run(fixedSystemGit(), ["-C", dir, "branch", "--show-current"], root);
  const decision = decide(input, { root, identity: () => systemIdentity(root), branch });
  if (!decision.block) return 0;
  console.error(decision.reason);
  return 2;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = main();
  } catch (error) {
    // A broken guard must not stop all work: allow, and say why.
    console.error(`guard-tool-use: ${error.message}; allowed without a check.`);
    process.exitCode = 0;
  }
}
