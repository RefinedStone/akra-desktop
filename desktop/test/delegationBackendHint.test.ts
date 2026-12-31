import { expect, test } from "vitest";

import { backendHint, delegationWord } from "../src/renderer/work/delegationHints";

test("the Codex backend login gap names the command that fixes it", () => {
  expect(backendHint("codex_auth_unavailable")).toContain("Codex 앱에서 로그인");
});

test("an incompatible configuration is not a login instruction", () => {
  expect(backendHint("codex_config_incompatible")).toContain("격리 설정");
});

test("a Codex that is too old names its version and what to do", () => {
  expect(backendHint("codex_too_old:0.144.0")).toBe("Codex 0.145.0 이상이 필요합니다. 지금은 0.144.0입니다. Codex를 업데이트해 주세요.");
  expect(delegationWord("codex_too_old:0.144.0")).toBe(delegationWord("codex_unavailable"));
});

test("other reasons have no hint", () => {
  for (const reason of ["quota", "codex_unavailable", undefined, null]) expect(backendHint(reason)).toBeUndefined();
});
