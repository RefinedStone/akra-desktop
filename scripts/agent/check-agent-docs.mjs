#!/usr/bin/env node
// Checks the agent-facing documents (plan 46 §7.1): the AGENTS.md map, the CLAUDE.md links,
// relative links and repository paths in the map files, the repository skills, the plan status lines,
// and the generated plan list docs/plan/README.md.
// Node built-in modules and repository scripts only, so `Dev Gate` can run the base copy without an install.
// Usage: node scripts/agent/check-agent-docs.mjs [--root <dir>] [--write]
//   --write rewrites docs/plan/README.md from the plans before the check.
// Output: one JSON object on stdout, {"ok","problems"} or {"ok":false,"error"}; each problem or the error also on stderr.
// Exit 0 ok, 1 error, 2 problems.
import { execFileSync } from "node:child_process";
import { existsSync, lstatSync, readFileSync, readlinkSync, realpathSync, writeFileSync } from "node:fs";
import { dirname, join, posix, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { fixedSystemGit } from "../ci-quality-bench.mjs";

export const MAX_ROOT_LINES = 100;
export const MAX_AGENTS_BYTES = 24 * 1024;
export const MAX_SKILL_BODY_LINES = 500;
export const SKILLS_DIR = ".agents/skills";
export const CLAUDE_SKILLS_DIR = ".claude/skills";
const SKILL_NAME = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;
const STANDARD_SKILL_KEYS = new Set(["name", "description", "license", "compatibility", "metadata", "allowed-tools"]);
const MAP_FILES = ["docs/README.md", "docs/plan/README.md"];
const MARKDOWN_LINK = /\[[^\]]*\]\(([^)\s]+)(?:\s[^)]*)?\)/g;
const BACKTICK = /`([^`\n]+)`/g;
const REPO_PATH = /^\.{0,2}\/?[\w.-]+(?:\/[\w.-]*)+$/;
let systemGit;
/** Git from the fixed system installation, not from PATH (sonar-project.properties, S4036). */
const git = () => (systemGit ??= fixedSystemGit());
const byText = (left, right) => (left < right ? -1 : left > right ? 1 : 0);
export const PLAN_STATUSES = ["제안", "설계 중", "구현 중", "부분 구현", "완료", "결정됨", "조사 기록", "중단"];
export const PLAN_INDEX = "docs/plan/README.md";
const PLAN_FILE = /^docs\/plan\/(\d+)-[^/]+(?:\.md|\/README\.md)$/;
const STATUS_LINE = /^(?:- )?상태: \*\*([^*]+)\*\*/;
const PLAN_HEAD_LINES = 20;

/** Tracked and untracked, not ignored files, as repository-relative POSIX paths. */
export function listFiles(root) {
  const output = execFileSync(
    git(),
    ["-c", "core.fsmonitor=false", "-C", root, "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
    { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 },
  );
  return [...new Set(output.split("\0").filter(Boolean))].filter((file) => existsOrLink(join(root, file))).sort(byText);
}

function existsOrLink(path) {
  try {
    lstatSync(path);
    return true;
  } catch {
    return false;
  }
}

function read(root, file) {
  return readFileSync(join(root, file), "utf8");
}

function lineCount(text) {
  return text.length === 0 ? 0 : text.replace(/\n$/, "").split("\n").length;
}

/** D1 and D2: the root map size, the total size of all AGENTS.md files, and a CLAUDE.md beside each. */
export function checkAgentsFiles(root, files) {
  const problems = [];
  const agents = files.filter((file) => file === "AGENTS.md" || file.endsWith("/AGENTS.md"));
  if (agents.includes("AGENTS.md")) {
    const lines = lineCount(read(root, "AGENTS.md"));
    if (lines > MAX_ROOT_LINES) {
      problems.push(
        `AGENTS.md has ${lines} lines (limit ${MAX_ROOT_LINES}). Fix: move task detail to a nested AGENTS.md, a skill, ` +
          "or docs/reference/, and keep a one-line pointer. See docs/plan/46-agent-harness-docs.md#5-루트-agentsmd-의-모양.",
      );
    }
  }
  const bytes = agents.reduce((sum, file) => sum + Buffer.byteLength(read(root, file)), 0);
  if (bytes > MAX_AGENTS_BYTES) {
    problems.push(
      `AGENTS.md files hold ${bytes} bytes together (limit ${MAX_AGENTS_BYTES}; Codex reads at most 32 KiB). ` +
        "Fix: shorten them or move detail into skills or docs/reference/.",
    );
  }
  for (const file of agents) {
    const claude = posix.join(posix.dirname(file), "CLAUDE.md");
    if (!files.includes(claude)) {
      problems.push(`${file} has no ${claude}. Fix: create ${claude} with the single line @AGENTS.md (Claude Code reads CLAUDE.md, not AGENTS.md).`);
    } else if (read(root, claude).trim() !== "@AGENTS.md") {
      problems.push(`${claude} must contain only @AGENTS.md. Fix: put the instructions in ${file} and keep ${claude} as the link.`);
    }
  }
  return problems;
}

/** Text outside fenced code blocks, with the original line numbers. */
function proseLines(text) {
  let fenced = false;
  return text.split("\n").map((line, index) => {
    if (/^\s*(```|~~~)/.test(line)) {
      fenced = !fenced;
      return { number: index + 1, text: "" };
    }
    return { number: index + 1, text: fenced ? "" : line };
  });
}

