// Actual Electron renderer, an isolated local profile, and a synthetic kernel.
import { chosenTask } from "./fixtures/taskEditor.mjs";
import assert from "node:assert/strict";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import electronPath from "electron";
import { _electron } from "playwright-core";
import { startFakeGateway, uniqueTestEndpoint, APPROVAL_THREAD_LIST_RECORDING, APPROVAL_TURN_RECORDING } from "../fake-gateway/fakeGateway.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const userData = await mkdtemp(join(tmpdir(), "akra-attention-"));
const endpoint = uniqueTestEndpoint();
const task = { task_id: "task-17", fields: { title: "Investigate frozen source", status: "proposed", acceptance: [] }, updated_at: "now" };
const item = { id: "task:task-17:r1", revision: "r1", subject: {kind: "task", id: task.task_id},
  cause: "task_proposed", summary: "Kernel-supplied reason", next: [{step: "query", name: "planning"}, {step: "ask_user"}] };
let answer = {result: {type: "attention", items: [item]}};
const secondRepo = "/work/attention-other";
const issue = {provider:"github", server_id:"github.com", repository_id:"repo", issue_id:"issue-1", project_scope:{workspace_dir:"/work/example-app"}};
let attached;
const kernel = {kernel: "attention-repository", queries: {}, onRequest(method, params) {
  if (method === "akra/kernel/attach") {
    attached = params.workspace;
    return {result:{client_id:"1", protocol_version:1, kernel: attached === secondRepo ? "second-kernel" : kernel.kernel}};
  }
  if (method !== "akra/kernel/query") return;
  if (params.query.type === "attention") return attached === secondRepo ? {result:{type:"attention",items:[{...item,summary:"Second repository demand"}]}} : answer;
  if (params.query.type === "list_tasks") return {result: {type:"list_tasks", available:true, planning_revision: 3, tasks:[task]}};
}};
const listing = join(userData, "two-repo-list.jsonl");
const lines = (await readFile(APPROVAL_THREAD_LIST_RECORDING, "utf8")).trim().split("\n").map(line => JSON.parse(line));
const listReply = lines.at(-1);
const envelope = JSON.parse(listReply.text);
const firstThread = envelope.result.data[0];
const completedThread = {...firstThread, id:"other-thread", name:"New answer", cwd:secondRepo, updatedAt:3, status:{type:"idle"}};
const runningThread = {...completedThread, id:"running-thread", name:"Running fixture", updatedAt:4};
const failedThread = {...completedThread, id:"failed-thread", name:"Failure fixture", cwd:firstThread.cwd, updatedAt:2};
const failedTurn = {id:"failure-turn-42", status:"failed", error:{message:"Synthetic provider failure", codexErrorInfo:null, additionalDetails:null},
  items:[{type:"agentMessage", id:"answer-first", text:"First answer", phase:null},
    {type:"agentMessage", id:"answer-last", text:"Exact last answer", phase:null}]};
