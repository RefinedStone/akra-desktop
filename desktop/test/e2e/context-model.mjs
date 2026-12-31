// 화면 시험: 설정의 프로젝트 맥락에서 검색 모델을 받고, 멈추고, 지운다 (plan 65 V2, #4664). 숨긴 제품 창이 가짜 Gateway 에 묻는다.
// 모델은 지어낸 3MB 파일이고, 이 컴퓨터의 가짜 서버에서 받는다. 밖으로 연결하지 않는다.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdir, mkdtemp, readdir, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";
import { closeApp } from "./fixtures/closeApp.mjs";
import { drawAlways, observeHiddenWindow } from "./fixtures/hiddenWindow.mjs";

const root = resolve(import.meta.dirname, "../..");
const output = process.env.AKRA_E2E_ARTIFACT_DIR ?? join(root, "test-results/context-model");
await mkdir(output, { recursive: true });
const profile = await mkdtemp(join(tmpdir(), "akra-context-model-"));

const HOST = "models.example.test", COMMIT = "c".repeat(40);
const bodies = { "model.onnx": Buffer.alloc(3_000_000, "가짜 모델"), "tokenizer.json": Buffer.from("{}") };
const receipt = join(profile, "search-model-test.json");
await writeFile(receipt, JSON.stringify({ commit: COMMIT, spare: 0, pace: { stallMs: 60_000, retryWaitsMs: [50, 50] },
  files: Object.entries(bodies).map(([name, body]) => ({ name, source: `https://${HOST}/${name}`, bytes: body.length, sha256: createHash("sha256").update(body).digest("hex") })) }));
const folder = join(profile, "search-model");
const kept = async () => (await readdir(folder).catch(() => [])).sort();

/** 파일 서버이다. `serve` 를 바꾸면 다르게 답한다. */
const whole = (name, response) => response.end(bodies[name]);
let serve = whole, downloads = [];
const server = createServer((request, response) => { const name = request.url.slice(1); downloads.push(name); serve(name, response); });
await new Promise((done) => server.listen(0, "127.0.0.1", done));

let model, enabled = true, sent = [], hold;
const progress = { state: "done", readTalks: 12, failedTalks: 0, totalTalks: 12 };
const project = { id: "p-1", name: "달여울 일기", aliases: [], places: [{ kind: "folder", path: "/fixture/p-1" }], locked: false, generation: 1 };
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.BASIC_RECORDING], {
  projectContext: true,
  onRequest(method) { if (/^turn\/|^akra\/dots\/(send|throw)$|^akra\/project\/(find|lend|piece)/.test(method)) throw new Error(method); },
  projectReply(method, params) {
    const name = method.slice("akra/project/".length);
    if (name === "status") return { result: { enabled, progress } };
    if (name === "list") return { result: { projects: [{ project, talks: 12 }], pieces: [] } };
    if (name === "configure") { enabled = params.enabled; return { result: { enabled, progress } }; }
    assert.equal(name, "model");
    if (!model) return { error: { code: -32601, message: "unknown gateway method" } };
    if (params.use === undefined) return { result: model };
    sent.push(params.use);
    model = params.use ? { state: "making", made: 40, total: 1200 } : { state: "absent", made: 0, total: 0 };
    return { result: model, ...(hold && { replyAfter: hold }) };
  },
});
const changed = (next) => { model = next; gateway.sendAppServerNotification("akra/project/changed", {}); };

let app, page, hidden, errors;
const passed = (name) => console.log("PASS " + name);
const at = (id) => page.getByTestId(id);
const until = async (condition, what) => { for (let i = 0; i < 400 && !await condition(); i += 1) await page.waitForTimeout(25); assert.ok(await condition(), what); };
const place = () => at("context-model");
const says = (text) => place().getByText(text).waitFor();
const open = async () => { await at("settings-open").click(); await at("settings-nav-chat").click(); await at("context-state").waitFor(); };
const close = async () => { await page.keyboard.press("Escape"); await at("settings").waitFor({ state: "detached" }); };
const answer = async (yes) => { const buttons = at("confirm").getByRole("button"); await (yes ? buttons.last() : buttons.first()).click(); await at("confirm").waitFor({ state: "detached" }); };
const shot = async (name) => {
  assert.doesNotMatch(await place().innerText(), /색인|벡터|임베딩|Gateway|undefined|null|\{/);
  assert.equal(await place().evaluate((box) => box.scrollWidth <= box.clientWidth + 1), true, `${name} fits`);
  if (await at("confirm").count() === 0) await place().evaluate((box) => box.scrollIntoView({ block: "center" }));
  await page.waitForTimeout(200);
  await hidden.captureViewport({ path: join(output, `${name}.png`), stage: name });
};
const launch = async (language) => {
  const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: profile, AKRA_HOME: profile, AKRA_DESKTOP_LANGUAGE: language, AKRA_DESKTOP_SEARCH_MODEL: receipt };
  delete env.ELECTRON_RUN_AS_NODE;
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, "--force-device-scale-factor=1", ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  // 제품은 https 만 받는다. 이 시험의 주소만 가짜 서버로 돌린다.
  await app.evaluate((_electron, { host, port }) => {
    const real = globalThis.fetch;
    globalThis.fetch = (url, options) => new URL(url).hostname === host ? real(`http://127.0.0.1:${port}${new URL(url).pathname}`, options) : real(url, options);
  }, { host: HOST, port: server.address().port });
  page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  errors = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  hidden = await observeHiddenWindow(app, page);
  await drawAlways(app);
  await hidden.window.evaluate((window) => window.setSize(1280, 800));
  await at("settings-open").waitFor({ timeout: 30_000 });
};
const quit = async () => { assert.deepEqual(errors, []); await hidden.assertHidden("end"); const own = app; app = undefined; await closeApp(own); };

