import type { statfs } from "node:fs/promises";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

import { readFreeSpace } from "../src/main/freeSpace";

/** 폴더마다 정한 블록 수를 답한다. 정하지 않은 폴더는 끝까지 답하지 않는다. */
const disk = (blocks: Record<string, number>, asked: string[] = []) => ((path: string) => {
  asked.push(path);
  return path in blocks ? Promise.resolve({ bavail: blocks[path], bsize: 4096 }) : new Promise(() => undefined);
}) as unknown as typeof statfs;

describe("readFreeSpace", () => {
  it("reads the drive of a folder and leaves out what it cannot read", async () => {
    const space = await readFreeSpace([tmpdir(), null, "relative", join(tmpdir(), "akra-no-such-folder")]);
    expect(space?.free).toBeGreaterThan(0);
    expect(space?.drive).toMatch(process.platform === "win32" ? /^[A-Z]:$/i : /^$/);
    expect(await readFreeSpace([null, "relative"])).toBeNull();
  });

  it("says the smaller space, also when it is zero", async () => {
    expect((await readFreeSpace([homedir(), tmpdir()], disk({ [homedir()]: 9, [tmpdir()]: 0 })))?.free).toBe(0);
  });

  it("never asks a network folder", async () => {
    const asked: string[] = [];
    await readFreeSpace(["\\\\host\\share", "//host/share", "\\/host/share", tmpdir()], disk({ [tmpdir()]: 2 }, asked));
    expect(asked).toEqual([tmpdir()]);
  });

  it("does not wait for a drive that never answers, and does not ask it twice", async () => {
    const asked: string[] = [], slow = join(tmpdir(), "slow"), read = disk({ [tmpdir()]: 2 }, asked);
    for (const _ of [1, 2]) expect((await readFreeSpace([tmpdir(), slow], read, 20))?.free).toBe(8192);
    expect(asked.filter((path) => path === slow)).toHaveLength(1);
  });
});
