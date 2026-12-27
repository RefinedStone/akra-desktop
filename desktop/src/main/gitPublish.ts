// 브랜치를 push 하고 PR 을 만든다 (R10). 둘 다 저장소 밖에 쓰는 동작이다. 여기서는 확인(`plan…`)과 실행(`execute…`)을
// 나눈다. 부르는 쪽(main 의 IPC 처리기)이 그 사이에 사용자에게 확인한다. 강제 push 는 하지 않는다.
import { readdir, readFile, stat } from "node:fs/promises";
import { devNull } from "node:os";
import { join, resolve } from "node:path";
import type { FastForwardTarget, GitActionResult, GitPublishResult, NewBranch, NewBranchResult, PullRequestDraft, ReturnToBaseResult, ReturnToBase } from "../shared/bridge";
import { clearPullRequestCache, parseGitHubRemote, tracksPushTarget } from "./gitBranch";
import { branchFolder, failureMessage, requireDirectory, runGit } from "./gitStatus";
import { type GhRunner, GhTimeoutError, runGh, runGhWrite } from "./githubService";

const PUSH_TIMEOUT_MS = 120_000;
/** 오래 가져오지 않은 큰 저장소는 몇 분이 걸린다. */
const FETCH_TIMEOUT_MS = 600_000;
/** git 이 암호를 물으려고 터미널이나 창을 띄우지 않게 한다. 자격 증명이 없으면 바로 실패한다. */
const NO_PROMPT_ENV = { GIT_TERMINAL_PROMPT: "0", GCM_INTERACTIVE: "never" };
/** 거절한 이유를 읽으려면 git 의 글이 번역되지 않아야 한다. */
const ENGLISH = { LANGUAGE: "en" };
const TITLE_LIMIT = 256;
const BODY_LIMIT = 60_000;
/** git 브랜치 이름으로 쓸 수 있는 글자만 받는다. `-` 로 시작하면 옵션으로 읽힐 수 있다. */
const BRANCH_NAME = /^(?!-)[\w./-]+$/;

export interface PushPlan {
  cwd: string;
  branch: string;
  /** `origin` 의 push 주소이다. 확인 창에 보여 준다. */
  remoteUrl: string;
  commit: string;
  /** Last fetched tip when the tracking ref identifies the exact push destination. */
  observedRemoteCommit: string | null;
}

export interface PullRequestPlan {
  repository: string;
  branch: string;
  base: string;
  title: string;
  body: string;
  draft: boolean;
  /** PR 을 만들 gh 계정이다. 확인 창에 보여 준다. */
  login: string;
}

type Planned<T> = { ok: true; plan: T } | { ok: false; message: string };

function refuse(message: string): { ok: false; message: string } {
  return { ok: false, message };
}

async function gitLine(cwd: string, ...args: string[]): Promise<string | null> {
  const output = await runGit(cwd, args, 4096);
  return output.code === 0 ? output.stdout.trim() : null;
}

const MOVED = "그 사이에 브랜치가 바뀌었습니다. 새로 읽은 목록을 확인하고 다시 하세요.";

async function isAt(cwd: string, branch: unknown, headOid: unknown): Promise<boolean> {
  return (await gitLine(cwd, "symbolic-ref", "-q", "--short", "HEAD")) === branch && typeof headOid === "string" && (await gitLine(cwd, "rev-parse", "HEAD")) === headOid;
}

