import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

import { readFreeSpace } from "../src/main/freeSpace";

describe("readFreeSpace", () => {
  it("reads the drive of a folder and leaves out what it cannot read", async () => {
    const space = await readFreeSpace([tmpdir(), null, "relative", join(tmpdir(), "akra-no-such-folder"), "\\\\host\\share"]);
    expect(space?.free).toBeGreaterThan(0);
    expect(space?.drive).toMatch(process.platform === "win32" ? /^[A-Z]:$/i : /^$/);
    expect(await readFreeSpace([null, "\\\\host\\share"])).toBeNull();
  });
});
