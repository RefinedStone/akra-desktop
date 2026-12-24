import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test } from "vitest";

import { chatLeaseHome, leaseDelegation, observeDelegation, openClaim, pidAlive } from "../src/main/hostLeaseState";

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
    expect(await observeDelegation(home, false, 77)).toBe("off");
    expect(await observeDelegation(home, true, 77)).toBe("waiting");
    const directory = join(home, "host-lease-v1");
    await mkdir(directory);
    await writeFile(join(directory, "claim-1"), "77");
    // The Web Host takes the lease, not Desktop main.
    expect(await observeDelegation(home, true, 77, () => true)).toBe("this_app");
    expect(await observeDelegation(home, true, null, () => true)).toBe("other_app");
    await writeFile(join(directory, "released-1"), "");
    await writeFile(join(directory, "claim-2"), "4242");
    expect(await observeDelegation(home, true, 77, () => true)).toBe("other_app");
    expect(await observeDelegation(home, true, 77, () => false)).toBe("waiting");
    await writeFile(join(directory, "claim-3"), "invalid");
    expect(await observeDelegation(home, true, 77)).toBe("unknown");
    await mkdir(join(directory, "claim-4"));
    expect(await observeDelegation(home, true, 77)).toBe("unknown");
  } finally {
    await rm(home, { recursive: true, force: true });
  }
});

test("the lease is read from Desktop's own chat home once the jobs moved there", async () => {
  const root = await mkdtemp(join(tmpdir(), "akra-host-lease-"));
  try {
    const [source, own] = [join(root, "source"), join(root, "chat-host")];
    expect(await chatLeaseHome(source, own)).toBe(source);
    // The driver keeps the source home while it holds unfinished work, even though it made this folder.
    await mkdir(join(own, "host-lease-v1"), { recursive: true });
    expect(await chatLeaseHome(source, own)).toBe(source);
    await mkdir(join(own, "chat-jobs-v1"));
    expect(await chatLeaseHome(source, own)).toBe(own);
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});
