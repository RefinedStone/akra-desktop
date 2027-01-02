// 읽지 못한 설정 파일을 지킨다. 읽지 못하면 앱은 기본값으로 시작하고, 다음 저장은 파일 전체를 바꾼다.
import { renameSync } from "node:fs";

const unreadable = new Set<string>();

/** 파일이 없는 것은 첫 실행이다. 그 밖의 오류(문법 오류, 읽기 오류)는 원본이 남아 있다. */
export function noteUnreadable(path: string, error: unknown): void {
  if ((error as NodeJS.ErrnoException).code !== "ENOENT") unreadable.add(path);
}

/** 덮어쓰기 바로 전에 부른다. 원본을 옮기지 못하면 예외를 던진다: 그때는 저장하지 않는다. */
export function keepUnreadable(path: string): void {
  if (!unreadable.has(path)) return;
  try {
    renameSync(path, `${path}.corrupt-${Date.now()}`);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
  unreadable.delete(path);
}
