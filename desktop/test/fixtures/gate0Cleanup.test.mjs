import { test } from "node:test";
import assert from "node:assert/strict";
import { cleanupSteps, bounded } from "./gate0Cleanup.mjs";

test("window close failure and timeout cannot skip Gateway and fixture cleanup", async () => {
  const calls = [];
  const errors = await cleanupSteps([
    ["window", async () => { throw new Error("close rejected"); }],
    ["timeout", () => bounded(new Promise(() => {}), 5, "close")],
    ["Gateway", async () => calls.push("gateway")],
    ["fixture", async () => calls.push("fixture")],
  ]);
  assert.deepEqual(calls, ["gateway", "fixture"]);
  assert.equal(errors.length, 2);
  assert.match(errors[0], /close rejected/);
  assert.match(errors[1], /timed out/);
});
