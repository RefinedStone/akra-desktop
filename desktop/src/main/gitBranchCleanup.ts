// 이 PC 에 남은 합쳐진 브랜치를 찾아서 지운다. PR 을 GitHub 에서 합치면 원격의 브랜치만 사라진다. 지워도 잃는 커밋이 없는 것만
// 고른다: 합쳐진 PR 의 마지막 커밋이거나 그보다 앞이거나, 모든 커밋의 변경이 `origin` 의 기준 브랜치에 있다.
import { readdir, readFile } from "node:fs/promises";
import { join, resolve } from "node:path";

import type { DeleteBranchesResult, MergedBranch, MergedBranchesResult } from "../shared/bridge";
import { t } from "../shared/i18n";
import { parseGitHubRemote, readUsualBase } from "./gitBranch";
import { type GhRunner, runGh } from "./githubService";
import { failureMessage, requireDirectory, runGit } from "./gitStatus";

/** 한 번에 PR 을 묻는 브랜치 수이다. 60개에 1–2초가 걸린다. */
const ASK_AT_ONCE = 60;
/** 한 번에 비교하는 브랜치 수이다. */
const COMPARE_AT_ONCE = 8;
/** 이보다 큰 변경은 비교하지 않는다. 그 브랜치는 남긴다. */
const OUTPUT_LIMIT = 16 << 20;
/** 같은 변경을 찾는 기준 브랜치의 커밋 수이다. 6,000개를 읽는 데 1초쯤 걸린다. shortcut: 더 앞의 커밋과 같은 브랜치는 남긴다. 남는 브랜치가 많으면 늘린다. */
const BASE_COMMITS = 20_000;
/** 명령 하나로 지우는 브랜치 수이다. Windows 의 명령행은 32,767자까지이다. */
const DELETE_AT_ONCE = 100;
const DELETE_TIMEOUT_MS = 120_000;
/** Gateway 가 만들고 지우는 브랜치이다. */
const GATEWAY_PREFIX = "akra-agent/";

interface LocalBranch { name: string; oid: string; committedAt: number }
interface BranchPull { number: number; headRefOid: string; isCrossRepository: boolean }
interface BranchPulls { merged: BranchPull[]; inUse: boolean }

/** 폴더마다 화면에 보인 브랜치와 그때의 커밋이다. 이 짝만 지운다. 창마다 다른 목록을 보고 있을 수 있어서 더하기만 한다. */
const offered = new Map<string, Set<string>>();
const pairOf = (name: unknown, oid: unknown): string => `${String(name)} ${String(oid)}`;

