import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { checkAgentDocs, frontMatter, indexedSkills, MAX_ROOT_LINES } from "./check-agent-docs.mjs";

const repositoryRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const temporaryRoots = [];
after(() => temporaryRoots.forEach((root) => rmSync(root, { recursive: true, force: true })));

const MAP = "# Guide\n";
const PLAIN_SKILL = "---\nname: akra-demo\ndescription: Use when the demo runs. Not for other work.\n---\n";
const SKILL = `${PLAIN_SKILL}\nRun \`bash scripts/run.sh\`. Read \`scripts/owners.json\`.\n`;

/** A temporary git repository with the given files. `links` maps a link path to its target. */
function repository(files, links = {}) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "agent-docs-")));
  temporaryRoots.push(root);
  execFileSync("git", ["-c", "core.fsmonitor=false", "init", "-q", root]);
  for (const [file, text] of Object.entries(files)) {
    mkdirSync(dirname(join(root, file)), { recursive: true });
    writeFileSync(join(root, file), text);
  }
  for (const [link, target] of Object.entries(links)) {
    mkdirSync(dirname(join(root, link)), { recursive: true });
    symlinkSync(target, join(root, link));
  }
  return root;
}

function problems(files, links) {
  return checkAgentDocs(repository(files, links));
}

function assertOnly(found, pattern) {
  assert.equal(found.length, 1, found.join("\n"));
  assert.match(found[0], pattern);
}

test("the repository passes its own checker", () => {
  assert.deepEqual(checkAgentDocs(repositoryRoot), []);
});

