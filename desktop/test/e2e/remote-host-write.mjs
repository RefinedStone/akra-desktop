// 화면 시험 (plan 37 A2): 원격 호스트 하나에 제한된 쓰기를 허용한다. 실제 ChatGPT, 클라우드, 모델 턴은 쓰지 않는다.
// 가짜 Gateway 의 원격 호스트가 shim host 를 대신한다. 설정은 기본이 꺼짐이고 Dots 와 따로 켠다. 켜면 그 호스트의
// 보기에 출처 배너, 입력창, 새 대화가 있고 thread/start, turn/start, turn/interrupt 가 원격 호스트로 간다. steer 는
// 보내지 않는다. Dots 클라우드 호스트는 그대로 읽기 전용이다. 창은 숨긴 채로 돌린다.
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);

const POC_HOST = "chatgpt-poc";
const SECOND_HOST = "chatgpt-poc-second";
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING, fake.THREAD_START_RECORDING], {
  hosts: ["cloud", POC_HOST, SECOND_HOST],
  dots: [],
  chats: [],
});
// 설정을 사용자의 실제 앱 데이터 폴더와 `~/.akra` 에 쓰지 않는다.
const userData = mkdtempSync(join(tmpdir(), "akra-e2e-remote-write-"));
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData, AKRA_HOME: userData };
delete env.ELECTRON_RUN_AS_NODE;

