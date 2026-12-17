import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "vitest";
import { recordPickerFailure } from "../src/main/pickerFailure";

test("picker diagnostics retain only the latest known stage and reason", t => {
  const dir = mkdtempSync(join(tmpdir(), "akra-picker-"));
  t.onTestFinished(() => rmSync(dir, { recursive: true, force: true }));
  recordPickerFailure(dir, "legacy_row", "model_unavailable");
  recordPickerFailure(dir, "legacy_high", "model_unconfirmed");
  recordPickerFailure(dir, "page text", "model_unavailable");
  recordPickerFailure(dir, "open", "draft text");
  const entry = JSON.parse(readFileSync(join(dir, "picker-failure.json"), "utf8"));
  assert.deepEqual(entry, { at: new Date(entry.at).toISOString(), stage: "legacy_high", reason: "model_unconfirmed" });
  assert.doesNotThrow(() => recordPickerFailure(join(dir, "missing"), "open", "model_unavailable"));
});
