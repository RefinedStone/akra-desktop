// A real Electron composer with synthetic Gateway responses only. No external model is called.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import { APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING, startFakeGateway, uniqueTestEndpoint, loadReplayTable } from "../fake-gateway/fakeGateway.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-next-prompt-"));
const listed = loadReplayTable(APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const sourceThread = { ...listed, id: "prediction-fixture", name: null, preview: "", turns: [], status: { type: "idle" } };
const turns = [], generated = [];
let held;
const gateway = await startFakeGateway(uniqueTestEndpoint(), [APPROVAL_THREAD_LIST_RECORDING, INTERRUPTED_TURN_RECORDING], {
  appServer(method, params) {
    if (method === "akra/gateway/info") return { result: {
      gatewayVersion: "fixture", codexVersion: "codex-cli 0.171.0", startedAt: "", upstreamRestarts: 0,
      hosts: [{id:"local"}], conversationAuxiliary: { title: false, nextPrompt: true },
    } };
    if (method === "thread/start") return {result:{thread:sourceThread}};
    if (method === "turn/start") {
      const turn = {id:"turn-" + (turns.length + 1), status:"inProgress", error:null, items:[], user:params.input[0].text};
      turns.push(turn);
      return {result:{turn}};
    }
    if (method === "turn/steer") throw new Error("a prediction must not send a steer");
    if (method === "akra/auxiliary/generate") {
      generated.push(params);
      const result = {status:"completed", candidate:"회귀 테스트도 작성해 줘"};
      return held ? {result, replyAfter:held.promise} : {result};
    }
  },
});
const env = {...process.env, AKRA_GATEWAY_ENDPOINT:gateway.endpoint, AKRA_DESKTOP_HIDDEN:"1", AKRA_DESKTOP_USER_DATA:userData};
delete env.ELECTRON_RUN_AS_NODE;
let app;
try {
  app = await electron.launch({executablePath:process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
    args:[desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env});
  const page = await app.firstWindow();
  await page.getByTestId("connection-phase").filter({hasText:"연결됨"}).waitFor({timeout:30_000});
  await page.getByTestId("new-thread").first().click();
  const input = page.getByTestId("composer-input");
  const waitFor = async condition => {
    const deadline = Date.now()+10_000;
    while (!condition()) {
      if (Date.now()>deadline) throw new Error("fixture condition timeout");
      await new Promise(resolve=>setTimeout(resolve,25));
    }
  };
  const send = async (text, number) => {
    await input.fill(text);
    await page.getByTestId("composer-send").click();
    await waitFor(()=>turns.length===number);
    await page.getByTestId("conversation").waitFor();
    await page.waitForFunction(()=>document.querySelector('[data-testid="composer-input"]')?.value==="");
    const turn=turns.at(-1);
    gateway.sendAppServerNotification("turn/started",{threadId:sourceThread.id,turn:{id:turn.id,status:"inProgress",error:null,items:[]}});
    await page.getByTestId("composer-interrupt").waitFor();
    gateway.sendAppServerNotification("turn/completed",{threadId:sourceThread.id,turn:{id:turn.id,status:"completed",error:null,items:[
      {type:"userMessage",id:"u-"+number,clientId:null,content:[{type:"text",text,text_elements:[]}]},
      {type:"agentMessage",id:"a-"+number,text:"수정 완료",phase:"final_answer",moderation:null,memoryCitation:null,delivery:null,questions:null}
    ]}});
    await waitFor(()=>generated.length===number);
    assert.deepEqual(generated.at(-1), {kind:"nextPrompt",threadId:sourceThread.id,turnId:turn.id,user:text,assistant:"수정 완료"});
  };
  await send("Kafka 수정",1);
  await page.getByTestId("next-prompt-accept").waitFor({timeout:10_000});
  assert.equal(await input.inputValue(),"");
  await input.press("Tab");
  assert.equal(await input.inputValue(),"회귀 테스트도 작성해 줘");
  assert.equal(turns.length,1,"Tab only changes the draft");
  assert.equal(await page.getByTestId("next-prompt-accept").count(),0);
  console.log("PASS live proposal and Tab-only draft acceptance");
  held = Promise.withResolvers();
  await send("다음 오류 수정",2);
  await input.fill("새 초안");
  await input.fill("");
  held.resolve();
  held=undefined;
  await page.waitForTimeout(200);
  assert.equal(await input.inputValue(),"");
  assert.equal(await page.getByTestId("next-prompt-accept").count(),0);
  assert.equal(turns.length,2);
  console.log("PASS typed-and-erased revision invalidates late suggestion");
} finally {
  held?.resolve();
  if(app) await app.close();
  await gateway.close();
  await rm(userData,{recursive:true,force:true,maxRetries:5});
}