test("D1 limits the root map to 100 lines and all AGENTS.md files to 24 KiB", () => {
  const lines = (count) => "line\n".repeat(count);
  assert.deepEqual(problems({ "AGENTS.md": lines(MAX_ROOT_LINES), "CLAUDE.md": "@AGENTS.md\n" }), []);
  assertOnly(problems({ "AGENTS.md": lines(MAX_ROOT_LINES + 1), "CLAUDE.md": "@AGENTS.md\n" }), /has 101 lines \(limit 100\)\. Fix:/);
  const big = "x".repeat(13 * 1024);
  const found = problems({
    "AGENTS.md": MAP, "CLAUDE.md": "@AGENTS.md\n",
    "a/AGENTS.md": big, "a/CLAUDE.md": "@AGENTS.md\n", "b/AGENTS.md": big, "b/CLAUDE.md": "@AGENTS.md\n",
  });
  assertOnly(found, /bytes together \(limit 24576/);
});

test("D2 needs a CLAUDE.md that only imports each AGENTS.md", () => {
  assertOnly(problems({ "AGENTS.md": MAP, "CLAUDE.md": "@AGENTS.md\n", "desktop/AGENTS.md": MAP }),
    /desktop\/AGENTS\.md has no desktop\/CLAUDE\.md\. Fix: create desktop\/CLAUDE\.md with the single line @AGENTS\.md/);
  assertOnly(problems({ "AGENTS.md": MAP, "CLAUDE.md": "@AGENTS.md\nmore rules\n" }), /CLAUDE\.md must contain only @AGENTS\.md/);
});

test("D3 checks relative links and backtick repository paths in map files", () => {
  const base = { "CLAUDE.md": "@AGENTS.md\n", "docs/reference/a.md": "a\n", ".gitignore": "target/\n" };
  const ok = [
    "[a](docs/reference/a.md#part) [web](https://example.com) [here](#map)",
    "`docs/reference/a.md`, `origin/dev`, `src/{core,domain}`, `akra-agent/slot-*`, `target/debug/akra`",
    "```text", "[gone](docs/gone.md) `docs/gone.md`", "```",
  ].join("\n");
  assert.deepEqual(problems({ ...base, "AGENTS.md": `${ok}\n` }), []);
  assertOnly(problems({ ...base, "AGENTS.md": "[gone](docs/gone.md)\n" }), /AGENTS\.md:1 links docs\/gone\.md, which does not exist/);
  assertOnly(problems({ ...base, "AGENTS.md": "Open `docs/gone.md`.\n" }), /AGENTS\.md:1 names `docs\/gone\.md`, which does not exist/);
  assert.deepEqual(problems({ ...base, "AGENTS.md": MAP, "desktop/AGENTS.md": "`src/main.ts` [up](../AGENTS.md) a `../target` build\n",
    "desktop/CLAUDE.md": "@AGENTS.md\n", "desktop/src/main.ts": "" }), []);
});

test("D4 checks the skill front matter, size, and scripts", () => {
  const map = "# Guide\n\n## Skills\n\n- `akra-demo`: demo.\n";
  // scripts/owners.json is data, not the script scripts/owners.js.
  const base = { "AGENTS.md": map, "CLAUDE.md": "@AGENTS.md\n", "scripts/owners.json": "{}" };
  const link = { ".claude/skills/akra-demo": "../../.agents/skills/akra-demo" };
  assert.deepEqual(problems({ ...base, ".agents/skills/akra-demo/SKILL.md": SKILL, "scripts/run.sh": "" }, link), []);
  assert.deepEqual(problems({ ...base, ".agents/skills/akra-demo/SKILL.md": SKILL,
    ".agents/skills/akra-demo/scripts/run.sh": "" }, link), []);
  assertOnly(problems({ ...base, ".agents/skills/akra-demo/SKILL.md": SKILL }, link), /runs scripts\/run\.sh, which exists neither/);
  const bad = "---\nname: Demo\ndisable-model-invocation: true\n---\nbody\n";
  const found = problems({ ...base, ".agents/skills/akra-demo/SKILL.md": bad }, link);
  assert.equal(found.length, 3, found.join("\n"));
  assert.match(found.join("\n"), /name must equal the folder name/);
  assert.match(found.join("\n"), /description must have 1 to 1024 characters/);
  assert.match(found.join("\n"), /disable-model-invocation is not in the Agent Skills standard/);
});

test("D5 needs one Claude link per skill to the skill folder", () => {
  const base = { "AGENTS.md": "## Skills\n\n- `akra-demo`: demo.\n", "CLAUDE.md": "@AGENTS.md\n",
    ".agents/skills/akra-demo/SKILL.md": PLAIN_SKILL };
  assertOnly(problems(base), /has no Claude link\. Fix: ln -s \.\.\/\.\.\/\.agents\/skills\/akra-demo \.claude\/skills\/akra-demo/);
  assertOnly(problems(base, { ".claude/skills/akra-demo": "../../.agents/skills/other" }), /points at \.\.\/\.\.\/\.agents\/skills\/other/);
  // A checkout without symbolic links stores the link target as file text.
  assert.deepEqual(problems({ ...base, ".claude/skills/akra-demo": "../../.agents/skills/akra-demo" }), []);
  assertOnly(problems({ ...base, ".claude/skills/akra-demo/SKILL.md": SKILL }), /must be a link to \.\.\/\.\.\/\.agents\/skills\/akra-demo, not a folder/);
});

test("D6 keeps the root skill index equal to the skill folders", () => {
  const skill = { ".agents/skills/akra-demo/SKILL.md": PLAIN_SKILL };
  const link = { ".claude/skills/akra-demo": "../../.agents/skills/akra-demo" };
  assert.deepEqual(problems({ "AGENTS.md": MAP, "CLAUDE.md": "@AGENTS.md\n" }), []);
  assertOnly(problems({ "AGENTS.md": MAP, "CLAUDE.md": "@AGENTS.md\n", ...skill }, link), /has no "## Skills" section/);
  assertOnly(problems({ "AGENTS.md": "## Skills\n\n- `akra-demo`: x.\n- `akra-gone`: y.\n", "CLAUDE.md": "@AGENTS.md\n", ...skill }, link),
    /lists akra-gone, but \.agents\/skills\/akra-gone does not exist/);
});

test("front matter and the skill index parse the forms the skills use", () => {
  assert.deepEqual(frontMatter("---\nname: a\ndescription: >\n  first\n  second\n---\nbody\n").fields,
    { name: "a", description: "first second" });
  assert.equal(frontMatter("no front matter\n"), null);
  assert.deepEqual(indexedSkills("# A\n## Skills (.agents/skills)\n- `b-x`: one\n- a-y: two\n## Commands\n- `c`: no\n"), ["a-y", "b-x"]);
  assert.equal(indexedSkills("# A\n"), null);
});
