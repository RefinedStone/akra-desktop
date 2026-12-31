// 실제 Gateway 의 화면 시험(`akra-context-gateway.mjs`)이 사용자의 홈을 열지 않는지 본다. 그 시험은 손으로 돌리므로 이 검사만 여기서 돈다.
import assert from "node:assert/strict";
import { mkdirSync, rmSync, symlinkSync } from "node:fs";
import { homedir, userInfo } from "node:os";
import { join, parse } from "node:path";
import { test } from "node:test";

import { assertThrowaway, throwawayRoot } from "../e2e/fixtures/contextWorld.mjs";

test("the world opens only folders below its throwaway root, never the user's home", (t) => {
  const root = throwawayRoot(), { HOME, USERPROFILE } = process.env;
  t.after(() => {
    for (const [name, value] of Object.entries({ HOME, USERPROFILE })) if (value === undefined) delete process.env[name]; else process.env[name] = value;
    rmSync(root, { recursive: true, force: true });
  });
  const folder = (...names) => { mkdirSync(join(root, ...names), { recursive: true }); return join(root, ...names); };
  const refused = (path, under = root) => assert.throws(() => assertThrowaway("AKRA_HOME", path, under), /AKRA_HOME must be a throwaway folder/);

  assertThrowaway("AKRA_HOME", folder("akra"), root);
  refused(root);
  refused(import.meta.dirname);
  // 셸이 `HOME` 을 바꾸었어도 진짜 홈은 거절한다. `root` 가 넓어도 그렇다.
  const real = userInfo().homedir;
  process.env.HOME = process.env.USERPROFILE = folder("user");
  assert.equal(homedir(), join(root, "user"));
  refused(real, parse(real).root);

  refused(folder("user"));
  refused(folder("user", "akra"));
  symlinkSync(folder("user", "akra"), join(root, "link"), "junction");
  refused(join(root, "link"));
  // 대소문자를 구분하지 않는 디스크에서는 같은 폴더이다. 구분하는 디스크의 다른 폴더도 거절한다.
  refused(folder("USER", "AKRA"));
  assertThrowaway("AKRA_HOME", folder("user-2"), root);
});
