// 변경 패널에서 모두 스테이지하고 커밋한다 (R10). 이 PC 의 저장소만 바꾼다. push 는 `gitPublish.ts` 가 따로 확인하고 한다.
import type { GitCommitResult, GitStageAllResult, GitStatusResult } from "../shared/bridge";
import { isConflictStatus, stageState } from "../shared/gitChange";
import { anyContentFilter, failureMessage, FILTER_MESSAGE, readGitStatus, requireDirectory, runGit } from "./gitStatus";

const MESSAGE_LIMIT = 10_000;
/** 저장소의 hook 이 시험을 돌릴 수 있다. */
const COMMIT_TIMEOUT_MS = 10 * 60_000;

type Loaded = Extract<GitStatusResult, { ok: true }> & { root: string };

const refuse = (message: string): { ok: false; message: string } => ({ ok: false, message });

async function readRepository(cwdInput: unknown): Promise<Loaded | { ok: false; message: string }> {
  const cwd = await requireDirectory(cwdInput);
  const status = await readGitStatus(cwd);
  if (!status.ok) return status;
  if (status.truncated) return refuse("바뀐 파일이 많아 일부만 읽었습니다. 터미널에서 하십시오.");
  if (status.files.some((file) => isConflictStatus(file.status))) return refuse("충돌 상태의 파일이 있습니다. 터미널에서 먼저 해결하십시오.");
  const top = await runGit(cwd, ["rev-parse", "--show-toplevel"], 4096);
  if (top.code !== 0) return refuse(failureMessage(top, "git 저장소가 아닙니다."));
  return { ...status, root: top.stdout.trim() };
}

/** 목록의 변경을 모두 스테이지하거나 모두 취소한다. 파일이 아주 많은 새 폴더와 다른 저장소는 빼고 그 이름을 돌려준다. */
export async function stageAll(cwd: unknown, stage: unknown): Promise<GitStageAllResult> {
  const repository = await readRepository(cwd);
  if (!repository.ok) return repository;
  const { root } = repository;
  if (stage !== true) {
    // 첫 커밋 전에는 HEAD 가 없어서 `restore --staged` 가 실패한다.
    const head = await runGit(root, ["rev-parse", "--verify", "-q", "HEAD"], 4096);
    const undone = await runGit(root, head.code === 0 ? ["restore", "--staged", "--", ":/"] : ["rm", "--cached", "-r", "-q", "--", ":/"], 4096);
    return undone.code === 0 ? { ok: true, skipped: [] } : refuse(failureMessage(undone, "스테이지를 취소하지 못했습니다."));
  }
  const open = repository.files.filter((file) => stageState(file).unstaged);
  const skipped = open.filter((file) => file.directory).map((file) => file.path);
  // 스테이지 전에 옮긴 파일은 이전 경로도 함께 올린다.
  const paths = open.filter((file) => !file.directory).flatMap((file) => (file.status[1] === "R" && file.originalPath ? [file.originalPath, file.path] : [file.path]));
  if (paths.length === 0) return refuse(skipped.length > 0 ? `파일이 아주 많은 폴더나 다른 저장소만 남았습니다: ${skipped.join(", ")}` : "스테이지할 변경이 없습니다.");
  if (await anyContentFilter(root, paths)) return refuse(FILTER_MESSAGE);
  // 경로가 많으면 명령행의 한도를 넘는다. 그래서 표준 입력으로 준다.
  const added = await runGit(root, ["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"], 4096, { stdin: paths.map((path) => `:(top,literal)${path}`).join("\0") });
  return added.code === 0 && !added.timedOut ? { ok: true, skipped } : refuse(failureMessage(added, "스테이지하지 못했습니다."));
}

/**
 * 스테이지한 변경을 커밋한다. 저장소의 hook 도 실행한다. `shown` 은 화면이 보여 준 스테이지한 경로이다. 에이전트가 그 사이에
 * 다른 파일을 스테이지했으면 거절한다.
 */
export async function commitStaged(cwd: unknown, messageInput: unknown, shown: unknown): Promise<GitCommitResult> {
  const message = typeof messageInput === "string" ? messageInput.trim() : "";
  if (message.length === 0 || message.length > MESSAGE_LIMIT) return refuse(`커밋 메시지는 1자부터 ${MESSAGE_LIMIT.toLocaleString()}자까지입니다.`);
  const repository = await readRepository(cwd);
  if (!repository.ok) return repository;
  if (repository.branch === null) return refuse("브랜치가 없습니다. 브랜치를 만든 뒤에 커밋하십시오.");
  const staged = repository.files.filter((file) => stageState(file).staged).map((file) => file.path);
  if (staged.length === 0) return refuse("스테이지한 변경이 없습니다.");
  if (!Array.isArray(shown) || [...shown].sort().join("\0") !== [...staged].sort().join("\0")) {
    return refuse("스테이지한 파일이 화면과 다릅니다. 목록을 새로 고친 뒤에 다시 하십시오.");
  }
  // 이 모듈의 git 은 필터를 끈다. hook 이 파일을 다시 스테이지하면 LFS 파일의 원본이 들어간다.
  if (await anyContentFilter(repository.root, staged)) return refuse(FILTER_MESSAGE);
  const output = await runGit(repository.root, ["commit", "-q", "-F", "-"], 1 << 16, {
    stdin: message, timeoutMs: COMMIT_TIMEOUT_MS, env: { GIT_TERMINAL_PROMPT: "0", NO_COLOR: "1" },
  });
  if (output.code !== 0 || output.timedOut) return refuse(failureMessage(output, "git commit 이 실패했습니다."));
  const head = await runGit(repository.root, ["rev-parse", "--short", "HEAD"], 256);
  return { ok: true, shortSha: head.stdout.trim() };
}
