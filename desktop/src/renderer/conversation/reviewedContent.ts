import type { GitFileDiff } from "../../shared/bridge";

/**
 * 사람이 본 내용의 번호이다. 스냅샷의 번호는 index, HEAD, 저장한 시각이 바뀌어도 달라진다. 스테이지, 다른 파일의 커밋, 같은 내용의
 * 저장은 본 것을 바꾸지 않는다. 원문을 모두 읽지 못한 파일(바이너리, 1 MB 넘음)은 스냅샷의 번호로 엄격하게 본다.
 */
export function reviewedContent(diff: GitFileDiff): string | null {
  const { snapshot } = diff;
  if (!snapshot) return null;
  const { old, new: next } = snapshot.contents ?? {};
  if (old?.status !== "complete" || next?.status !== "complete") return snapshot.snapshotId;
  // 지운 파일과 비운 파일은 원문이 같다. 실행 권한만 바꾼 것도 그렇다. diff 의 머리로 구별한다. 새 파일의 보통 모드는 뺀다:
  // 스테이지하기 전에는 머리가 없다.
  const modes = diff.kind === "gitDiff" ? diff.text.match(/^(?:(?:deleted file|old|new) mode \d+|new file mode (?!100644$)\d+)$/gm) : null;
  return JSON.stringify([snapshot.originalPath, old.hash, next.hash, modes]);
}