const failures = [];
const check = (name, ok) => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}`);
  if (!ok) failures.push(name);
};
const sentToLocal = (method) => gateway.receivedMethods.includes(method);
const sentToRemote = (method) => gateway.remoteReceivedMethods.includes(method);

const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  const page = await app.firstWindow();
  page.on("dialog", (dialog) => void dialog.accept());
  const pocSection = page.locator(`[data-testid="remote-host"][data-host="${POC_HOST}"]`);

  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().waitFor({ timeout: 15_000 });
  check("no remote section is shown by default", (await page.getByTestId("remote-host").count()) === 0);
  check("no remote connection is opened while it is off", gateway.remoteReceivedMethods.length === 0);

  // 설정에는 PoC 호스트의 쓰기 허용만 있다. Dots 클라우드 호스트는 고를 수 없다.
  await page.getByTestId("settings-open").click();
  const pocSwitch = page.getByTestId(`settings-remote-write-${POC_HOST}`);
  await pocSwitch.waitFor({ timeout: 10_000 });
  check("the write switch is off by default", !(await pocSwitch.isChecked()));
  check("the Dots cloud host has no write switch", (await page.getByTestId("settings-remote-write-cloud").count()) === 0);
  await pocSwitch.check();
  await page.getByTestId("settings").getByTitle("닫기").click();

  // Dots 를 켜지 않아도 쓰기를 허용한 호스트만 보인다. 클라우드 호스트와 Dots 구역은 보이지 않는다.
  await pocSection.getByTestId("remote-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 15_000 });
  check("only the allowed host is shown while Dots is off", (await page.getByTestId("remote-host").count()) === 1 && (await page.getByTestId("dots-section").count()) === 0);
  check("the allowed host is marked as limited writes", (await pocSection.innerText()).includes("제한된 쓰기"));

  // 기존 대화를 열면 thread/resume 으로 구독하고 출처 배너와 입력창이 보인다.
  await pocSection.getByTestId("remote-thread-entry").first().click();
  await page.getByTestId("remote-source").waitFor({ timeout: 10_000 });
  const source = await page.getByTestId("remote-source").innerText();
  check("the banner names the host and says Akra approval and sandbox do not apply", source.includes(POC_HOST) && source.includes("sandbox 없이") && source.includes("승인 요청에는 답하지 않습니다"));
  check("the remote thread is subscribed over the remote connection", sentToRemote("thread/resume") && !sentToRemote("thread/read"));
  await page.getByTestId("composer-input").waitFor({ timeout: 10_000 });
  check("there is no fork or compaction control in the remote view", (await page.getByTestId("thread-fork").count()) === 0 && (await page.getByTestId("thread-compaction").count()) === 0);

  // The same recording gives both writable hosts the same thread IDs.
  const composer = page.getByTestId("composer-input");
  await composer.fill("private draft A");
  const initialized = gateway.remoteReceivedMethods.filter(method => method === "initialize").length;
  await page.getByTestId("settings-open").click();
  await page.getByTestId("settings-remote-write-" + SECOND_HOST).check();
  await page.getByTestId("settings").getByTitle("닫기").click();
  const secondSection = page.locator('[data-testid="remote-host"][data-host="' + SECOND_HOST + '"]');
  await secondSection.getByTestId("remote-thread-entry").first().waitFor({ timeout: 15_000 });
  check("enabling another host does not reconnect the existing writable host",
    gateway.remoteReceivedMethods.filter(method => method === "initialize").length === initialized + 1);
  check("host A retains its unsent draft after enabling B", await composer.inputValue() === "private draft A");
  await secondSection.getByTestId("remote-thread-entry").first().click();
  await page.getByTestId("remote-source").filter({ hasText: SECOND_HOST }).waitFor({ timeout: 10_000 });
  await page.waitForFunction(() => !document.querySelector('[data-testid="composer-input"]')?.disabled);
  check("same thread ID on B does not display A's draft", await composer.inputValue() === "");
  await composer.fill("private draft B");
  await pocSection.getByTestId("remote-thread-entry").first().click();
  await page.getByTestId("remote-source").filter({ hasText: POC_HOST }).waitFor({ timeout: 10_000 });
  check("A and B drafts are isolated on navigation", await composer.inputValue() === "private draft A");
  // 보낸 글은 원격 호스트로 간다. 가짜 호스트가 알린 턴과 항목이 보통 대화처럼 그려진다.
  await page.getByTestId("composer-input").fill("hello from Akra");
  await page.getByTestId("composer-send").click();
  await page.getByTestId("composer-interrupt").waitFor({ timeout: 15_000 });
  check("turn/start goes to the remote host only", sentToRemote("turn/start") && !sentToLocal("turn/start"));
  check("the turn of the remote host is drawn", (await page.getByTestId("turn").count()) >= 1);

  // 진행 중인 턴에는 steer 를 보내지 않는다. 중단은 보낸다.
  await page.getByTestId("composer-input").fill("steer attempt");
  check("the send button is off while the turn runs", await page.getByTestId("composer-send").isDisabled());
  await page.getByTestId("composer-interrupt").click();
  await page.getByTestId("composer-interrupt").waitFor({ state: "detached", timeout: 15_000 });
  check("turn/interrupt goes to the remote host", sentToRemote("turn/interrupt") && !sentToLocal("turn/interrupt"));
  check("turn/steer is never sent", !sentToRemote("turn/steer") && !sentToLocal("turn/steer"));
  if (process.env.AKRA_QA_SCREENSHOT) await page.screenshot({ path: process.env.AKRA_QA_SCREENSHOT, animations: "disabled" });

  // 새 대화는 로컬 폴더 없이 원격 호스트에 만든다.
  await pocSection.getByTestId("remote-new-thread").click();
  await page.waitForFunction(() => document.querySelector('[data-testid="remote-source"]') !== null, null, { timeout: 10_000 });
  await page.waitForTimeout(500);
  check("thread/start goes to the remote host only", sentToRemote("thread/start") && !sentToLocal("thread/start"));
  check("the new remote thread has a composer", (await page.getByTestId("composer-input").count()) === 1);

  // Dots 를 켜면 클라우드 호스트도 보인다. 클라우드 대화는 읽기 전용이고 입력창이 없다.
  await page.getByRole("button", { name: "검색과 명령" }).click();
  await page.getByTestId("palette").getByText("Dots 켜기 / 끄기").click();
  const cloudSection = page.locator('[data-testid="remote-host"][data-host="cloud"]');
  await cloudSection.getByTestId("remote-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 15_000 });
  check("the Dots cloud host stays read-only", (await cloudSection.innerText()).includes("읽기 전용") && (await cloudSection.getByTestId("remote-new-thread").count()) === 0);
  await cloudSection.getByTestId("remote-thread-entry").first().click();
  await page.getByTestId("remote-banner").filter({ hasText: "읽기 전용" }).waitFor({ timeout: 10_000 });
  check("the cloud conversation has no composer", (await page.getByTestId("composer-input").count()) === 0 && (await page.getByTestId("remote-source").count()) === 0);

  // 쓰기 허용을 끄면 Dots 가 켜져 있어도 그 호스트는 읽기 전용으로 돌아간다.
  await page.getByTestId("settings-open").click();
  await page.getByTestId(`settings-remote-write-${POC_HOST}`).uncheck();
  await page.getByTestId("settings").getByTitle("닫기").click();
  await pocSection.getByTestId("remote-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 15_000 });
  check("turning it off makes the host read-only again", (await pocSection.innerText()).includes("읽기 전용") && (await pocSection.getByTestId("remote-new-thread").count()) === 0);
} catch (error) {
  check(`flow finished without error (${String(error).split("\n")[0]})`, false);
} finally {
  // 창을 닫으면 앱이 끝난다. app.close() 는 쓰지 않는다 (P2 기록 참고).
  const exited = new Promise((resolve) => app.process().once("exit", resolve));
  for (const window of app.windows()) await window.close();
  await Promise.race([exited, new Promise((resolve) => setTimeout(resolve, 10_000))]);
  await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
}
process.exit(failures.length === 0 ? 0 : 1);
