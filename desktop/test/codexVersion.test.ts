import { expect, test } from "vitest";

import { tooOldCodex } from "../src/renderer/session/codexVersion";

test("only a known version before the minimum is too old, as in codex_thread.rs", () => {
  for (const old of ["0.144.0", "0.99.12", "0.145.0-alpha.3"]) expect(tooOldCodex(`codex-cli ${old}`)).toBe(old);
  for (const told of ["codex-cli 0.145.0", "codex-cli 0.146.0-alpha.1", "codex-cli 1.0.0", "codex-cli 0.0.0", "codex-cli next", null]) {
    expect(tooOldCodex(told), String(told)).toBeNull();
  }
});
