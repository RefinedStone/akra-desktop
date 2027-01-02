// 대화가 바꾼 파일이 있는 저장소를 찾는다. 화면 저장소를 읽지 않는다.
import type { AkraBridge } from "../../shared/bridge";
import type { TurnView } from "./transcript";
import { changedPath } from "./turnFiles";

/** main 이 한 번에 받는 수이다. */
const PATH_LIMIT = 500;

/** 바뀐 파일의 절대 경로이다. 폴더마다 하나이고, 최근에 바꾼 것이 먼저이다. */
export function changedFolders(turns: readonly TurnView[], cwd: string): string[] {
  const folders = new Map<string, string>();
  for (const item of turns.toReversed().flatMap((turn) => turn.items.toReversed())) {
    if (item.type !== "fileChange" || item.status !== "completed") continue;
    for (const change of item.changes) {
      const path = changedPath(change.kind.type === "update" ? change.kind.move_path ?? change.path : change.path, cwd);
      const folder = path.replace(/[^\\/]*$/, "");
      if (!folders.has(folder)) folders.set(folder, path);
    }
  }
  return [...folders.values()].slice(0, PATH_LIMIT - 1);
}

/** 작업 폴더의 저장소가 아닌 저장소이다. */
export async function otherRepositories(git: Pick<AkraBridge, "gitRoots">, cwd: string, paths: readonly string[]): Promise<string[]> {
  if (paths.length === 0) return [];
  const [own, ...roots] = await git.gitRoots([`${cwd}/.git`, ...paths]);
  return [...new Set(roots.filter((root) => root !== null && root !== own))] as string[];
}
