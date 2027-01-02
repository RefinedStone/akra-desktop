import { chosenTask } from "./fixtures/taskEditor.mjs";
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import electronPath from "electron";
import { _electron } from "playwright-core";
import { startFakeGateway, uniqueTestEndpoint, APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING } from "../fake-gateway/fakeGateway.ts";

const root = await mkdtemp(join(tmpdir(), "akra-fleet-"));
const [a,b] = await Promise.all(["first", "second"].map(async name => {
  const path = join(root, name);
  await promisify(execFile)("git", ["init","-q",path], {windowsHide:true,env:{...process.env,GIT_MASTER:"1"}});
  return path;
}));
const records = (await readFile(APPROVAL_THREAD_LIST_RECORDING,"utf8")).trim().split("\n").map(line => JSON.parse(line));
const reply = JSON.parse(records.at(-1).text);
const thread = reply.result.data[0];
// 셋째 폴더에는 커널이 있었던 적이 없다. 모르는 저장소로 세지 않는다.
const never = join(root,"never");
reply.result.data = [{...thread,cwd:a},{...thread,cwd:b,id:"other-thread"},{...thread,cwd:never,id:"never-thread"}];
records.at(-1).text = JSON.stringify(reply);
const listing = join(root,"listing.jsonl");
await writeFile(listing,records.map(record => JSON.stringify(record)).join("\n")+"\n");
const item = path => ({id:"task:shared:r1", revision:"r1", subject:{kind:"task",id:"shared"},cause:"task_proposed",
  summary:path === a ? "First repository demand" : "Second repository demand", next:[{step:"ask_user"}]});