/** `git switch` 로 `branch` 의 `headOid` 에 간다. 옮긴 뒤에 실패한 `post-checkout` hook 의 말은 `warning` 이다. */
async function switchTo(cwd: string, args: string[], branch: string, headOid: string, options: Parameters<typeof runGit>[3] = {}): Promise<{ ok: true; warning?: string } | { ok: false; message: string }> {
  // git 은 기본으로 ignore 한 파일을 말없이 덮는다. 이 PC 에만 있는 설정 파일일 수 있다.
  const output = await runGit(cwd, ["switch", "--quiet", "--no-overwrite-ignore", ...args], 1 << 16, options);
  const failure = output.code !== 0 || output.timedOut ? failureMessage(output, "git switch 가 실패했습니다.") : null;
  // hook 이 실패해도 브랜치는 바뀌어 있고, hook 이 다른 브랜치로 갈 수도 있다. 끝난 코드가 아니라 저장소를 본다.
  if ((await gitLine(cwd, "symbolic-ref", "-q", "HEAD")) !== `refs/heads/${branch}` || (await gitLine(cwd, "rev-parse", "HEAD")) !== headOid) {
    return refuse(failure ?? `${branch} 브랜치로 간 뒤에 다른 곳으로 옮겨졌습니다. 새로 읽은 목록을 확인하세요.`);
  }
  return failure === null ? { ok: true } : { ok: true, warning: failure };
}

