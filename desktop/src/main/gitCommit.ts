// 변경 패널에서 모두 스테이지하고 커밋한다 (R10). 이 PC 의 저장소만 바꾼다. push 는 `gitPublish.ts` 가 따로 확인하고 한다.
import { locale, t } from "../shared/i18n";
import type { GitCommitRefusal, GitCommitResult, GitStageAllResult, GitStatusResult } from "../shared/bridge";
import { isConflictStatus, stageState } from "../shared/gitChange";
import { anyContentFilter, failureMessage, FILTER_MESSAGE, readGitStatus, requireDirectory, runGit } from "./gitStatus";

const MESSAGE_LIMIT = 10_000;
/** 저장소의 hook 이 시험을 돌릴 수 있다. */
const COMMIT_TIMEOUT_MS = 10 * 60_000;

type Loaded = Extract<GitStatusResult, { ok: true }> & { root: string };

/** 거절한 까닭과 그때의 HEAD 이다. */
const refuse = ({ headOid }: { headOid?: string }, message: string): GitCommitRefusal => ({ ok: false, message, headOid: headOid ?? null });

async function readRepository(cwdInput: unknown): Promise<Loaded | GitCommitRefusal> {
  const cwd = await requireDirectory(cwdInput);
  const status = await readGitStatus(cwd);
  if (!status.ok) return status;
  if (status.truncated) return refuse(status, t("main.tooManyChanges"));
  if (status.files.some((file) => isConflictStatus(file.status))) return refuse(status, t("main.conflictsFirst"));
  const top = await runGit(cwd, ["rev-parse", "--show-toplevel"], 4096);
  if (top.code !== 0) return refuse(status, failureMessage(top, t("main.notGit")));
  return { ...status, root: top.stdout.trim() };
}

/** 목록의 변경을 모두 스테이지하거나 모두 취소한다. 파일이 아주 많은 새 폴더와 다른 저장소는 빼고 그 이름을 돌려준다. */
export async function stageAll(cwd: unknown, stage: unknown): Promise<GitStageAllResult> {
  const repository = await readRepository(cwd);
  if (!repository.ok) return repository;
  const { root } = repository;
  if (stage !== true) {
    // 첫 커밋 전에는 HEAD 가 없어서 `restore --staged` 가 실패한다. `-f` 가 없으면 스테이지한 뒤에 고친 파일을 거절한다. 파일은 그대로 둔다.
    const head = await runGit(root, ["rev-parse", "--verify", "-q", "HEAD"], 4096);
    const undone = await runGit(root, head.code === 0 ? ["restore", "--staged", "--", ":/"] : ["rm", "--cached", "-f", "-r", "-q", "--", ":/"], 4096);
    return undone.code === 0 ? { ok: true, skipped: [] } : refuse(repository, failureMessage(undone, t("main.unstageFailed")));
  }
  const open = repository.files.filter((file) => stageState(file).unstaged);
  const skipped = open.filter((file) => file.directory).map((file) => file.path);
  const listed = open.filter((file) => !file.directory);
  // 스테이지 전에 옮긴 파일은 이전 경로도 함께 올린다.
  const tracked = listed.filter((file) => !file.untracked).flatMap((file) => (file.status[1] === "R" && file.originalPath ? [file.originalPath, file.path] : [file.path]));
  const fresh = listed.filter((file) => file.untracked).map((file) => file.path);
  if (listed.length === 0) return refuse(repository, skipped.length > 0 ? t("main.onlySkipped", { folders: skipped.join(", ") }) : t("main.nothingToStage"));
  if (await anyContentFilter(root, [...tracked, ...fresh])) return refuse(repository, FILTER_MESSAGE);
  // 파일을 지우고 같은 이름의 폴더를 만들었으면 `-A` 는 목록에 없는 폴더의 파일까지 올린다. 추적하는 파일은 `-u` 로 올린다.
  for (const [mode, paths] of [["-u", tracked], ["-A", fresh]] as const) {
    if (paths.length === 0) continue;
    // 경로가 많으면 명령행의 한도를 넘는다. 그래서 표준 입력으로 준다.
    const added = await runGit(root, ["add", mode, "--pathspec-from-file=-", "--pathspec-file-nul"], 4096, { stdin: paths.map((path) => `:(top,literal)${path}`).join("\0") });
    if (added.code !== 0 || added.timedOut) return refuse(repository, failureMessage(added, t("main.stageFailed")));
  }
  return { ok: true, skipped };
}

/**
 * 스테이지한 변경을 커밋한다. 저장소의 hook 도 실행한다. `stagedId` 는 화면이 보여 준 목록의 지문이다. 에이전트가 그 사이에
 * 스테이지나 브랜치를 바꿨으면 거절한다.
 */
export async function commitStaged(cwd: unknown, messageInput: unknown, stagedId: unknown): Promise<GitCommitResult> {
  const message = typeof messageInput === "string" ? messageInput.trim() : "";
  if (message.length === 0 || message.length > MESSAGE_LIMIT) return { ok: false, message: t("main.messageLength", { limit: MESSAGE_LIMIT.toLocaleString(locale()) }) };
  const repository = await readRepository(cwd);
  if (!repository.ok) return repository;
  if (repository.branch === null) return refuse(repository, t("main.commitNoBranch"));
  if (!repository.files.some((file) => stageState(file).staged)) return refuse(repository, t("main.nothingStaged"));
  if (!repository.stagedId || stagedId !== repository.stagedId) return refuse(repository, t("main.stagedDiffers"));
  const output = await runGit(repository.root, ["commit", "-q", "-F", "-"], 1 << 16, {
    userSettings: true, hookLog: true, stdin: message, timeoutMs: COMMIT_TIMEOUT_MS, env: { GIT_TERMINAL_PROMPT: "0", NO_COLOR: "1" },
  });
  if (output.code !== 0 || output.timedOut) return refuse(repository, failureMessage(output, t("main.gitCommitFailed")));
  const head = await runGit(repository.root, ["rev-parse", "--short", "HEAD"], 256);
  return { ok: true, shortSha: head.stdout.trim() };
}
