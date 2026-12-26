// 변경 패널에서 바뀐 그림의 앞과 뒤를 읽는다. 화면은 이 PC 의 파일을 직접 읽지 못하므로 `data:` 주소로 준다 (CSP).
import { lstat, readFile, realpath } from "node:fs/promises";
import { relative } from "node:path";

import type { GitPicture, GitPictures } from "../shared/bridge";
import { IMAGE_LIMIT_BYTES, imageUrl } from "./answerFile";
import { isOutsideRoot, LOCAL_GIT_READ, repositoryFile, type RepositoryFile, runGit } from "./gitStatus";

const ABSENT: GitPicture = { missing: "absent" };
/** 너무 크거나, 그림이 아니거나(LFS 의 포인터), 저장소 밖을 가리킨다. */
const UNREADABLE: GitPicture = { missing: "unreadable" };

function picture(bytes: Buffer): GitPicture {
  const url = imageUrl(bytes);
  return url ? { url } : UNREADABLE;
}

/** `HEAD:` 나 `:0:` (스테이지)에 있는 그림이다. */
async function storedPicture(file: RepositoryFile, revision: "HEAD:" | ":0:"): Promise<GitPicture> {
  const blob = await runGit(file.root, ["cat-file", "blob", `${revision}${file.relativePath}`], IMAGE_LIMIT_BYTES, { ...LOCAL_GIT_READ, encoding: "latin1" });
  if (blob.truncated || blob.timedOut) return UNREADABLE;
  return blob.code === 0 ? picture(Buffer.from(blob.stdout, "latin1")) : ABSENT;
}

async function workingPicture(file: RepositoryFile): Promise<GitPicture> {
  const info = await lstat(file.target).catch(() => null);
  if (!info) return ABSENT;
  if (!info.isFile() || info.size > IMAGE_LIMIT_BYTES) return UNREADABLE;
  const [root, target] = await Promise.all([realpath(file.root), realpath(file.target)]);
  return isOutsideRoot(relative(root, target)) ? UNREADABLE : picture(await readFile(target));
}

export async function readGitPictures(cwd: unknown, path: unknown, originalPath: unknown, source: unknown): Promise<GitPictures> {
  if (source !== "head_worktree" && source !== "head_index" && source !== "index_worktree" && source !== "untracked") throw new Error("지원하지 않는 비교 기준입니다.");
  const file = await repositoryFile(cwd, path);
  // 이름을 바꾼 파일의 앞은 옛 이름에 있다. 스테이지에는 이미 새 이름으로 있을 수 있다.
  const original = originalPath === null ? file : await repositoryFile(file.root, originalPath);
  const before = async () => {
    if (source === "untracked") return ABSENT;
    if (source !== "index_worktree") return storedPicture(original, "HEAD:");
    const staged = await storedPicture(file, ":0:");
    return "missing" in staged && staged.missing === "absent" ? storedPicture(original, ":0:") : staged;
  };
  const [old, next] = await Promise.all([before(), source === "head_index" ? storedPicture(file, ":0:") : workingPicture(file)]);
  return { before: old, after: next };
}
