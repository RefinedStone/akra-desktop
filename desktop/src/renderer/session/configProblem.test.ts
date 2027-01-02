import { expect, it } from "vitest";

import { configProblem } from "./configProblem";

it("reads the file, the line and the reason, and takes no other error for a broken file", () => {
  expect(configProblem("failed to reload config: C:\\Users\\me\\.codex\\config.toml:3:19: unknown variant `nevr`, expected one of `never`"))
    .toEqual({ path: "C:\\Users\\me\\.codex\\config.toml", line: 3, detail: "unknown variant `nevr`, expected one of `never`" });
  expect(configProblem("failed to reload config: /home/me/.codex/config.toml:1:11: invalid basic string\nexpected `\"`\n"))
    .toEqual({ path: "/home/me/.codex/config.toml", line: 1, detail: "invalid basic string\nexpected `\"`" });
  for (const other of ["Method not found", "internal error", "failed to reload config: access denied", ""]) expect(configProblem(other)).toBeUndefined();
});
