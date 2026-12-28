import { expect, it, vi } from "vitest";

import { hasUnsavedEdits, holdUnsavedEdits, noteUnsavedText, unsavedQuestion, watchUnsaved } from "./unsavedEdits";

it("tells which text is lost at an exit, and does not hold a panel for text that stays", () => {
  const told = vi.fn();
  const stop = watchUnsaved(told);
  noteUnsavedText("commit", true);
  noteUnsavedText("commit", true);
  expect(told.mock.calls).toEqual([[["commit"]]]);
  expect([unsavedQuestion(), hasUnsavedEdits()]).toEqual([null, false]);
  const release = holdUnsavedEdits("버릴까요?");
  expect(told).toHaveBeenLastCalledWith(["issue", "commit"]);
  release();
  noteUnsavedText("commit", false);
  expect(told).toHaveBeenLastCalledWith([]);
  stop();
});