/** rebase 나 bisect 를 하는 동안 떠나 있는 브랜치이다. 어느 폴더도 꺼내 두지 않았지만, 끝나면 git 이 그 브랜치를 다시 쓴다. */
async function awayBranches(cwd: string): Promise<Set<string>> {
  const root = resolve(cwd, (await runGit(cwd, ["rev-parse", "--git-common-dir"], 4096)).stdout.trim());
  const worktrees = await readdir(join(root, "worktrees")).catch(() => []);
  const texts = await Promise.all([root, ...worktrees.map((name) => join(root, "worktrees", name))].flatMap((folder) =>
    ["rebase-merge/head-name", "rebase-merge/update-refs", "rebase-apply/head-name", "BISECT_START"].map((file) => readFile(join(folder, file), "utf8").catch(() => ""))));
  return new Set(texts.flatMap((text) => text.split(/\r?\n/)).map((line) => line.replace(/^refs\/heads\//, "")));
}

/** 어느 작업 트리도 쓰지 않는 로컬 브랜치이다. 최근에 커밋한 것부터 준다. */
async function idleBranches(cwd: string): Promise<LocalBranch[]> {
  const away = await awayBranches(cwd);
  const output = await runGit(cwd, ["for-each-ref", "--sort=-committerdate",
    "--format=%(refname:lstrip=2)%00%(objectname)%00%(committerdate:unix)%00%(worktreepath)%(symref)", "refs/heads"], OUTPUT_LIMIT);
  if (output.code !== 0 || output.truncated) throw new Error(failureMessage(output, t("main.branchesUnreadable")));
  return output.stdout.split(/\r?\n/).filter(Boolean).map((line) => line.split("\0"))
    .filter(([name, , , inUse]) => !inUse && !away.has(name!) && !name!.startsWith(GATEWAY_PREFIX))
    .map(([name, oid, time]) => ({ name: name!, oid: oid!, committedAt: Number(time) }));
}

/** 브랜치마다 그 이름으로 합쳐진 PR 과, 연 PR 이 있거나 PR 을 받는지를 읽는다. 이름으로 물어서 PR 이 많은 저장소에서도 빠지지 않는다. */
async function readPulls(repository: string, names: string[], run: GhRunner): Promise<Map<string, BranchPulls>> {
  const [owner, name] = repository.split("/");
  const chunks = Array.from({ length: Math.ceil(names.length / ASK_AT_ONCE) }, (_, index) => names.slice(index * ASK_AT_ONCE, (index + 1) * ASK_AT_ONCE));
  const answers = await Promise.all(chunks.map(async (chunk) => {
    const query = `query($owner:String!,$name:String!,${chunk.map((_, index) => `$b${index}:String!`).join(",")}){repository(owner:$owner,name:$name){${
      chunk.map((_, index) => `head${index}:pullRequests(headRefName:$b${index},states:MERGED,first:10,orderBy:{field:CREATED_AT,direction:DESC}){nodes{number headRefOid isCrossRepository}} open${index}:pullRequests(headRefName:$b${index},states:OPEN,first:1){totalCount} base${index}:pullRequests(baseRefName:$b${index},first:1){totalCount}`).join(" ")}}}`;
    const variables = { owner, name, ...Object.fromEntries(chunk.map((branch, index) => [`b${index}`, branch])) };
    const answer = JSON.parse(await run(["api", "graphql", "--input", "-"], JSON.stringify({ query, variables }))) as { data: { repository: Record<string, { nodes: BranchPull[]; totalCount: number }> } };
    return chunk.map((branch, index): [string, BranchPulls] => [branch, {
      merged: answer.data.repository[`head${index}`]!.nodes.filter((pull) => !pull.isCrossRepository),
      inUse: answer.data.repository[`open${index}`]!.totalCount + answer.data.repository[`base${index}`]!.totalCount > 0,
    }]);
  }));
  return new Map(answers.flat());
}

async function gitLines(cwd: string, args: string[], stdin?: string): Promise<string[] | null> {
  const output = await runGit(cwd, args, OUTPUT_LIMIT, stdin === undefined ? {} : { stdin });
  return output.code === 0 && !output.truncated ? output.stdout.split(/\r?\n/).filter(Boolean) : null;
}

/** 커밋마다 바꾼 파일의 이름이다. 변경이 같으면 이름도 같다. 병합 커밋과 빈 커밋은 없다. 답이 너무 길면 읽은 데까지 준다. */
async function changedFiles(cwd: string, commits: readonly string[]): Promise<Map<string, string>> {
  const output = await runGit(cwd, ["diff-tree", "--stdin", "--root", "-r", "--no-renames", "--name-only", "--format=%x00%H"], OUTPUT_LIMIT, { stdin: `${commits.join("\n")}\n` });
  return new Map(output.stdout.split("\0").slice(1).map((entry) => [entry.slice(0, entry.indexOf("\n")), entry.slice(entry.indexOf("\n")).trim()]));
}

/** 바꾼 파일의 이름으로 `base` 의 커밋을 찾는 표이다. 브랜치마다 `--cherry-mark` 로 찾으면 git 이 매번 모든 커밋을 다시 비교한다. */
async function commitsByFiles(cwd: string, base: string): Promise<Map<string, string[]>> {
  const commits = (await gitLines(cwd, ["rev-list", `--max-count=${BASE_COMMITS}`, base])) ?? [];
  const found = new Map<string, string[]>();
  for (const [commit, files] of await changedFiles(cwd, commits)) {
    const same = found.get(files);
    if (same) same.push(commit);
    else found.set(files, [commit]);
  }
  return found;
}

/** 커밋마다 변경의 번호이다. 답이 너무 길면 나누어 읽는다. 혼자서도 긴 커밋과 병합 커밋은 없다. */
async function patchIds(cwd: string, commits: readonly string[]): Promise<Map<string, string>> {
  const patches = await runGit(cwd, ["diff-tree", "--stdin", "--root", "--full-index", "-p"], OUTPUT_LIMIT, { stdin: `${commits.join("\n")}\n` });
  if (patches.truncated && commits.length > 1) {
    const half = commits.length >> 1;
    return new Map([...await patchIds(cwd, commits.slice(0, half)), ...await patchIds(cwd, commits.slice(half))]);
  }
  if (patches.code !== 0 || patches.truncated) return new Map();
  return new Map((await gitLines(cwd, ["patch-id", "--verbatim"], patches.stdout))?.map((line) => line.split(" ").reverse() as [string, string]));
}

/**
 * `base` 에 없는 커밋마다 같은 변경을 한 커밋이 갈라진 뒤의 `base` 에 있다. rebase 로 합치면 커밋의 번호가 바뀐다. 같은 파일을 바꾼
 * 커밋만 공백까지 비교한다. 병합 커밋은 짝을 찾지 못하므로 남은 것으로 본다.
 */
async function hasEveryChange(cwd: string, base: string, oid: string, baseCommits: () => Promise<Map<string, string[]>>): Promise<boolean> {
  const own = await gitLines(cwd, ["rev-list", `${base}..${oid}`]);
  if (!own?.length) return own !== null;
  const [files, byFiles] = await Promise.all([changedFiles(cwd, own), baseCommits()]);
  const sameFiles = own.map((commit) => byFiles.get(files.get(commit) ?? "") ?? []);
  if (sameFiles.some((commits) => !commits.length)) return false;
  const later = new Set(await gitLines(cwd, ["rev-list", `${oid}..${base}`]));
  const alike = sameFiles.map((commits) => commits.filter((commit) => later.has(commit)));
  const ids = await patchIds(cwd, [...new Set([...own, ...alike.flat()])]);
  return own.every((commit, index) => ids.has(commit) && alike[index]!.some((each) => ids.get(each) === ids.get(commit)));
}

export async function readMergedBranches(cwdInput: unknown, run: GhRunner = runGh): Promise<MergedBranchesResult> {
  const cwd = await requireDirectory(cwdInput);
  const git = async (...args: string[]): Promise<string | null> => {
    const output = await runGit(cwd, args, OUTPUT_LIMIT);
    return output.code === 0 && !output.truncated ? output.stdout.trim() : null;
  };
  if ((await git("rev-parse", "--git-dir")) === null) return { ok: false, message: t("main.notGit") };
  const branches = await idleBranches(cwd);
  const repository = parseGitHubRemote((await git("remote", "get-url", "origin")) ?? "");
  const pulls = repository && branches.length ? await readPulls(repository, branches.map(({ name }) => name), run) : new Map<string, BranchPulls>();
  const usual = repository ? await readUsualBase(repository, run) : null;
  let base: string | null = null;
  for (const ref of [usual && `refs/remotes/origin/${usual}`, await git("symbolic-ref", "-q", "refs/remotes/origin/HEAD"), "refs/remotes/origin/main", "refs/remotes/origin/master"]) {
    if (ref && (await git("rev-parse", "--verify", "-q", ref)) !== null) base ??= ref;
  }
  let read: Promise<Map<string, string[]>> | undefined;
  const baseCommits = () => (read ??= commitsByFiles(cwd, base!));
  const remote = new Set(((await git("for-each-ref", "--format=%(refname:lstrip=3)", "refs/remotes/origin")) ?? "").split(/\r?\n/));

  /** 지워도 되면 그 브랜치를, PR 은 합쳐졌지만 커밋이 다르면 "different" 를 준다. */
  const judge = async ({ name, oid, committedAt }: LocalBranch): Promise<MergedBranch | "different" | null> => {
    const { merged: done, inUse } = pulls.get(name) ?? { merged: [], inUse: false };
    // `dev` 처럼 PR 을 받는 브랜치와, 같은 이름으로 연 PR 이 있는 브랜치는 아직 쓰는 것이다.
    if (inUse) return null;
    let pull = done.find(({ headRefOid }) => headRefOid === oid);
    for (const each of done) if (!pull && (await git("merge-base", "--is-ancestor", oid, each.headRefOid)) !== null) pull = each;
    if (pull) return { name, oid, committedAt, number: pull.number };
    // PR 이 없고 원격에 있는 브랜치는 `release` 처럼 오래 두는 것일 수 있다.
    if (!done.length && remote.has(name)) return null;
    if (base && (await hasEveryChange(cwd, base, oid, baseCommits))) return { name, oid, committedAt, number: done[0]?.number ?? null };
    return done.length ? "different" : null;
  };
  const judged: Awaited<ReturnType<typeof judge>>[] = [];
  for (let from = 0; from < branches.length; from += COMPARE_AT_ONCE) judged.push(...(await Promise.all(branches.slice(from, from + COMPARE_AT_ONCE).map(judge))));
  const merged = judged.filter((each) => each !== null && each !== "different");
  offered.set(cwd, new Set([...(offered.get(cwd) ?? []), ...merged.map(({ name, oid }) => pairOf(name, oid))]));
  return { ok: true, branches: merged, base: base?.replace("refs/remotes/origin/", "") ?? null, different: judged.filter((each) => each === "different").length };
}

/** 화면에 보인 짝 가운데 고른 것을 지운다. 그 사이에 커밋이 바뀌었거나 작업 트리가 쓰기 시작한 것은 남긴다. */
export async function deleteMergedBranches(cwdInput: unknown, chosenInput: unknown): Promise<DeleteBranchesResult> {
  const cwd = await requireDirectory(cwdInput);
  const shown = offered.get(cwd);
  if (!shown || !Array.isArray(chosenInput)) return { ok: false, message: t("main.readBranchesAgain") };
  const idle = new Set((await idleBranches(cwd)).map(({ name, oid }) => pairOf(name, oid)));
  const chosen = (chosenInput as Partial<MergedBranch>[]).filter((each) => shown.has(pairOf(each?.name, each?.oid)) && idle.has(pairOf(each?.name, each?.oid))) as MergedBranch[];
  const lost: string[] = [];
  let deleted = 0, failure: string | null = null;
  for (let from = 0; from < chosen.length; from += DELETE_AT_ONCE) {
    const branches = chosen.slice(from, from + DELETE_AT_ONCE);
    // 작업 트리, rebase, bisect 가 쓰는 브랜치는 git 이 지우지 않는다. 지운 브랜치마다 지울 때의 커밋을 말한다.
    const output = await runGit(cwd, ["-c", "core.abbrev=no", "branch", "-D", "--", ...branches.map(({ name }) => name)], OUTPUT_LIMIT, { timeoutMs: DELETE_TIMEOUT_MS, env: { LANGUAGE: "en" } });
    if (output.code !== 0) failure ??= failureMessage(output, t("main.gitBranchFailed"));
    const gone = new Map([...output.stdout.matchAll(/^Deleted branch (.+) \(was ([0-9a-f]+)\)\.\r?$/gm)].map(([, name, oid]) => [name!, oid!]));
    for (const { name, oid } of branches) {
      const last = gone.get(name);
      if (last === oid) deleted += 1;
      if (last === undefined || last === oid) continue;
      // 확인한 뒤에 다른 곳에서 옮긴 브랜치이다. 옮긴 커밋에 다시 만든다. 벌써 다시 있으면 그것을 남긴다.
      const back = await runGit(cwd, ["update-ref", "--stdin", "-z"], 4096, { stdin: `create refs/heads/${name}\0${last}\0` });
      if (back.code !== 0 && (await runGit(cwd, ["rev-parse", "-q", "--verify", `refs/heads/${name}`], 4096)).code !== 0) lost.push(`git branch ${name} ${last}`);
    }
  }
  if (lost.length) return { ok: false, message: t("main.branchesLost", { commands: lost.join("\n") }) };
  if (failure && !deleted) return { ok: false, message: failure };
  return { ok: true, deleted, kept: chosenInput.length - deleted };
}
