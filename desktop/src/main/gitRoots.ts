// 파일이 있는 저장소(작업 트리)의 폴더를 찾는다. git 을 실행하지 않고, 위로 가면서 `.git` 이 있는지만 본다.
import { lstat, realpath } from "node:fs/promises";
import { dirname, isAbsolute, join, parse, resolve } from "node:path";

import { leadsToNetwork } from "./answerFile";

const PATH_LIMIT = 500;

/** 링크를 따라간 실제 폴더이다. 지워진 폴더이면 남아 있는 가장 가까운 폴더이다. */
const existing = (folder: string): Promise<string> =>
  realpath(folder).catch(() => dirname(folder) === folder ? folder : existing(dirname(folder)));

/** 받은 차례대로 준다. 저장소 밖의 파일과 이 PC 에 없는 폴더의 파일은 null 이다. */
export async function gitRoots(paths: unknown): Promise<(string | null)[]> {
  if (!Array.isArray(paths) || paths.length > PATH_LIMIT || !paths.every((path) => typeof path === "string" && !path.includes("\0"))) {
    throw new Error("파일 경로의 목록이 아닙니다.");
  }
  const known = new Map<string, Promise<string | null>>();
  const rootOf = (folder: string): Promise<string | null> => {
    const before = known.get(folder);
    if (before) return before;
    const root = lstat(join(folder, ".git")).then(() => folder, () => dirname(folder) === folder ? null : rootOf(dirname(folder)));
    known.set(folder, root);
    return root;
  };
  return Promise.all((paths as string[]).map(async (path) => {
    // 네트워크 경로는 있는지 묻기만 해도 그 서버에 이 PC 의 로그인 정보가 간다.
    if (!isAbsolute(path) || /^[\\/]{2}/.test(path)) return null;
    const folder = dirname(resolve(path));
    return await leadsToNetwork(parse(folder).root, folder) ? null : rootOf(await existing(folder));
  }));
}