/** `origin` 의 새 커밋을 가져온다. `origin` 의 원격 추적 브랜치만 바꾼다. 끝난 뒤의 저장소 정리는 다음 git 명령에 맡긴다. */
export async function fetchOrigin(cwdInput: unknown): Promise<GitActionResult> {
  const cwd = await requireDirectory(cwdInput);
  const refspecs = ((await gitLine(cwd, "config", "--get-all", "remote.origin.fetch")) ?? "").split(/\r?\n/);
  // `^` 로 시작하는 것은 가져오지 않을 브랜치이다. 거울 저장소처럼 로컬 브랜치에 바로 쓰는 설정은 거절한다.
  if (!refspecs.every((refspec) => refspec.startsWith("^") || /^\+?[^:]+:refs\/remotes\/origin\//.test(refspec))) {
    return refuse("이 저장소의 fetch 설정은 origin 의 원격 브랜치가 아닌 곳에 씁니다. 터미널에서 가져오세요.");
  }
  const output = await runGit(cwd, ["fetch", "--quiet", "--no-tags", "--no-prune-tags", "--no-auto-maintenance", "--no-recurse-submodules", "origin"], 4096, { timeoutMs: FETCH_TIMEOUT_MS, env: NO_PROMPT_ENV });
  return output.code === 0 && !output.timedOut ? { ok: true } : refuse(failureMessage(output, "git fetch 가 실패했습니다."));
}

/** 이미 가져온 원격 브랜치의 새 커밋을 받는다. 병합 커밋을 만들지 않는다. 갈라졌거나 커밋하지 않은 변경과 겹치면 git 이 거절한다. */
export async function fastForward(cwdInput: unknown, targetInput: unknown): Promise<GitActionResult> {
  const cwd = await requireDirectory(cwdInput);
  const { branch, headOid, tip } = (targetInput ?? {}) as Partial<FastForwardTarget>;
  if (typeof tip !== "string" || !/^[0-9a-f]{40,64}$/.test(tip)) return refuse("받을 커밋이 올바르지 않습니다.");
  // 에이전트나 터미널이 그 사이에 브랜치를 바꿨을 수 있다. 화면이 센 커밋만 받는다.
  if (!(await isAt(cwd, branch, headOid))) return refuse(MOVED);
  // 파일을 쓰므로 LFS 같은 사용자의 설정을 그대로 쓴다. 저절로 stash 하면 충돌이 남을 수 있다.
  const output = await runGit(cwd, ["merge", "--ff-only", "--no-squash", "--no-autostash", "--no-overwrite-ignore", "--quiet", tip], 1 << 16, {
    userSettings: true, timeoutMs: PUSH_TIMEOUT_MS, env: { ...NO_PROMPT_ENV, ...ENGLISH },
  });
  if (output.code === 0 && !output.timedOut) return { ok: true };
  if (!output.stderr.includes("would be overwritten by merge")) return refuse(failureMessage(output, "git merge 가 실패했습니다."));
  const files = output.stderr.split(/\r?\n/).filter((line) => line.startsWith("\t")).map((line) => line.trim());
  return refuse(`커밋하지 않은 변경과 겹쳐서 받지 않았습니다: ${files.join(", ")}`);
}

/**
 * 커밋하지 않은 변경과 push 전 커밋을 새 브랜치로 옮긴다. 파일과 스테이지는 바뀌지 않는다. 떠난 브랜치에 push 전 커밋이 있으면
 * 원격의 자리로 되돌린다: 남겨 두면 PR 을 squash 로 병합한 뒤에 그 브랜치가 원격과 갈라진다. 커밋은 새 브랜치에 있다.
 */
export async function moveToNewBranch(cwdInput: unknown, targetInput: unknown): Promise<NewBranchResult> {
  const cwd = await requireDirectory(cwdInput);
  const git = (...args: string[]) => gitLine(cwd, ...args);
  const { name, from, headOid, restore } = (targetInput ?? {}) as Partial<NewBranch>;
  if (typeof name !== "string" || name.startsWith("-") || (await git("check-ref-format", `refs/heads/${name}`)) === null) {
    return refuse("브랜치 이름으로 쓸 수 없습니다. 빈칸과 ~ ^ : ? * [ \\ 는 쓰지 못합니다.");
  }
  if (typeof headOid !== "string" || !(await isAt(cwd, from, headOid))) return refuse(MOVED);
  for (const [place, ref] of [["이 저장소", `refs/heads/${name}`], ["origin", `refs/remotes/origin/${name}`]]) {
    if ((await git("rev-parse", "--verify", "-q", ref!)) !== null) return refuse(`${place}에 ${name} 브랜치가 이미 있습니다.`);
  }
  // 그 사이에 터미널이 브랜치를 바꿨어도 새 브랜치는 화면이 보여 준 커밋을 갖는다.
  const switched = await switchTo(cwd, ["--no-track", "-c", name, headOid], name, headOid);
  if (!switched.ok) return switched;
  const tip = restore === true && from && (await tracksPushTarget(git)) ? await git("rev-parse", "--verify", "-q", `refs/remotes/origin/${from}`) : null;
  if (!tip || tip === headOid || (await git("merge-base", "--is-ancestor", tip, headOid)) === null) return { ...switched, restored: false };
  return { ...switched, restored: (await git("update-ref", "-m", `akra: moved to ${name}`, `refs/heads/${from}`, tip, headOid)) !== null };
}

/** PR 이 병합된 브랜치를 떠나 이미 가져온 `origin` 의 `base` 로 간다. 병합된 브랜치는 지우지 않는다. */
export async function returnToBase(cwdInput: unknown, targetInput: unknown): Promise<ReturnToBaseResult> {
  // 연 폴더가 `base` 에 없으면 가면서 사라진다. 그 뒤의 git 도 실행할 수 있게 맨 위 폴더에서 한다.
  const cwd = await gitLine(await requireDirectory(cwdInput), "rev-parse", "--show-toplevel");
  if (cwd === null) return refuse("git 저장소가 아닙니다.");
  const git = (...args: string[]) => gitLine(cwd, ...args);
  const { from, headOid, base } = (targetInput ?? {}) as Partial<ReturnToBase>;
  if (typeof base !== "string" || (await git("check-ref-format", "--branch", base)) !== base) return refuse("브랜치 이름이 올바르지 않습니다.");
  // 화면이 가져오기를 기다리는 동안 에이전트나 터미널이 일을 시작했을 수 있다.
  if (!from || !(await isAt(cwd, from, headOid))) return refuse(MOVED);
  if ((await git("status", "--porcelain", "--untracked-files=no")) !== "") return refuse("커밋하지 않은 변경이 있어서 브랜치를 떠나지 않았습니다.");
  const folder = await branchFolder(cwd, base);
  if (folder) return refuse(`${base} 브랜치는 ${folder} 에서 쓰고 있습니다.`);
  const tip = await git("rev-parse", "--verify", "-q", `refs/remotes/origin/${base}`);
  if (!tip) return refuse(`origin 에 ${base} 브랜치가 없습니다.`);
  const local = await git("rev-parse", "--verify", "-q", `refs/heads/${base}`);
  // 이 PC 의 `base` 에만 있는 커밋은 버리지 않는다. 그때에는 있는 그대로 간다.
  const updated = local === null || (await git("merge-base", "--is-ancestor", local, tip)) !== null;
  if (local !== null && updated) {
    // 가기 전에 앞으로 옮긴다: 옛 `base` 의 파일을 쓰지 않는다. 이 fetch 는 그 사이에 커밋이 생긴 브랜치와 다른 폴더가 쓰는 브랜치를 거절한다.
    const moved = await runGit(cwd, ["fetch", "--quiet", "--no-tags", "--no-auto-maintenance", "--no-recurse-submodules", "--no-write-fetch-head", ".", `refs/remotes/origin/${base}:refs/heads/${base}`], 4096);
    if (moved.code !== 0 || moved.timedOut) return refuse(failureMessage(moved, `${base} 브랜치가 그 사이에 바뀌어서 앞으로 옮기지 못했습니다. 다시 하세요.`));
  }
  const args = local === null ? ["-c", base, "--track", `origin/${base}`] : [base];
  const switched = await switchTo(cwd, args, base, updated ? tip : local, { userSettings: true, timeoutMs: PUSH_TIMEOUT_MS, env: { ...NO_PROMPT_ENV, ...ENGLISH } });
  return switched.ok ? { ...switched, updated } : switched;
}

/** `FETCH_HEAD` 가 적는 주소이다. git 은 사용자 이름과 암호, 끝의 `/` 와 `.git` 을 뺀다. */
const recordedUrl = (url: string) => url.replace(/\/+$/, "").replace(/\.git$/, "").replace(/^([a-z][a-z0-9+.-]*:\/\/)?[^/\\@]*@/i, "$1");

/**
 * `origin` 을 마지막으로 가져온 때이다 (Unix 초). `origin` 이 없으면 null 이다. 작업 트리마다 기록이 따로 있다. 실패한 fetch 는
 * 기록을 비우므로, 빈 기록이 더 새것이면 지워진 때를 알 수 없다.
 */
export async function readFetchedAt(cwdInput: unknown): Promise<number | "unknown" | null> {
  const cwd = await requireDirectory(cwdInput);
  const common = await gitLine(cwd, "rev-parse", "--git-common-dir");
  const url = await gitLine(cwd, "remote", "get-url", "origin");
  if (!common || !url) return null;
  const root = resolve(cwd, common);
  const worktrees = await readdir(join(root, "worktrees")).catch(() => []);
  const records = await Promise.all([root, ...worktrees.map((name) => join(root, "worktrees", name))].map(async (folder) => {
    const path = join(folder, "FETCH_HEAD");
    return stat(path).then(({ mtimeMs }) => ({ path, mtimeMs }), () => null);
  }));
  for (const { path, mtimeMs } of records.filter((record) => record !== null).sort((left, right) => right.mtimeMs - left.mtimeMs)) {
    const record = await readFile(path, "utf8").catch(() => "");
    if (record === "") break;
    if (record.split(/\r?\n/).some((line) => line.endsWith(` of ${recordedUrl(url)}`))) return Math.floor(mtimeMs / 1000);
  }
  return "unknown";
}

export async function planPush(cwdInput: unknown): Promise<Planned<PushPlan>> {
  const cwd = await requireDirectory(cwdInput);
  const branch = await gitLine(cwd, "symbolic-ref", "-q", "--short", "HEAD");
  if (!branch) return refuse("브랜치가 없습니다. 브랜치를 만든 뒤에 push 하세요.");
  const remoteUrl = await gitLine(cwd, "remote", "get-url", "--push", "--all", "origin");
  if (!remoteUrl) return refuse("원격 저장소 origin 이 없습니다.");
  if (remoteUrl.includes("\n")) return refuse("push 주소가 여러 개입니다. 터미널에서 대상 주소를 확인하세요.");
  const commit = await gitLine(cwd, "rev-parse", "--verify", "HEAD");
  if (!commit) return refuse("push 할 커밋이 없습니다.");
  const observedRemoteCommit = (await tracksPushTarget((...args) => gitLine(cwd, ...args))) ? await gitLine(cwd, "rev-parse", "--verify", "--quiet", "--end-of-options", "refs/remotes/origin/" + branch) : null;
  return { ok: true, plan: { cwd, branch, remoteUrl, commit, observedRemoteCommit } };
}

/** 현재 브랜치를 `origin` 의 같은 이름 브랜치로 push 한다. 원격이 앞서 있으면 git 이 거절한다. 강제로 덮어쓰지 않는다. */
export async function executePush(plan: PushPlan): Promise<GitPublishResult> {
  const current = await planPush(plan.cwd);
  if (!current.ok) return current;
  if (current.plan.branch !== plan.branch || current.plan.remoteUrl !== plan.remoteUrl || current.plan.commit !== plan.commit) {
    return refuse("확인하는 동안 브랜치나 원격이 바뀌었습니다. 다시 확인하세요.");
  }
  const ref = `refs/heads/${plan.branch}`;
  const expected = plan.observedRemoteCommit;
  const args = ["push", "--no-follow-tags"];
  const env = { ...NO_PROMPT_ENV, ...ENGLISH, NO_COLOR: "1", GIT_NO_REPLACE_OBJECTS: "1", GIT_GRAFT_FILE: devNull };
  if (expected === null) {
    // No reviewed tip: keep plain Git fast-forward/creation semantics. Never grant a lease here.
    args.push("--set-upstream", "origin", `${ref}:${ref}`);
  } else {
    // A lease alone can authorize a rewrite. Prove ancestry on the real objects, then send those exact OIDs.
    const ancestry = await runGit(plan.cwd, ["-c", "core.commitGraph=false", "merge-base", "--is-ancestor", expected, plan.commit], 4096, { env });
    if (ancestry.timedOut || ancestry.code !== 0 && ancestry.code !== 1) return refuse("원격 브랜치와 비교하지 못해서 push 하지 않았습니다. 가져오기를 한 뒤에 다시 하세요.");
    if (ancestry.code === 1) return refuse("원격 브랜치에 이 브랜치에 없는 커밋이 있습니다. 가져와서 합친 뒤에 다시 push 하세요.");
    args.push(`--force-with-lease=${ref}:${expected}`, "origin", `${plan.commit}:${ref}`);
  }
  // git 은 pre-push hook 의 표준 출력을 stderr 로 옮기지 않는다.
  const output = await runGit(plan.cwd, args, 1 << 16, { timeoutMs: PUSH_TIMEOUT_MS, env, hookLog: true });
  // hook 의 기록에도 같은 말이 있을 수 있다. 그래서 git 이 실패했을 때만, git 이 쓰는 줄의 모양으로 찾는다.
  if (output.code !== 0 && /^ ! \[rejected\].*\((?:stale info|fetch first|non-fast-forward)\)/m.test(output.stderr)) {
    // 무엇이 앞서 있는지 알아야 다음 일을 할 수 있다. 사용자가 방금 이 원격에 쓰기로 했으므로 바로 가져온다.
    const fetched = await fetchOrigin(plan.cwd);
    return refuse(`origin 의 ${plan.branch} 에 이 브랜치에 없는 커밋이 있어서 올리지 않았습니다.${fetched.ok ? "" : ` 그 커밋을 가져오지도 못했습니다. ${fetched.message}`}`);
  }
  if (output.code !== 0 || output.timedOut) return refuse(failureMessage(output, "git push 가 실패했습니다."));
  if (expected !== null) {
    // Git's --set-upstream needs a named source branch; the leased push must use the reviewed OID.
    const upstream = await runGit(plan.cwd, ["branch", "--set-upstream-to=refs/remotes/origin/" + plan.branch, "--", plan.branch], 4096);
    if (upstream.code !== 0) return refuse("push는 완료했지만 로컬 upstream을 설정하지 못했습니다.");
  }
  return { ok: true, url: null };
}

function validDraft(input: unknown): PullRequestDraft | null {
  const fields = (input ?? {}) as Partial<PullRequestDraft>;
  const title = typeof fields.title === "string" ? fields.title.trim() : "";
  if (title.length === 0 || title.length > TITLE_LIMIT || /[\r\n]/.test(title)) return null;
  if (typeof fields.body !== "string" || fields.body.length > BODY_LIMIT) return null;
  if (typeof fields.base !== "string" || !BRANCH_NAME.test(fields.base)) return null;
  return { title, body: fields.body, base: fields.base, draft: fields.draft === true };
}

/** PR 을 만들 수 있는지 확인한다. 브랜치가 `origin` 에 있고 push 하지 않은 커밋이 없어야 한다. */
export async function planPullRequest(cwdInput: unknown, input: unknown, run: GhRunner = runGh): Promise<Planned<PullRequestPlan>> {
  const cwd = await requireDirectory(cwdInput);
  const draft = validDraft(input);
  if (!draft) return refuse("제목(한 줄, 256자까지), 본문(60,000자까지), 대상 브랜치를 확인하세요.");
  const branch = await gitLine(cwd, "symbolic-ref", "-q", "--short", "HEAD");
  if (!branch) return refuse("브랜치가 없습니다.");
  if (branch === draft.base) return refuse("대상 브랜치가 현재 브랜치와 같습니다.");
  const repository = parseGitHubRemote((await gitLine(cwd, "remote", "get-url", "origin")) ?? "");
  if (!repository) return refuse("origin 이 GitHub 저장소가 아닙니다.");
  const remoteBranch = `refs/remotes/origin/${branch}`;
  const unpushed = await gitLine(cwd, "rev-list", "--count", "--end-of-options", `${remoteBranch}..HEAD`);
  if (unpushed === null) return refuse("이 브랜치는 아직 push 하지 않았습니다. 먼저 push 하세요.");
  if (unpushed !== "0") return refuse(`push 하지 않은 커밋이 ${unpushed}개 있습니다. 먼저 push 하세요.`);
  let login: string;
  try {
    login = (await run(["api", "user", "--jq", ".login"])).trim();
  } catch (error) {
    return refuse(error instanceof Error ? error.message : String(error));
  }
  if (!login) return refuse("GitHub 계정을 확인하지 못했습니다. 터미널에서 `gh auth login` 으로 로그인하세요.");
  return { ok: true, plan: { repository, branch, ...draft, login } };
}

/** gh 로 PR 을 만든다. gh 는 저장소 밖에서 실행한다. 그래서 저장소와 브랜치를 인자로 준다. */
export async function executePullRequest(plan: PullRequestPlan, run: GhRunner = runGhWrite): Promise<GitPublishResult> {
  // 본문은 표준 입력으로 준다. Windows 는 명령행 전체가 32,767자를 넘으면 프로세스를 만들지 못한다. 본문은 60,000자까지 받는다.
  const args = ["pr", "create", "--repo", plan.repository, `--head=${plan.branch}`, `--base=${plan.base}`, `--title=${plan.title}`, "--body-file", "-"];
  try {
    const output = await run(plan.draft ? [...args, "--draft"] : args, plan.body);
    const url = output.split(/\s+/).find((word) => word.startsWith("https://github.com/")) ?? null;
    return { ok: true, url };
  } catch (error) {
    if (error instanceof GhTimeoutError) {
      return { ok: false, unconfirmed: true, message: "응답이 늦어 PR 이 만들어졌는지 모릅니다. GitHub 에서 확인한 뒤에 다시 시도하세요." };
    }
    return refuse(error instanceof Error ? error.message : String(error));
  } finally {
    // 방금 만든 PR 이 바로 보이게 한다. 실패해도 PR 이 있을 수 있다.
    clearPullRequestCache();
  }
}
