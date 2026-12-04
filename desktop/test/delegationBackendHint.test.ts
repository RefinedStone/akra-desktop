import { expect, test } from "vitest";

import { backendHint } from "../src/renderer/work/delegationHints";

test("the Codex backend login gap names the command that fixes it", () => {
  expect(backendHint("codex_auth_unavailable")).toContain("Codex 앱에서 로그인");
});

test("an incompatible configuration is not a login instruction", () => {
  expect(backendHint("codex_config_incompatible")).toContain("격리 설정");
});

test("other reasons have no hint", () => {
  for (const reason of ["quota", "codex_unavailable", undefined, null]) expect(backendHint(reason)).toBeUndefined();
});
