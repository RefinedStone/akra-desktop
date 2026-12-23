import type { GitChangedFile } from "../../shared/bridge";

export function filterChangedFiles(files: readonly GitChangedFile[], query: string): GitChangedFile[] {
  const term = query.trim().toLocaleLowerCase();
  return files.filter((file) => !term || [file.path, file.originalPath ?? ""].some((path) => path.toLocaleLowerCase().includes(term)));
}


/** 본 파일을 뺀다. 펼친 파일은 보았어도 남긴다: 참조나 에이전트가 연 파일이 사라지지 않는다. */
export function withoutReviewed(files: readonly GitChangedFile[], reviewed: ReadonlySet<string>, opened: ReadonlySet<string>): GitChangedFile[] {
  return files.filter((file) => !reviewed.has(file.path) || opened.has(file.path));
}
