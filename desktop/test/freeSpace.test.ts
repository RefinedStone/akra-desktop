import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

import { readFreeSpace } from "../src/main/freeSpace";

describe("readFreeSpace", () => {
  it("reads the drive of a folder and leaves out what it cannot read", async () => {
    const space = await readFreeSpace([tmpdir(), null, "relative", join(tmpdir(), "akra-no-such-folder")]);
    expect(space?.free).toBeGreaterThan(0);
    expect(space?.drive).toMatch(process.platform === "win32" ? /^[A-Z]:$/i : /^$/);
    expect(await readFreeSpace([null, "relative"])).toBeNull();
  });

  it("never asks a network folder", async () => {
    const asked: unknown[] = [];
    const space = await readFreeSpace(["\\\\host\\share", "//host/share", "\\/host/share", tmpdir()], async (path) => {
      asked.push(path);
      return { bavail: 2, bsize: 4096 };
    });
    expect(asked).toEqual([tmpdir()]);
    expect(space?.free).toBe(8192);
  });
});
