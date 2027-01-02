// Node 는 import.meta.url 에서 symlink 를 풀지만 process.argv[1] 은 그대로 둔다. 체크아웃이 symlink 나 Windows
// junction 안에 있으면 둘을 그대로 비교할 때 스크립트가 아무 일도 안 하고 종료 코드 0 으로 끝난다.
// `--preserve-symlinks-main` 이면 import.meta.url 도 풀지 않으므로 양쪽을 모두 푼다.
import { existsSync, realpathSync } from "node:fs";
import { fileURLToPath } from "node:url";

/** True when the module was started directly with node, not imported by a test. */
export function isMain(moduleUrl) {
  const entry = process.argv[1];
  return Boolean(entry) && existsSync(entry) && realpathSync(fileURLToPath(moduleUrl)) === realpathSync(entry);
}
