// 변경 패널에서 바뀐 그림의 앞과 뒤를 읽는다. 화면은 이 PC 의 파일을 직접 읽지 못하므로 `data:` 주소로 준다 (CSP).
import type { GitPicture, GitPictures } from "../shared/bridge";
import type { GitSnapshotContent } from "../shared/gitDiffContext";
import { IMAGE_LIMIT_BYTES, imageUrl } from "./answerFile";
import { diffSnapshot, isCurrentSnapshot } from "./gitDiffContext";
import { readRegularFile } from "./gitFileContent";
import { LOCAL_GIT_READ, repositoryFile, type RepositoryFile, runGit } from "./gitStatus";

const ABSENT: GitPicture = { missing: "absent" };
/** 너무 크거나, 그림이 아니거나(LFS 의 포인터), 보통 파일이 아니다. */
const UNREADABLE: GitPicture = { missing: "unreadable" };

function picture(bytes: Buffer): GitPicture {
  const url = bytes.length > IMAGE_LIMIT_BYTES ? null : imageUrl(bytes);
  return url ? { url } : UNREADABLE;
}

async function storedPicture(file: RepositoryFile, revision: string): Promise<GitPicture> {
  const blob = await runGit(file.root, ["cat-file", "blob", `${revision}:${file.relativePath}`], IMAGE_LIMIT_BYTES, { ...LOCAL_GIT_READ, encoding: "latin1" });
  return blob.code !== 0 || blob.truncated || blob.timedOut ? UNREADABLE : picture(Buffer.from(blob.stdout, "latin1"));
}

/** diff 를 읽을 때 그쪽에 파일이 없었거나 비어 있었다. */
const isEmpty = (info: GitSnapshotContent): boolean => info.status === "complete" && info.lineCount === 0;

/** diff 와 같은 상태의 그림을 읽는다. 그 뒤에 파일이나 스테이지가 바뀌었으면 거절한다. 목록이 곧 다시 읽는다. */
export async function readGitPictures(cwd: unknown, snapshotId: unknown): Promise<GitPictures> {
  const cached = typeof snapshotId === "string" ? diffSnapshot(snapshotId) : undefined;
  if (!cached || (await repositoryFile(cwd, cached.file.relativePath)).root !== cached.file.root) throw new Error("diff 를 다시 읽으십시오.");
  const { file, guard, snapshot: { source, originalPath } } = cached;
  const original = originalPath === null || !cached.original ? file : cached.original;
  const [before, after] = await Promise.all([
    isEmpty(cached.old.info) ? ABSENT : storedPicture(original, source === "index_worktree" ? ":0" : guard.headOid ?? "HEAD"),
    isEmpty(cached.new.info) ? ABSENT : source === "head_index" ? storedPicture(file, ":0")
      : readRegularFile(file.root, file.target, IMAGE_LIMIT_BYTES + 1).then(picture, () => UNREADABLE),
  ]);
  if (!await isCurrentSnapshot(cached)) throw new Error("diff 를 읽은 뒤에 파일이 바뀌었습니다.");
  return { before, after };
}
