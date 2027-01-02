// 한 턴에 바뀐 파일의 목록이다. 기록에는 고친 일마다 변경이 하나씩 있으므로, 같은 파일의 변경을 한 줄로 모은다.
import type { TurnDiffFileSource } from "./diff";

export interface TurnFile {
  /** 모델이 준 경로이다. */
  path: string;
  name: string;
  /** 작업 폴더에서 시작하는 폴더이다. 작업 폴더 밖의 파일은 `outside` 에서 시작한다. */
  folder: string;
  /** 작업 폴더에서 시작하는 경로이다. 밖의 파일은 null 이다. */
  workspacePath: string | null;
  /** 고친 차례이다. */
  edits: TurnDiffFileSource[];
}

const WINDOWS = /^[a-z]:[/\\]|^\\\\/i;

function workspacePath(path: string, cwd: string | null): string | null {
  const windows = WINDOWS.test(cwd ?? path);
  const slashed = (text: string) => windows ? text.replaceAll("\\", "/") : text;
  const normalized = slashed(path);
  if (!normalized.startsWith("/") && !WINDOWS.test(normalized)) return normalized;
  if (cwd === null) return null;
  const prefix = `${slashed(cwd).replace(/\/+$/, "")}/`;
  const same = windows ? normalized.toLowerCase().startsWith(prefix.toLowerCase()) : normalized.startsWith(prefix);
  return same ? normalized.slice(prefix.length) : null;
}

/** 절대 경로이다. 상대 경로는 작업 폴더에서 시작한다. */
export const changedPath = (path: string, cwd: string): string =>
  path.startsWith("/") || WINDOWS.test(path) ? path : `${cwd.replace(/[\\/]+$/, "")}/${path}`;

/** 모든 파일이 있는 가장 깊은 폴더이다. 드라이브나 `/` 밖에 같지 않으면 빈 글이다. */
function commonFolder(paths: readonly string[]): string {
  const [first = [], ...others] = paths.map((path) => path.split("/").slice(0, -1));
  const differs = first.findIndex((part, index) => others.some((other) => other[index] !== part));
  const common = differs < 0 ? first : first.slice(0, differs);
  return common.length > 1 ? common.join("/") : "";
}

/** 작업 폴더의 파일이 먼저이다. `outside` 는 그 밖의 파일이 함께 있는 폴더이다. */
export function turnFiles(sources: readonly TurnDiffFileSource[], cwd: string | null): { files: TurnFile[]; outside: string } {
  const slashed = (path: string) => WINDOWS.test(path) ? path.replaceAll("\\", "/") : path;
  const byFile = new Map<string, Pick<TurnFile, "path" | "workspacePath" | "edits">>();
  for (const source of sources) {
    const path = source.file.movePath ?? source.file.path;
    const inside = workspacePath(path, cwd);
    // 같은 파일을 절대 경로와 상대 경로로, Windows 에서는 다른 구분자와 대소문자로도 적는다.
    const plain = inside === null ? slashed(path) : `./${inside}`;
    const key = WINDOWS.test(cwd ?? path) ? plain.toLowerCase() : plain;
    const file = byFile.get(key);
    if (file) file.edits.push(source);
    else byFile.set(key, { path, workspacePath: inside, edits: [source] });
  }
  const all = [...byFile.values()];
  const outside = commonFolder(all.filter((file) => file.workspacePath === null).map(({ path }) => slashed(path)));
  const files = all.map((file): TurnFile => {
    const shown = file.workspacePath ?? slashed(file.path).slice(outside === "" ? 0 : outside.length + 1);
    const at = shown.lastIndexOf("/");
    return { ...file, name: shown.slice(at + 1), folder: shown.slice(0, Math.max(at, 0)) };
  });
  return { files: [...files.filter((file) => file.workspacePath !== null), ...files.filter((file) => file.workspacePath === null)], outside };
}