/** A missing path may name a build output such as `target/`; a directory pattern matches only with a trailing slash. */
function isIgnored(root, path) {
  try {
    execFileSync(git(), ["-c", "core.fsmonitor=false", "-C", root, "check-ignore", "--no-index", path, `${path}/`], { stdio: "ignore" });
    return true;
  } catch {
    return false;
  }
}

/**
 * The path exists, or it is a build output that .gitignore excludes. A Markdown link opens from the file's folder
 * (or from the root when it starts with /); a backtick path may also name a path from the repository root.
 */
function pathExists(root, file, target, { fromRoot }) {
  const clean = target.split(/[#?]/)[0].replace(/\/$/, "");
  if (!clean) return true;
  const top = resolve(root);
  const bases = clean.startsWith("/") ? [top] : fromRoot ? [resolve(top, dirname(file)), top] : [resolve(top, dirname(file))];
  const candidates = bases.map((base) => resolve(base, clean.replace(/^\/+/, ""))).filter(
    (candidate) => candidate === top || candidate.startsWith(top + sep),
  );
  return candidates.some((candidate) => existsSync(candidate) || isIgnored(top, candidate));
}

/** A backtick token that names a repository path: its first segment exists at the root or beside the file. */
function repositoryPath(root, file, token) {
  if (!REPO_PATH.test(token) || /[*{}<>]/.test(token) || token.includes("://")) return null;
  const first = token.replace(/^\.?\.?\//, "").split("/")[0];
  const bases = [resolve(root), resolve(root, dirname(file))];
  if (token.startsWith("../") || token.startsWith("./")) return token;
  return bases.some((base) => existsSync(join(base, first))) ? token : null;
}

/** D3: relative links and backtick repository paths in the map files point at files that exist. */
export function checkLinks(root, files) {
  const problems = [];
  const maps = files.filter(
    (file) => file === "AGENTS.md" || file.endsWith("/AGENTS.md") || MAP_FILES.includes(file) ||
      (file.startsWith(`${SKILLS_DIR}/`) && file.endsWith("/SKILL.md")),
  );
  for (const file of maps) {
    for (const { number, text } of proseLines(read(root, file))) {
      for (const [, target] of text.matchAll(MARKDOWN_LINK)) {
        if (/^[a-z][a-z0-9+.-]*:/i.test(target) || target.startsWith("#")) continue;
        if (!pathExists(root, file, target, { fromRoot: false })) {
          problems.push(`${file}:${number} links ${target}, which does not exist. Fix the path or remove the link.`);
        }
      }
      const withoutLinks = text.replace(MARKDOWN_LINK, "");
      for (const [, token] of withoutLinks.matchAll(BACKTICK)) {
        const path = repositoryPath(root, file, token.trim());
        if (path && !pathExists(root, file, path, { fromRoot: true })) {
          problems.push(`${file}:${number} names \`${path}\`, which does not exist. Fix the path or remove it.`);
        }
      }
    }
  }
  return problems;
}

/**
 * The YAML front matter of a SKILL.md as flat keys. Supported YAML: `key: value` with a plain, single-quoted, or
 * double-quoted scalar, a ` #` comment after a plain scalar, and folded (`>`) or literal (`|`) blocks, which become
 * one string. `null`, `~`, and an empty value mean no value. Nested keys count as text of their parent key.
 */
export function frontMatter(text) {
  const match = /^---\n([\s\S]*?)\n---\n?/.exec(text);
  if (!match) return null;
  const fields = {};
  let key = null;
  for (const line of match[1].split("\n")) {
    const field = /^([A-Za-z][\w-]*):(.*)$/.exec(line);
    if (field) {
      key = field[1];
      fields[key] = scalar(field[2].trim());
    } else if (key && /^\s+\S/.test(line)) {
      fields[key] = `${fields[key] ?? ""} ${line.trim()}`.trim();
    }
  }
  return { fields, body: text.slice(match[0].length) };
}

function scalar(value) {
  if (/^[>|][-+]?$/.test(value)) return "";
  const quoted = /^(["'])(.*)\1$/.exec(value);
  if (quoted) return quoted[2];
  const plain = value.split(/\s#/)[0].trim();
  return ["", "null", "Null", "NULL", "~"].includes(plain) ? undefined : plain;
}

function skillNames(files, dir) {
  return [...new Set(files.filter((file) => file.startsWith(`${dir}/`)).map((file) => file.split("/")[2]))].sort(byText);
}

/** D4: each skill follows the Agent Skills format and names only scripts that exist. */
export function checkSkills(root, files) {
  const problems = [];
  for (const name of skillNames(files, SKILLS_DIR)) {
    const file = `${SKILLS_DIR}/${name}/SKILL.md`;
    if (!files.includes(file)) {
      problems.push(`${SKILLS_DIR}/${name} has no SKILL.md. Fix: add SKILL.md with name and description front matter.`);
      continue;
    }
    const parsed = frontMatter(read(root, file));
    if (!parsed) {
      problems.push(`${file} has no front matter. Fix: start it with --- name: ${name} / description: ... ---.`);
      continue;
    }
    const { fields, body } = parsed;
    if (fields.name !== name || !SKILL_NAME.test(name) || name.length > 64) {
      problems.push(`${file}: name must equal the folder name and use lowercase letters, digits, and single hyphens (at most 64). Found: ${fields.name ?? "(none)"}.`);
    }
    const description = fields.description ?? "";
    if (description.length < 1 || description.length > 1024) {
      problems.push(`${file}: description must have 1 to 1024 characters (found ${description.length}). Fix: say when to use the skill and when not.`);
    }
    for (const key of Object.keys(fields).filter((key) => !STANDARD_SKILL_KEYS.has(key))) {
      problems.push(`${file}: front matter key ${key} is not in the Agent Skills standard. Fix: remove it; other tools can reject it.`);
    }
    const lines = lineCount(body);
    if (lines > MAX_SKILL_BODY_LINES) {
      problems.push(`${file}: body has ${lines} lines (limit ${MAX_SKILL_BODY_LINES}). Fix: keep SKILL.md a router and move detail to references/ or scripts/.`);
    }
    for (const [script] of body.matchAll(/(?<![\w/.-])(?:scripts\/[\w./-]+\.(?:mjs|js|sh|py|ps1))(?![\w.-])/g)) {
      const inSkill = existsSync(join(root, SKILLS_DIR, name, script));
      if (!inSkill && !existsSync(join(root, script))) {
        problems.push(`${file} runs ${script}, which exists neither in the skill nor at the repository root. Fix the path.`);
      }
    }
  }
  return problems;
}

/** D5: every skill has one Claude link, and every Claude link points at its skill. */
export function checkSkillLinks(root, files) {
  const problems = [];
  const skills = skillNames(files, SKILLS_DIR);
  const links = files.filter((file) => file.startsWith(`${CLAUDE_SKILLS_DIR}/`)).map((file) => file.split("/")[2]);
  for (const name of skills) {
    if (!links.includes(name)) {
      problems.push(`${SKILLS_DIR}/${name} has no Claude link. Fix: ln -s ../../${SKILLS_DIR}/${name} ${CLAUDE_SKILLS_DIR}/${name}`);
    }
  }
  for (const name of [...new Set(links)]) {
    const link = `${CLAUDE_SKILLS_DIR}/${name}`;
    const expected = `../../${SKILLS_DIR}/${name}`;
    if (!files.includes(link)) {
      problems.push(`${link} must be a link to ${expected}, not a folder. Fix: keep the skill in ${SKILLS_DIR}/${name} and link it.`);
      continue;
    }
    const path = join(root, link);
    // A checkout without symbolic links stores the target as the file text.
    // Windows gives a link target with backslashes.
    const target = (lstatSync(path).isSymbolicLink() ? readlinkSync(path) : readFileSync(path, "utf8").trim()).replaceAll("\\", "/");
    if (target !== expected || !skills.includes(name)) {
      problems.push(`${link} points at ${target}. Fix: link it to ${expected} and keep the skill there.`);
    }
  }
  return problems;
}

/** The skill names listed under `## Skills` in the root map. */
export function indexedSkills(text) {
  const section = /^## Skills[^\n]*\n([\s\S]*?)(?=^## |(?![\s\S]))/m.exec(text);
  if (!section) return null;
  return section[1]
    .split("\n")
    .map((line) => /^- `?([a-z0-9-]+)`?:/.exec(line.trim().replace(/^-\s+/, "- ")))
    .filter(Boolean)
    .map((match) => match[1])
    .sort(byText);
}

/** D6: the root map lists exactly the repository skills. */
export function checkSkillIndex(root, files) {
  const skills = skillNames(files, SKILLS_DIR);
  const index = files.includes("AGENTS.md") ? indexedSkills(read(root, "AGENTS.md")) : null;
  if (index === null) {
    return skills.length === 0 ? [] : [`AGENTS.md has no "## Skills" section. Fix: add it with one line per skill: - \`<name>\`: when to use it.`];
  }
  const problems = [];
  for (const name of skills.filter((name) => !index.includes(name))) {
    problems.push(`AGENTS.md "## Skills" does not list ${name}. Fix: add - \`${name}\`: when to use it.`);
  }
  for (const name of index.filter((name) => !skills.includes(name))) {
    problems.push(`AGENTS.md "## Skills" lists ${name}, but ${SKILLS_DIR}/${name} does not exist. Fix: remove the line or add the skill.`);
  }
  return problems;
}

/** The numbered plans: docs/plan/<n>-<name>.md and docs/plan/<n>-<name>/README.md. */
function planFiles(files) {
  return files.filter((file) => PLAN_FILE.test(file));
}

/** Title, status, and date from the head of a plan. */
export function planHead(text) {
  const head = text.split("\n").slice(0, PLAN_HEAD_LINES);
  const title = (head.find((line) => line.startsWith("# ")) ?? "").slice(2).trim();
  const status = head.map((line) => STATUS_LINE.exec(line)).find(Boolean)?.[1] ?? null;
  // The first date on the 기준일 line; a section number such as §3 may come before it.
  const date = /기준일[^\n]*?(\d{4}-\d{2}-\d{2})/.exec(head.join("\n"))?.[1] ?? null;
  return { title, status, date };
}

/** D7: every plan names one status from the closed set near its top. */
export function checkPlanStatus(root, files) {
  const problems = [];
  for (const file of planFiles(files)) {
    const { status } = planHead(read(root, file));
    if (status === null) {
      problems.push(`${file} has no status line in its first ${PLAN_HEAD_LINES} lines. Fix: add 상태: **<value>**. with one of ${PLAN_STATUSES.join(", ")}.`);
    } else if (!PLAN_STATUSES.includes(status)) {
      problems.push(`${file} has status ${status}. Fix: use one of ${PLAN_STATUSES.join(", ")}; put other words after the bold value.`);
    }
  }
  return problems;
}

/** The generated plan list. */
export function planIndex(root, files) {
  const rows = planFiles(files)
    .map((file) => ({ file, number: Number(PLAN_FILE.exec(file)[1]), ...planHead(read(root, file)) }))
    .sort((left, right) => left.number - right.number || byText(left.file, right.file))
    .map(({ file, number, title, status, date }) => {
      const link = file.slice("docs/plan/".length);
      return `| ${number} | [${title.replaceAll("|", "\\|") || link}](${link}) | ${status ?? "-"} | ${date ?? "-"} |`;
    });
  return [
    "# Plans",
    "",
    "<!-- Generated by node scripts/agent/check-agent-docs.mjs --write. Do not edit by hand. -->",
    "",
    "Plans are not implementation truth. Read each plan's status line and evidence date. Writing rules:",
    "[AGENTS.md](AGENTS.md).",
    "",
    "| No. | Plan | Status | Date |",
    "| --- | --- | --- | --- |",
    ...rows,
    "",
  ].join("\n");
}

/** D8: docs/plan/README.md equals the generated plan list. */
export function checkPlanIndex(root, files) {
  if (!planFiles(files).length) return [];
  const current = files.includes(PLAN_INDEX) ? read(root, PLAN_INDEX) : null;
  return current === planIndex(root, files)
    ? []
    : [`${PLAN_INDEX} is stale. Fix: run node scripts/agent/check-agent-docs.mjs --write and commit the result.`];
}

export function writePlanIndex(root) {
  writeFileSync(join(root, PLAN_INDEX), planIndex(root, listFiles(root)));
}

export function checkAgentDocs(root) {
  const files = listFiles(root);
  return [
    ...checkAgentsFiles(root, files),
    ...checkLinks(root, files),
    ...checkSkills(root, files),
    ...checkSkillLinks(root, files),
    ...checkSkillIndex(root, files),
    ...checkPlanStatus(root, files),
    ...checkPlanIndex(root, files),
  ];
}

function main(argv) {
  const rootIndex = argv.indexOf("--root");
  if (argv.includes("--help")) {
    console.log("Usage: node scripts/agent/check-agent-docs.mjs [--root <dir>] [--write]");
    return 0;
  }
  const root = realpathSync(rootIndex >= 0 ? argv[rootIndex + 1] : resolve(dirname(fileURLToPath(import.meta.url)), "../.."));
  if (argv.includes("--write")) writePlanIndex(root);
  const problems = checkAgentDocs(root);
  for (const problem of problems) console.error(problem);
  console.log(JSON.stringify({ ok: problems.length === 0, problems: problems.length }));
  return problems.length === 0 ? 0 : 2;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = main(process.argv.slice(2));
  } catch (error) {
    console.error(`check-agent-docs: ${error.message}`);
    console.log(JSON.stringify({ ok: false, error: error.message }));
    process.exitCode = 1;
  }
}
