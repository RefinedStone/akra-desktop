import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test } from "vitest";

import { leaseDelegation, observeDelegation, openClaim, pidAlive } from "../src/main/hostLeaseState";

test("open claim is the latest generation without a release marker", () => {
  expect(openClaim([])).toBe(0);
  expect(openClaim(["claim-1", "released-1"])).toBe(0);
  expect(openClaim(["claim-1", "released-1", "claim-2", ".claim-tmp"])).toBe(2);
  expect(openClaim(["claim-2", "claim-10", "released-2"])).toBe(10);
});

test("lease delegation names the live holder", () => {
  const alive = (pid: number) => pid !== 9;
  expect(leaseDelegation(7, 7, alive)).toBe("this_app");
  expect(leaseDelegation(8, 7, alive)).toBe("other_app");
  expect(leaseDelegation(9, 7, alive)).toBe("waiting");
  expect(leaseDelegation(Number.NaN, 7, alive)).toBe("unknown");
  expect(leaseDelegation(7, 7, () => { throw new Error("EPERM"); })).toBe("unknown");
});

test("pid check treats only ESRCH as gone", () => {
  const fail = (code: string) => () => { throw Object.assign(new Error(code), { code }); };
  expect(pidAlive(1, () => true)).toBe(true);
  expect(() => pidAlive(1, fail("EPERM"))).toThrow("EPERM");
  expect(pidAlive(1, fail("ESRCH"))).toBe(false);
});

test("observe delegation reads lease files without taking the lease", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-host-lease-"));
  try {
    expect(await observeDelegation(home, false)).toBe("off");
    expect(await observeDelegation(home, true)).toBe("waiting");
    const directory = join(home, "host-lease-v1");
    await mkdir(directory);
    await writeFile(join(directory, "claim-1"), String(process.pid));
    expect(await observeDelegation(home, true, () => true)).toBe("this_app");
    await writeFile(join(directory, "released-1"), "");
    await writeFile(join(directory, "claim-2"), "4242");
    expect(await observeDelegation(home, true, () => true)).toBe("other_app");
    expect(await observeDelegation(home, true, () => false)).toBe("waiting");
    await writeFile(join(directory, "claim-3"), "invalid");
    expect(await observeDelegation(home, true)).toBe("unknown");
    await mkdir(join(directory, "claim-4"));
    expect(await observeDelegation(home, true)).toBe("unknown");
  } finally {
    await rm(home, { recursive: true, force: true });
  }
});
