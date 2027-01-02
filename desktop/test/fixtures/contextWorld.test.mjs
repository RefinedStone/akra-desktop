// 실제 Gateway 의 화면 시험(`akra-context-gateway.mjs`)이 사용자의 홈을 열지 않는지 본다. 그 시험은 손으로 돌리므로 이 검사만 여기서 돈다.
import assert from "node:assert/strict";
import { mkdirSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { once } from "node:events";
import { createServer } from "node:http";
import { connect } from "node:net";
import { homedir, userInfo } from "node:os";
import { basename, join, parse } from "node:path";
import { test } from "node:test";

import WebSocket, { WebSocketServer } from "ws";

import { assertPrivate, assertThrowaway, privateBase, relay, throwawayRoot } from "../e2e/fixtures/contextWorld.mjs";

// 아래의 두 검사는 프로그램을 띄우지 않으므로 어느 폴더에서나 돈다.
const BASE = process.platform === "win32" ? process.env.ProgramData : "/tmp";

test("the world opens only folders below its throwaway root, never the user's home", (t) => {
  const root = throwawayRoot(BASE), { HOME, USERPROFILE } = process.env;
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

test("the request that opens the user's own extensions never reaches the Gateway", async (t) => {
  const root = throwawayRoot(BASE), at = (name) => process.platform === "win32" ? `\\\\.\\pipe\\${basename(root)}-${name}` : join(root, name);
  const gateway = createServer().listen(at("gateway")), reached = [];
  new WebSocketServer({ server: gateway }).on("connection", (from) => from.on("message", (data) => {
    const { id, method } = JSON.parse(data);
    reached.push(method);
    from.send(JSON.stringify({ id, result: method }));
  }));
  const between = relay(at("app"), at("gateway"));
  t.after(() => { between.close(); gateway.close(); gateway.closeAllConnections(); rmSync(root, { recursive: true, force: true }); });
  const app = new WebSocket("ws://localhost/", { createConnection: () => connect(at("app")) });
  await once(app, "open");
  const ask = async (id, method) => { app.send(JSON.stringify({ id, method })); return JSON.parse((await once(app, "message"))[0]); };

  assert.equal((await ask(1, "akra/kernel/extensions/attach")).error.code, -32601);
  assert.deepEqual(await ask(2, "akra/project/status"), { id: 2, result: "akra/project/status" });
  assert.deepEqual(reached, ["akra/project/status"]);
  assert.equal(between.withheld(), 1);

  between.disconnect();
  await once(app, "close");
});

test("closing the relay also releases connections that have not upgraded", { timeout: 5000 }, async (t) => {
  const root = throwawayRoot(BASE);
  const app = process.platform === "win32" ? `\\\\.\\pipe\\${basename(root)}-opening` : join(root, "opening");
  const between = relay(app, join(root, "unused"));
  const pending = connect(app);
  t.after(() => {
    pending.destroy();
    between.close();
    rmSync(root, { recursive: true, force: true });
  });
  // 응답을 받아야 서버가 연결을 열었음을 안다. 본문이 오기 전에는 연결이 살아 있다.
  pending.write("POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 8\r\nExpect: 100-continue\r\n\r\n");
  const [response] = await once(pending, "data");
  assert.match(response.toString(), /100 Continue/);
  const closed = once(pending, "close");
  between.close();
  await closed;
});

test("the world is only below folders that the Gateway trusts", { skip: process.platform === "win32" }, () => {
  assertPrivate("/usr");
  assert.throws(() => assertPrivate(realpathSync.native("/tmp")), /others can write to .*tmp/);
  if (process.platform === "darwin") return assertPrivate(privateBase());
  assert.throws(() => privateBase({}), /Set XDG_RUNTIME_DIR/);
  assert.throws(() => privateBase({ XDG_RUNTIME_DIR: "/tmp" }), /others can write/);
  // 링크로 주어도 검사한 진짜 폴더를 쓴다.
  assert.equal(privateBase({ XDG_RUNTIME_DIR: "/proc/self/root/usr" }), "/usr");
});