const key = path => path === a ? "kernel-A" : "kernel-B";
let active, failed = false, changed = false, bDone = false, aSilent = false;
const attaches = [];
const endpoint = uniqueTestEndpoint();
const gateway = await startFakeGateway(endpoint,[listing,INTERRUPTED_TURN_RECORDING],{kernel:{kernel:"fleet",queries:{},onRequest(method,params) {
  if (method === "akra/kernel/attach") {
    active = params.workspace; attaches.push(active);
    return {result:{protocol_version:1,client_id:"1",kernel:key(active)}};
  }
  if (method === "akra/kernel/fleet_attention") {
    if (params.workspace === never) return {result:{kernel:null,items:[]}};
    assert([a,b].includes(params.workspace));
    return (failed && params.workspace === b) || (aSilent && params.workspace === a) ? {error:{code:-32013,message:"unavailable"}} :
      {result:{kernel:key(params.workspace),items:bDone && params.workspace === b ? [] : [item(params.workspace)]}};
  }
  if (params.query?.type === "attention") return {result:{type:"attention",items:[{...item(active),...(changed && active === a ? {summary:"Changed in the attached repository"} : {})}]}};
  if (params.query?.type === "list_tasks") return {result:{type:"list_tasks",available:true,planning_revision:1,tasks:[
    {task_id:"shared",fields:{title:item(active).summary,status:"proposed",acceptance:[]},updated_at:"now"}]}};
}}});
const desktop = join(dirname(fileURLToPath(import.meta.url)), "..","..");
const env = {...process.env,AKRA_GATEWAY_ENDPOINT:endpoint,AKRA_DESKTOP_HIDDEN:"1",AKRA_DESKTOP_USER_DATA:join(root,"profile")};
delete env.ELECTRON_RUN_AS_NODE;
const app = await _electron.launch({executablePath:electronPath,args:[desktop],env,timeout:30_000});
try {
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  await page.getByTestId("thread-entry").first().waitFor();
  await page.getByTestId("thread-entry").first().click();
  await page.waitForFunction(() => document.querySelector('[data-testid="kernel-identity"], [data-testid="composer-input"]'));
  // 현황판을 열지 않아도 배지가 모든 저장소의 할 일을 센다.
  const badge = page.getByTestId("fleet-badge");
  await badge.filter({hasText:/^2$/}).waitFor();
  // 대화가 아닌 할 일만 있으면 다음 할 일 단축키가 현황판을 연다.
  const nextDemand = () => page.keyboard.press(process.platform === "darwin" ? "Meta+y" : "Control+y");
  await nextDemand();
  const row = path => page.getByTestId("fleet-row").and(page.locator(`[data-workspace="${path.replaceAll("\\","\\\\")}"]`));
  const selected = row(a), other = row(b);
  const total = page.getByTestId("fleet-total");
  const unknown = page.getByTestId("fleet-unknown");
  const pin = async target => { await target.getByTestId("fleet-menu").click(); await page.getByRole("button",{name:"맨 위에 고정"}).click(); };
  await selected.getByText(item(a).summary).waitFor();
  // 누르지 않아도 다른 저장소의 할 일이 함께 보인다.
  await other.getByText(item(b).summary).waitFor();
  await total.getByText("할 일 2개").waitFor();
  await total.getByText("저장소 2개를 확인했습니다",{exact:false}).waitFor();
  assert.equal(await unknown.count(),0);
  await pin(other);
  await other.getByText(/^고정 · /).waitFor();
  assert.equal(await selected.getByText(/^고정 · /).count(),0,"a preference belongs to one kernel");
  // 마우스가 목록 위에 있는 동안에는 줄의 차례가 바뀌지 않는다.
  await page.mouse.move(0, 0);
  await page.getByTestId("fleet-row").first().and(other).waitFor();
  const chips = page.getByRole("group",{name:"저장소로 거르기"}).getByRole("button");
  assert.deepEqual(await chips.allTextContents(),["전체 2","first 1","second 1"],"the filters keep their places when the work changes its order");
  await chips.filter({hasText:/^first 1/}).click();
  assert.equal(await other.count(),0);
  // 거른 동안 다른 저장소의 할 일이 끝나도 거르기를 풀 수 있다.
  bDone = true;
  await page.getByRole("button",{name:"새로 고침",exact:true}).click();
  const all = page.getByRole("button",{name:/^전체/});
  await page.getByRole("button",{name:"전체 1"}).waitFor({timeout:5000});
  assert.equal(await all.getAttribute("aria-pressed"),"false");
  await all.click();
  await all.waitFor({state:"detached"});
  bDone = false;
  await page.getByRole("button",{name:"새로 고침",exact:true}).click();
  await page.getByRole("button",{name:"전체 2"}).waitFor();
  failed = changed = true;
  await page.getByRole("button",{name:"새로 고침",exact:true}).click();
  await unknown.getByText("second 의 할 일은 모릅니다. 연결하면 읽습니다.").waitFor();
  await total.getByText("할 일 1개").waitFor();
  await badge.filter({hasText:/^1$/}).waitFor();
  assert.equal(await other.count(),0,"an unanswered repository is unknown, not an old list");
  // 이미 현황판에 있어도 읽지 못한 저장소가 있으면 다른 할 일이 없다고 말하지 않는다.
  await nextDemand();
  await page.getByText("할 일을 모두 읽지 못했습니다. 현황판에서 확인하세요.").waitFor();
  await selected.getByText("Changed in the attached repository").waitFor({timeout:5000});
  assert.deepEqual(attaches,[a],"background reads never attach another kernel");
  failed = changed = false;
  await page.getByRole("button",{name:"새로 고침",exact:true}).click();
  await total.getByText("할 일 2개").waitFor();
  await nextDemand();
  await page.getByText("다른 할 일이나 새 답이 없습니다.").waitFor();
  // 저장소를 옮기는 동안 떠난 저장소는 다시 읽히지 않는다. 마지막으로 확인한 목록이 남아야 한다.
  aSilent = true;
  await other.getByRole("button",{name:"작업 열기"}).click();
  await chosenTask(page, "shared").waitFor();
  assert.equal(await page.getByTestId("task-editor").locator("input").evaluateAll(nodes=>nodes.some(n=>n.value === "Second repository demand")),true);
  assert.deepEqual(attaches,[a,b]);
  await page.getByRole("button",{name:"작업 편집 닫기"}).click();
  await selected.getByText(item(a).summary).waitFor({timeout:5000});
  assert.equal(await badge.innerText(),"2");
  await other.getByText(/^고정 · /).waitFor();
  assert.equal(await selected.getByText(/^고정 · /).count(),0);
  assert.equal(gateway.receivedMethods.some(method=>["akra/kernel/command","turn/start","turn/steer"].includes(method)),false);
  console.log("PASS same item/subject/revision in two disposable repos: independent counts and preferences; partial failure, recovery and correct scoped task navigation");
} catch (error) {
  console.error("Synthetic fleet:", await app.windows()[0]?.locator("body").innerText({timeout:3000}));
  throw error;
} finally {
  await app.close();
  await gateway.close();
  await rm(root,{recursive:true,force:true,maxRetries:5});
}
