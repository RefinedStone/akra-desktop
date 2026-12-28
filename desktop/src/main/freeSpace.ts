import { statfs } from "node:fs/promises";
import { isAbsolute, parse } from "node:path";
import { setTimeout as wait } from "node:timers/promises";

import type { FreeSpace } from "../shared/bridge";

const ANSWER_MS = 2_000;
const pending = new Map<string, Promise<FreeSpace | null>>();

function ask(path: string, read: typeof statfs): Promise<FreeSpace | null> {
  // 끊긴 네트워크 드라이브의 조회는 스레드를 오래 잡는다. 답이 올 때까지 같은 폴더를 다시 묻지 않는다.
  const asked = pending.get(path) ?? read(path)
    .then((space) => ({ drive: parse(path).root.replace(/[\\/]$/, ""), free: space.bavail * space.bsize }), () => null)
    .finally(() => pending.delete(path));
  pending.set(path, asked);
  return asked;
}

/** 폴더들의 드라이브 중 남은 공간이 가장 작은 것이다. 읽지 못했거나 제때 답하지 않은 것은 뺀다. 네트워크 폴더는 묻지 않는다. */
export async function readFreeSpace(paths: readonly unknown[], read: typeof statfs = statfs, limit = ANSWER_MS): Promise<FreeSpace | null> {
  const local = paths.filter((path): path is string => typeof path === "string" && isAbsolute(path) && !/^[\\/]{2}/.test(path));
  const late = wait(limit, null, { ref: false });
  const spaces = await Promise.all(local.map((path) => Promise.race([ask(path, read), late])));
  return spaces.reduce((least, space) => (space && (!least || space.free < least.free) ? space : least), null);
}
