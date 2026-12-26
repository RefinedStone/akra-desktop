import { expect, it } from "vitest";

import { countUnseen } from "./newFeatures";

it("counts what came after the last announced feature", () => {
  const features = ["c", "b", "a"].map((id) => ({ id, at: "", title: id }));
  expect(countUnseen(features, null)).toBe(0);
  expect(countUnseen(features, "c")).toBe(0);
  expect(countUnseen(features, "a")).toBe(2);
  expect(countUnseen(features, "older than the list")).toBe(3);
});
