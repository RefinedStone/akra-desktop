import { statfs } from "node:fs/promises";
import { isAbsolute, parse } from "node:path";

import type { FreeSpace } from "../shared/bridge";

/** 경로들의 드라이브 중 남은 공간이 가장 작은 것이다. 읽지 못한 것은 뺀다. 네트워크 폴더는 답이 늦을 수 있어서 보지 않는다. */
export async function readFreeSpace(paths: readonly unknown[], read: (path: string) => Promise<{ bavail: number; bsize: number }> = statfs): Promise<FreeSpace | null> {
  const local = paths.filter((path): path is string => typeof path === "string" && isAbsolute(path) && !/^[\\/]{2}/.test(path));
  const spaces = await Promise.all(local.map(async (path): Promise<FreeSpace | null> => {
    const space = await read(path).catch(() => null);
    return space && { drive: parse(path).root.replace(/[\\/]$/, ""), free: space.bavail * space.bsize };
  }));
  return spaces.reduce((least, space) => (space && (!least || space.free < least.free) ? space : least), null);
}
