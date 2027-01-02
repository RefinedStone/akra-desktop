// A profile, not a window or a session, owns the personal view of a demand revision.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import electronPath from "electron";
import { _electron } from "playwright-core";
import { startFakeGateway, uniqueTestEndpoint, APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING } from "../fake-gateway/fakeGateway.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const profile = await mkdtemp(join(tmpdir(), "akra-attention-profile-"));
const endpoint = uniqueTestEndpoint();
const item = {id:"task:t:r1", revision:"r1", subject:{kind:"task", id:"t"}, cause:"task_proposed", summary:"Profile demand", next:[{step:"ask_user"}]};
let available = true;
const kernel = {kernel:"profile-repo", queries:{}, onRequest(method, params) {
  if (method === "akra/kernel/query" && params.query.type === "attention") return available
    ? {result:{type:"attention", items:[item]}} : {error:{code:-32013, message:"synthetic disconnection"}};
}};
const gateway = await startFakeGateway(endpoint, [APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING], {kernel});
const env = {...process.env, AKRA_GATEWAY_ENDPOINT:endpoint, AKRA_DESKTOP_USER_DATA:profile, AKRA_DESKTOP_HIDDEN:"1"};
delete env.ELECTRON_RUN_AS_NODE;
const launch = () => _electron.launch({executablePath:electronPath, args:[desktop], env, timeout:30_000});
async function fleet(page) {
  page.setDefaultTimeout(20_000);
  await page.getByTestId("connection-phase").filter({hasText:"연결됨"}).waitFor();
  await page.getByTestId("thread-entry").first().click();
  await page.getByRole("button",{name:/현황판/}).click();
  return page;
}
/** 고정한 일은 줄에 "고정" 이 보이고, 미룬 일은 "미룬 일" 에 접힌다. 어느 쪽이든 한 번만 있다. */
async function choices(view, marked) {
  const row = view.getByTestId("fleet-row").filter({hasText:"Profile demand"});
  const later = view.getByTestId("fleet-later");
  if (marked) {
    await later.getByText("미룬 일 1").waitFor();
    if (!await row.isVisible()) await later.locator("summary").click();
    await row.getByText(/^고정 · /).waitFor();
  } else {
    await row.waitFor();
    await later.waitFor({state:"detached"});
    assert.equal(await row.getByText(/^고정 · /).count(), 0);
  }
  assert.equal(await row.count(), 1);
  // 배지는 "할 일 N개" 와 같다: 미룬 일은 세지 않는다.
  assert.equal(await view.getByTestId("fleet-badge").count(), marked ? 0 : 1);
}
async function choose(view, name) {
  // 다른 곳에 고른 글이 있어도 줄의 메뉴를 연다.
  await view.evaluate(() => getSelection().selectAllChildren(document.querySelector(".sidebar h1, .sidebar h2, .sidebar-nav")));
  await view.getByTestId("fleet-row").first().click({ button: "right", position: { x: 40, y: 10 } });
  await view.getByRole("button", {name, exact:true}).click();
}
let app;
try {
  app = await launch();
  const first = await fleet(await app.firstWindow());
  const opening = app.waitForEvent("window");
  await app.evaluate(({ Menu }) => Menu.getApplicationMenu().getMenuItemById("new-window").click());
  const second = await fleet(await opening);
  await choices(second, false);
  await choose(second, "맨 위에 고정");
  await first.getByText(/^고정 · /).waitFor();
  await choose(first, "1시간 미루기");
  await choices(first, true);
  await choices(second, true);
  await app.close();
  app = await launch();
  const restarted = await fleet(await app.firstWindow());
  await choices(restarted, true);
  available = false;
  gateway.sendKernelEvent({type:"resync"});
  await restarted.getByTestId("fleet-current").waitFor();
  available = true;
  gateway.sendKernelEvent({type:"resync"});
  await choices(restarted, true);
  item.id = "task:t:r2"; item.revision = "r2";
  gateway.sendKernelEvent({type:"resync"});
  await choices(restarted, false);
  assert.equal(gateway.receivedMethods.includes("akra/kernel/command"), false);
  console.log("PASS separate windows, process restart, outage/recovery, new revision, no execution commands");
} finally {
  await app?.close();
  await gateway.close();
  await rm(profile,{recursive:true,force:true,maxRetries:5});
}
