import { expect, test } from "vitest";

import { backendHint } from "../src/renderer/work/delegationHints";

test("the Codex backend login gap names the command that fixes it", () => {
  expect(backendHint("codex_auth_unavailable")).toContain("akra codex-delegation login");
});

test("other reasons have no hint", () => {
  for (const reason of ["quota", "codex_unavailable", undefined, null]) expect(backendHint(reason)).toBeUndefined();
});
