// 화면 시험: 처음 쓰는 사람이 무엇이 막혔는지 보고, 로그인하고, 폴더를 고르면 목록이 없어진다 (plan 57).
// 실제 로그인 화면을 열지 않고 턴을 보내지 않는다 (가짜 Gateway).
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-first-run-"));
let codexMissing = true;
let account = null;
let logins = 0;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  codexUnavailable: () => codexMissing,
  appServer(method, params) {
    if (method === "thread/list") return { result: { data: [], nextCursor: null, backwardsCursor: null } };
    if (method === "account/read") return { result: { account, userId: null, requiresOpenaiAuth: true } };
    if (method === "account/login/start") {
      assert.deepEqual(params, { type: "chatgpt" });
      logins += 1;
      return { result: { type: "chatgpt", loginId: `login-${logins}`, authUrl: `https://auth.openai.com/oauth/authorize?state=${logins}` } };
    }
  },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;

let app;
const shot = async (name) => {
  if (process.env.SHOT) for (let count = 0; count < 3; count += 1) {
    await new Promise((resolve) => setTimeout(resolve, 150));
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    writeFileSync(`${process.env.SHOT}-${name}.png`, Buffer.from(png, "base64"));
  }
};
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  await app.evaluate(({ dialog, shell }, folder) => {
    globalThis.opened = [];
    shell.openExternal = async (url) => { globalThis.opened.push(url); };
    dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [folder] });
  }, userData);
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  const row = (id) => page.getByTestId(`start-${id}`);

  await row("codex").getByText("npm install -g @openai/codex").waitFor();
  assert.equal(await row("gateway").getAttribute("data-state"), "ok", "the Gateway answered");
  assert.equal(await row("login").getAttribute("data-state"), "wait", "nothing is known about the login yet");
  assert.equal(await page.getByText("initialize").count(), 0, "a dropped request is not shown by its internal name");
  await shot("codex");
  await page.waitForTimeout(1_500);
  assert.equal(await row("codex").getAttribute("data-state"), "blocked", "the reason stays while it reconnects");
  console.log("PASS a missing Codex is named with the command to install it");

  codexMissing = false;
  const login = page.getByTestId("start-login-action");
  await login.filter({ hasText: "로그인" }).waitFor();
  assert.equal(await row("codex").getAttribute("data-state"), "ok");
  assert.deepEqual(await app.evaluate(() => globalThis.opened), [], "nothing opens before the person asks");
  await shot("login");
  await login.click();
  await login.filter({ hasText: "브라우저 다시 열기" }).click();
  let opened = [];
  for (let attempt = 0; attempt < 100 && opened.length < 2; attempt += 1) {
    opened = await app.evaluate(() => globalThis.opened);
    if (opened.length < 2) await page.waitForTimeout(50);
  }
  assert.deepEqual(opened, [1, 2].map((state) => `https://auth.openai.com/oauth/authorize?state=${state}`));
  gateway.sendAppServerNotification("account/login/completed", { loginId: "login-1", success: false, error: "Login cancelled", onboardingEntrypoint: null });
  await page.waitForTimeout(200);
  assert.equal(await page.getByText("Login cancelled").count(), 0, "the replaced login does not look like a failure of the new one");
  gateway.sendAppServerNotification("account/login/completed", { loginId: "login-2", success: false, error: "denied", onboardingEntrypoint: null });
  await row("login").getByText("로그인하지 못했습니다: denied").waitFor();
  await login.filter({ hasText: "다시 시도" }).click();
  await login.filter({ hasText: "브라우저 다시 열기" }).waitFor();
  account = { type: "chatgpt", email: "person@example.com", planType: "plus", workspaceName: null };
  gateway.sendAppServerNotification("account/login/completed", { loginId: "login-3", success: true, error: null, onboardingEntrypoint: null });
  await row("login").getByText("ChatGPT 계정").waitFor();
  assert.equal(await page.getByText("person@example.com").count(), 0);
  console.log("PASS the person logs in through the browser and sees the result");

  // 아직 맡긴 일이 없으면 현황판은 커널이 아니라 무엇이 모이는지 말한다.
  await page.getByRole("button", { name: "현황판", exact: true }).click();
  const fleet = page.getByTestId("fleet");
  await fleet.getByText("아직 맡긴 일이 없습니다").waitFor();
  assert.equal(await fleet.getByText(/커널|저장소/).count(), 0);
  await shot("fleet");
  await fleet.getByRole("button", { name: "새 스레드" }).click();
  await page.getByTestId("start-checks").waitFor();
  console.log("PASS the empty board says what it is for");

  await page.getByTestId("start-folder-action").click();
  await page.getByTestId("start-checks").waitFor({ state: "detached" });
  assert.equal(await page.getByTestId("composer-input").isEnabled(), true);
  assert.deepEqual(gateway.receivedMethods.filter((method) => method.startsWith("turn/")), []);
  console.log("PASS the list leaves when everything is ready");
} finally {
  await app?.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