envelope.result.data.push(completedThread, runningThread, failedThread);
listReply.text = JSON.stringify(envelope);
await writeFile(listing, lines.map(line => JSON.stringify(line)).join("\n") + "\n");
let pendingFailureRead;
let observeFailureRead;
let failureReads = 0;
const gateway = await startFakeGateway(endpoint, [listing, APPROVAL_TURN_RECORDING], {kernel,
  appServer(method, params) {
    if (params.threadId !== failedThread.id) return;
    if (method === "thread/read" || method === "thread/resume") return {result:{thread:{...failedThread,turns:[]}}};
    if (method === "thread/turns/list") {
      failureReads++;
      observeFailureRead?.();
      return {result:{data:[failedTurn],nextCursor:null,backwardsCursor:null}, replyAfter:pendingFailureRead};
    }
  },
});
const env = {...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData};
delete env.ELECTRON_RUN_AS_NODE;
const app = await _electron.launch({executablePath: electronPath, args:[desktop], env, timeout:30_000});
try {
  const page = await app.firstWindow();
  page.setDefaultTimeout(20_000);
  await page.getByTestId("connection-phase").filter({hasText:"연결됨"}).waitFor();
  await page.evaluate(id => localStorage.setItem("akra.drafts", JSON.stringify({[id]:"Keep this draft  "})), failedThread.id);
  await page.reload();
  await page.getByTestId("connection-phase").filter({hasText:"연결됨"}).waitFor();
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("approval").waitFor();
  const sidebarModes = page.getByRole("group", {name:"목록 묶기"});
  await sidebarModes.getByRole("button", {name:"상태",exact:true}).click();
  const mine = page.locator('[data-attention-group="mine"]');
  const approvalThread = mine.getByTestId("thread-entry").filter({hasText:firstThread.name});
  await approvalThread.getByTestId("thread-reason").filter({hasText:"승인 필요"}).waitFor();
  assert.equal(await page.locator('[data-attention-group="read"]').count(), 0);
  const active = {type:"active", activeFlags:[]};
  for (const threadId of [completedThread.id,runningThread.id]) gateway.sendAppServerNotification("thread/status/changed",{threadId,status:active});
  gateway.sendAppServerNotification("thread/status/changed",{threadId:completedThread.id,status:{type:"idle"}});
  // 포인터가 목록 위에 있는 동안은 줄이 다른 묶음으로 옮겨 가지 않는다.
  await page.locator('[data-attention-group="rest"]').getByTestId("thread-reason").filter({hasText:"읽지 않음"}).waitFor();
  assert.equal(await page.locator('[data-attention-group="read"], [data-attention-group="working"]').count(), 0);
  await page.mouse.move(900, 400);
  await page.locator('[data-attention-group="read"]').getByTestId("thread-reason").filter({hasText:"읽지 않음"}).waitFor();
  await page.locator('[data-attention-group="working"]').getByText(runningThread.name,{exact:true}).waitFor();
  await page.locator('[data-attention-group="rest"]').getByText(failedThread.name,{exact:true}).waitFor();
  await approvalThread.click({button:"right"});
  await page.getByTestId("thread-menu-pin").click();
  const pinned = page.getByTestId("pinned-threads").getByTestId("thread-entry").filter({hasText:firstThread.name});
  await pinned.waitFor();
  assert.equal(await mine.count(), 0);
  await sidebarModes.getByRole("button", {name:"프로젝트",exact:true}).click();
  await pinned.waitFor();
  await page.getByTestId("new-folder-thread").click();
  const resume = page.getByTestId("resume-threads");
  const resumeRows = resume.getByRole("button");
  await resumeRows.nth(3).waitFor();
  assert.deepEqual(await resumeRows.locator(".recent-title .thread-reason").allTextContents(),
    [await pinned.getByTestId("thread-reason").innerText(), "읽지 않음", "작업 진행 중"], "a thread with nothing to do has one line");
  assert.equal(await resumeRows.nth(3).locator(".thread-reason").count(), 0);
  await page.getByRole("button", {name:/현황판/}).click();
  const fleet = page.getByTestId("fleet");
  const row = fleet.getByTestId("fleet-row").filter({hasText:"Kernel-supplied reason"});
  await row.waitFor();
  assert.match(await row.innerText(), /제안된 작업을 받을지 정하세요/);
  assert.doesNotMatch(await row.innerText(), /task_proposed|ask_user/);
  await row.getByRole("button",{name:"작업 열기"}).click();
  await page.getByTestId("task-editor").waitFor();
  await chosenTask(page, task.task_id).waitFor();
  await page.getByRole("button", {name: "작업 편집 닫기"}).click();
  answer = {error: {code:-32013, message:"synthetic authority disconnected"}};
  gateway.sendKernelEvent({type:"resync"});
  await fleet.getByTestId("fleet-current").getByText("확인 항목을 아직 읽지 못했습니다.",{exact:false}).waitFor();
  assert.equal(await row.count(), 0);
  answer = {result: {type:"attention", items:[]}};
  gateway.sendKernelEvent({type:"resync"});
  await fleet.getByTestId("fleet-current").waitFor({state:"detached"});
  await fleet.getByTestId("fleet-unknown").waitFor();
  assert.equal(await fleet.getByText("지금 할 일이 없습니다").count(), 0, "an unanswered repository is not an empty one");
  answer = {result:{type:"attention",items:[
    {...item,id:"old-failure",revision:`turn:${failedTurn.id}:3`,cause:"turn_failed",subject:{kind:"thread",id:failedThread.id},summary:"Earlier kernel turn failed"},
    {...item,id:"decision:1",cause:"issue_decision_pending",subject:{kind:"issue_decision",id:"decision-1",issue},summary:"Choose the next step"},
  ]}};
  gateway.sendKernelEvent({type:"resync"});
  await fleet.getByText("Earlier kernel turn failed").waitFor();
  const approvalCard = page.locator('[data-fleet-group="stopped"]').getByTestId("fleet-row").filter({has:page.getByTestId("fleet-approval")});
  await approvalCard.filter({hasText:firstThread.name}).first().waitFor();
  const sendApproval = (id, reason) => gateway.sendServerRequest("local", {id, method:"item/commandExecution/requestApproval",
    params:{threadId:firstThread.id,turnId:"approval-fixture",itemId:id,command:"npm test",cwd:firstThread.cwd + "/packages/app",reason}});
  sendApproval("dashboard-accept","Check the selected workspace");
  const accept = approvalCard.filter({hasText:"Check the selected workspace"});
  await accept.getByText(firstThread.cwd + "/packages/app",{exact:true}).waitFor();
  await accept.getByText("npm test",{exact:false}).waitFor();
  await accept.getByText("Check the selected workspace",{exact:true}).waitFor();
  await accept.getByRole("button",{name:"허용",exact:true}).click();
  sendApproval("dashboard-deny","Decline the second request");
  const deny = approvalCard.filter({hasText:"Decline the second request"});
  await deny.getByRole("button",{name:"거부",exact:true}).click();
  await deny.waitFor({state:"detached"});
  sendApproval("dashboard-one","Click twice");
  sendApproval("dashboard-two","Click twice");
  const twice = approvalCard.filter({hasText:"Click twice"});
  await twice.nth(1).waitFor();
  const first = twice.first().getByRole("button",{name:"허용",exact:true});
  await first.click({trial:true});
  const spot = await first.boundingBox();
  await page.mouse.dblclick(spot.x + spot.width / 2, spot.y + spot.height / 2);
  await first.click({trial:true});
  assert.equal(await twice.count(), 1, "a double click answers only one request");
  await first.click();
  await twice.waitFor({state:"detached"});
  gateway.answeredRequests.splice(-2);
  sendApproval("dashboard-resolved","Answered in another window");
  const resolved = approvalCard.filter({hasText:"Answered in another window"});
  const staleButton = await resolved.getByRole("button",{name:"허용",exact:true}).elementHandle();
  gateway.resolveServerRequest("dashboard-resolved");
  await resolved.waitFor({state:"detached"});
  await staleButton.evaluate(button => button.click());
  assert.deepEqual(gateway.answeredRequests.filter(reply => reply.requestId.startsWith("dashboard-")), [
    {requestId:"dashboard-accept",result:{decision:"accept"}}, {requestId:"dashboard-deny",result:{decision:"decline"}},
  ]);
  assert.equal(gateway.serverRequestReplies.filter(reply => reply.requestId === "dashboard-resolved").length, 0);
  gateway.sendAppServerNotification("serverRequest/resolved", {threadId:firstThread.id,requestId:0});
  await page.locator('[data-fleet-group="stopped"]').getByRole("heading",{name:"답을 기다리는 일 1",exact:true}).waitFor();
  await page.locator('[data-fleet-group="check"]').getByRole("heading",{name:"확인할 결과 1",exact:true}).waitFor();
  await page.getByTestId("fleet-running").getByText(runningThread.name,{exact:true}).waitFor();

  const failure = page.getByTestId("fleet-failure");
  const failureRow = fleet.getByTestId("fleet-row").filter({hasText:"Earlier kernel turn failed"});
  const handOff = async () => { await failureRow.getByTestId("fleet-menu").click(); await page.getByRole("button",{name:"실패 기록 넘기기"}).click(); };
  // 이 시험의 Gateway 는 붙지 않은 저장소를 읽지 못한다. 떠난 저장소의 항목은 다시 읽을 때까지 남고, 그 뒤에 "연결" 단추가 보인다.
  const connectOther = async () => {
    await fleet.getByRole("button",{name:"새로 고침",exact:true}).click();
    await page.getByTestId("fleet-unknown").getByRole("button",{name:/연결$/}).click();
  };
  let releaseRead;
  pendingFailureRead = new Promise(resolve => { releaseRead = resolve; });
  const requested = new Promise(resolve => { observeFailureRead = resolve; });
  await handOff();
  const readTimeout = AbortSignal.timeout(5000);
  await Promise.race([requested, new Promise((_, reject) => {
    readTimeout.addEventListener("abort", () => reject(new Error("Failure read did not reach the Gateway")), {once:true});
  })]);
  await connectOther();
  await fleet.getByText("Second repository demand").waitFor();
  releaseRead();
  pendingFailureRead = undefined;
  await connectOther();
  await fleet.getByText("Earlier kernel turn failed").waitFor();
  assert.equal(await page.evaluate(() => Object.values(localStorage).some(value => value.includes("failure-turn-42"))), false);
  await failure.getByRole("button",{name:"실패한 까닭 보기"}).click();
  await failure.getByText("Exact last answer",{exact:true}).waitFor();
  assert.equal(await failure.getByText("First answer",{exact:true}).count(),0);
  await handOff();
  await page.getByText("스레드 초안에 실패 기록을 추가했습니다.",{exact:true}).waitFor();
  await failureRow.getByRole("button",{name:"대화 열기"}).click();
  const composer = page.getByTestId("composer-input");
  await composer.waitFor();
  assert.equal(await composer.inputValue(),
    "Keep this draft  \n\n> 실패한 턴 failure-turn-42\n>\n> Synthetic provider failure\n>\n> Exact last answer\n\n");
  assert.ok(failureReads >= 1);
  assert.equal(gateway.receivedMethods.filter(method => method === "turn/start" || method === "turn/steer").length,0);
  await page.getByRole("button",{name:/현황판/}).click();
  await fleet.getByRole("button",{name:"Choose the next step",exact:true}).click();
  await connectOther();
  await fleet.getByText("Second repository demand").waitFor();
  // 떠난 저장소의 마지막 목록은 그 저장소의 것으로 남는다. 다시 읽어서 답이 없으면 거둔다.
  assert.equal(await failureRow.getAttribute("data-workspace"),firstThread.cwd);
  await fleet.getByRole("button",{name:"새로 고침",exact:true}).click();
  await failureRow.waitFor({state:"detached"});
  console.log("PASS kernel attention, status groups, pins, resume order, exact approval and denial, stale reply rejection, and failure draft without model turns");
} catch (error) {
  const page = app.windows()[0];
  if (page) console.error("Synthetic fleet state:", await page.locator("body").innerText({timeout:3000}));
  throw error;
} finally {
  await app.close();
  await gateway.close();
  await rm(userData, {recursive:true, force:true, maxRetries:5});
}