try {
  await launch("ko");
  await open();
  await at("context-clear").waitFor();
  await page.waitForTimeout(300);
  assert.equal(await place().count(), 0);
  passed("a Gateway that does not know the model does not offer it");

  await close();
  model = { state: "absent", made: 0, total: 0 };
  await open();
  await says("같은 낱말이 없어도 뜻이 비슷한 지난 대화를 찾습니다.");
  await shot("ko-1-offer");
  await at("context-model-download").filter({ hasText: "검색 모델 받기 (3MB)" }).click();
  const question = await at("confirm").innerText();
  for (const part of ["3MB", "MIT", "한 번만", "Hugging Face (huggingface.co)", "IP 주소가 그곳에 보입니다", "그곳에 보내지 않는 것: 대화의 글과 질문"]) assert.ok(question.includes(part), part);
  await shot("ko-2-ask");
  await answer(false);
  await page.waitForTimeout(200);
  assert.deepEqual([downloads, sent, await kept()], [[], [], []]);
  passed("nothing is downloaded before the person saw the size, the place and what is visible there");

  serve = (_name, response) => { response.setHeader("content-length", bodies["model.onnx"].length); response.write(bodies["model.onnx"].subarray(0, 1_000_000)); };
  await at("context-model-download").click();
  await answer(true);
  await at("context-model-count").filter({ hasText: "3MB 중 1MB" }).waitFor();
  await shot("ko-3-downloading");
  await at("context-model-stop").click();
  await at("context-model-download").filter({ hasText: "검색 모델 받기" }).waitFor();
  await until(async () => (await kept()).length === 0, "the partial download is deleted");
  passed("the progress is shown, and stopping deletes what was received");

  serve = (name, response) => response.end(name === "model.onnx" ? Buffer.alloc(bodies[name].length, "x") : bodies[name]);
  await at("context-model-download").click();
  await answer(true);
  await says("받은 파일이 정해진 검색 모델과 달라서 지웠습니다.");
  await shot("ko-4-wrong-file");
  serve = (_name, response) => { response.setHeader("content-length", bodies["model.onnx"].length); response.write("x".repeat(1000), () => response.destroy()); };
  await at("context-model-download").filter({ hasText: "다시 시도" }).click();
  await says("연결이 끊겨서 검색 모델을 받지 못했습니다.");
  assert.equal(downloads.filter((name) => name === "model.onnx").length, 5, "it tries again by itself before it says so");
  assert.deepEqual([sent, await kept()], [[], []]);
  passed("a wrong or partial file is deleted and never offered to the Gateway");

  let finish;
  serve = (name, response) => { if (name === "model.onnx") finish = () => whole(name, response); else whole(name, response); };
  await at("context-model-download").filter({ hasText: "다시 시도" }).click();
  await until(() => finish !== undefined, "the download starts again");
  await close();
  finish();
  await until(() => sent.length > 0, "the Gateway is told although the settings are closed");
  assert.deepEqual([sent, await kept()], [[true], [COMMIT]]);
  await open();
  await at("context-model-count").filter({ hasText: "말 1,200개 중 40개" }).waitFor();
  await shot("ko-5-making");
  model = { ...model, made: 640 };
  await at("context-model-count").filter({ hasText: "말 1,200개 중 640개" }).waitFor();
  changed({ state: "ready", made: 1200, total: 1200 });
  await says("뜻이 비슷한 지난 대화도 찾습니다.");
  await shot("ko-6-ready");
  changed({ state: "broken", made: 0, total: 0 });
  await says("낱말로만 찾습니다");
  passed("the Gateway uses the model only after every file was checked, and its progress is shown");

  // 맥락을 끈 뒤에도 받은 모델은 남아 있고, 지울 수 있다.
  await at("context-turn-off").click();
  await answer(true);
  await says("맥락을 끈 동안에는 쓰지 않습니다.");
  await at("context-model-delete").click();
  assert.match(await at("confirm").innerText(), /지우는 것: 검색 모델 \(3MB\).*\n남는 것: 원본 대화/);
  await answer(false);
  assert.deepEqual([sent, await kept()], [[true], [COMMIT]]);
  hold = new Promise(() => {});
  await at("context-model-delete").click();
  await answer(true);
  await says("검색 모델을 지우는 중…");
  await until(() => sent.length === 2);
  assert.deepEqual([sent, await kept()], [[true, false], [COMMIT, "removing"]]);
  await quit();
  passed("the files stay until the Gateway says that it let them go");

  // 답을 받기 전에 앱이 끝났다. 다음 접속에서 이어서 지운다.
  hold = undefined; sent = [];
  await launch("en");
  await until(async () => (await kept()).length === 0, "the deletion continues after a restart");
  assert.deepEqual(sent, [false]);
  await open();
  await at("context-begin").waitFor();
  assert.equal(await place().count(), 0);
  await close();
  enabled = true;
  await open();
  await at("context-model-download").filter({ hasText: "Download search model (3 MB)" }).click();
  assert.match(await at("confirm").innerText(), /IP address of this PC[\s\S]*Not sent there: your conversations and questions/);
  await shot("en-1-ask");
  await answer(false);
  await quit();
  passed("an interrupted deletion continues at the next start");
} finally {
  if (app) await closeApp(app);
  await gateway.close();
  server.closeAllConnections();
  server.close();
  await rm(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
