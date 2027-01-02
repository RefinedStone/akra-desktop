// 화면 시험: 프로젝트 맥락 (plan 65 V2, #4565). 제품 창이 가짜 Gateway 에서 읽는다. 값은 모두 지어낸 것이고 턴을 보내지 않는다.
import assert from "node:assert/strict";
import { mkdir, mkdtemp, readFile, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";
import { closeApp } from "./fixtures/closeApp.mjs";
import { drawAlways, observeHiddenWindow } from "./fixtures/hiddenWindow.mjs";

const root = resolve(import.meta.dirname, "../..");
const output = process.env.AKRA_E2E_ARTIFACT_DIR ?? join(root, "test-results/akra-context");
await mkdir(output, { recursive: true });
const { feature } = JSON.parse(await readFile(join(root, "../tests/fixtures/akra_work_contract_v1.json"), "utf8")).methods.read.results;
const profile = await mkdtemp(join(tmpdir(), "akra-context-"));
const listed = fake.loadReplayTable(fake.APPROVAL_THREAD_LIST_RECORDING).get("thread/list").result.data[0];
const LOCKED = "회사 급식 알리미";
const day = (month, date) => new Date(new Date().getFullYear(), month - 1, date, 12).getTime();
const talk = (turn, thread = listed.id) => `codex:${thread}:${JSON.stringify([turn, "item:1"])}`;

const projects = [["keycap", "키캡", 63], ["mallang", "말랭이 체험", 18], ["lunch", LOCKED, 41]].map(([id, name, talks]) => ({
  project: { id, name, aliases: [], places: [{ kind: "repository", repositoryId: `repo-${id}`, workspace: `C:\\fixture\\${id}` }], locked: id === "lunch", generation: 1 }, talks }));
const piece = (id, projectId, kind, text, sourceKind, sourceRef, seenAt, extra = {}) =>
  ({ piece: { id, projectId, kind, ask: null, text, sourceKind, sourceRef, sourceVersion: null, seenAt, author: { kind: "akra" }, coveredBy: null, pinned: false, ...extra }, status: "current" });
let pieces = [
  piece("k-engrave", "keycap", "decision", "각인은 염료 승화로 한다. 레이저는 표면이 녹아 번졌다", "talk", talk("turn:5"), day(1, 3), { ask: "각인 방식", saidAt: day(1, 2) }),
  piece("k-pay", "keycap", "method", "주문서를 먼저 저장하고, 결제가 끝나면 확정한다", "pull_request", "fixture:41", day(1, 4)),
  { ...piece("k-page", "keycap", "state", "상품 페이지는 검토 중", "talk", talk("turn:5", "missing-thread"), day(1, 5)), status: "needsReview" },
  piece("m-now", "mallang", "state", "예약 페이지까지 됨. 결제는 없음", "talk", talk("turn:gone"), day(1, 6)),
  piece("m-size", "mallang", "decision", "한 번에 8명까지 받는다", "said", "1", day(1, 7), { ask: "한 번에 몇 명", saidAt: day(1, 5) }),
  piece("m-change", "mallang", "fact", "예약은 하루 전까지 바꿀 수 있다. <b>굵게</b>", "said", "404", day(1, 8)),
  piece("l-push", "lunch", "method", `${LOCKED}은 하루 전에 한 번만 알린다`, "document", "fixture:doc", day(1, 9)),
];
const read = (...ids) => ids.map((id) => {
  const { piece: { id: pieceId, author: _author, coveredBy: _covered, pinned: _pinned, ...rest }, status } = pieces.find((each) => each.piece.id === id);
  return { pieceId, ...rest, status };
});
const line = (number, who, text, extra = {}) => ({ number, who, text, at: day(1, 10), workId: null, workspace: "/fixture/talk", answers: [], ...extra });
const candidates = [["keycap", "키캡"], ["mallang", "말랭이 체험"], ["lunch", LOCKED]].map(([projectId, name]) => ({ projectId, name }));
let said = [
  line(1, "me", "한 번에 8명까지 받자"),
  line(2, "akra", "적어 두었습니다."),
  line(3, "me", "키캡 프로젝트 어떻게 되었어?"),
  line(4, "akra", "각인 방식은 정했고 결제도 됩니다. 상품 페이지는 검토 중이었습니다.", { readPieces: read("k-engrave", "k-pay", "k-page") }),
  line(5, "me", "버튼 색 바꿔 줘"),
  line(6, "akra", "어느 프로젝트의 버튼인가요?", { projectCandidates: candidates }),
  line(7, "me", "말랭이 체험", { projectId: "mallang" }),
  line(8, "akra", "예약 페이지까지 됐습니다. 결제가 없어서 아직 돈을 받을 수 없습니다.", { readPieces: read("m-now", "m-size", "l-push") }),
];
let works = [], fresh = [], enabled = false, listFails = false, statusAfter, listAfter, refuse, says = [], unknownThread = false;
const asked = [], turnPages = [];
const lends = [["attempt-dev", ["k-pay", "m-now", "l-push"]], ["attempt-price", ["m-size"]]];
const turns = Array.from({ length: 80 }, (_, index) => 80 - index).map((number) => ({
  id: `turn:${number}`, status: "completed", error: null, startedAt: 86_400 * 30 + number, completedAt: null, durationMs: null,
  items: [{ type: "agentMessage", id: "item:1", phase: null, text: Array.from({ length: 12 }, (_, row) => `지난 말 ${number}-${row}`).join("\n\n") }],
}));
const changePiece = (id, change) => { pieces = pieces.map((each) => each.piece.id === id ? { ...each, piece: { ...each.piece, ...change } } : each); };

const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  projectContext: true,
  onRequest(method) {
    if (["akra/dots/send", "akra/dots/throw", "turn/start", "turn/steer", "akra/project/find", "akra/project/lend"].includes(method)) throw new Error(method);
  },
  projectReply(method, params) {
    asked.push({ method, params });
    if (method === "akra/project/status") return { result: { enabled, progress: { state: "done", readTalks: 122, failedTalks: 0, totalTalks: 122 } }, replyAfter: statusAfter };
    if (method === "akra/project/list" && listFails) return { error: { code: -32000, message: "fixture" } };
    if (method === "akra/project/list") {
      const newFolders = works.map((view) => view.work.repository?.workspace).filter((folder) => fresh.includes(folder));
      return { result: { projects: structuredClone(projects), pieces: enabled ? pieces : [], ...(newFolders.length && { newFolders }) }, replyAfter: listAfter };
    }
    if (method === "akra/project/lends") return { result: { lends: lends.filter(([id]) => params.attemptIds.includes(id))
      .flatMap(([attemptId, ids]) => read(...ids).map((lent) => ({ workId: "w-1", attemptId, piece: lent, at: day(1, 10) }))) } };
    if (!method.startsWith("akra/project/piece/")) return undefined;
    const { project } = projects.find((each) => each.project.id === params.piece.projectId);
    if (refuse) { const message = refuse; refuse = undefined; return { error: { code: -32000, message } }; }
    if (params.expectedGeneration !== project.generation) return { error: { code: -32000, message: "project_context_stale" } };
    const id = params.piece.pieceId;
    if (method.endsWith("/edit")) changePiece(id, { ask: params.ask, text: params.text, author: { kind: "person" } });
    if (method.endsWith("/pin")) changePiece(id, { pinned: params.pinned });
    if (method.endsWith("/delete")) { pieces = pieces.filter((each) => each.piece.id !== id); return { result: {} }; }
    return { result: pieces.find((each) => each.piece.id === id).piece };
  },
  work(method, params) {
    if (method === "akra/work/read") return { result: { answering: true, works, said: said.filter((each) => each.number > params.after) } };
    assert.equal(method, "akra/work/say");
    says.push(params);
    // Gateway 의 `ask_of` 와 같다: 번호의 물음이 그 후보를 보였다.
    if (params.projectId) assert.ok(said.find((ask) => ask.number === params.questionNumber).projectCandidates.some((each) => each.projectId === params.projectId));
    const number = said.at(-1).number + 1;
    said = [...said, line(number, "me", params.text, { workspace: params.workspace, projectId: params.projectId, questionNumber: params.questionNumber })];
    setTimeout(() => gateway.sendAppServerNotification("akra/work/changed", {}), 0);
    return { result: { number } };
  },
  appServer(method, params) {
    if (method === "thread/read" && params.threadId === "missing-thread") return { error: unknownThread ? { code: -32000, message: "fixture" } : { code: -32600, message: "no such thread" } };
    if (method === "thread/resume" || method === "thread/read") return { result: { thread: { ...listed, turns: [] } } };
    if (method !== "thread/turns/list") return undefined;
    const from = Number(params.cursor ?? 0), next = from + (params.limit ?? 10);
    turnPages.push(from);
    return { result: { data: turns.slice(from, next), nextCursor: next < turns.length ? String(next) : null, backwardsCursor: null } };
  },
});
const changed = (name, params = {}) => gateway.sendAppServerNotification(`akra/${name}/changed`, params);
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: profile, AKRA_HOME: profile };
delete env.ELECTRON_RUN_AS_NODE;
let app;
const passed = (name) => console.log("PASS " + name);
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, "--force-device-scale-factor=1", ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  const errors = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  const hidden = await observeHiddenWindow(app, page);
  await drawAlways(app);
  const resize = async (width, height) => {
    await hidden.window.evaluate((window, size) => window.setSize(...size), [width, height]);
    await page.waitForFunction((width) => Math.abs(innerWidth - width) < 20, width);
  };
  await resize(1280, 800);
  const open = () => page.getByTestId("akra-open").click();
  const at = (id) => page.getByTestId(id);
  const workspace = at("akra-workspace"), context = at("akra-context");
  const row = (text) => context.getByTestId("akra-piece").filter({ hasText: text });
  const tool = async (text, name) => { await row(text).hover(); await row(text).getByTestId(`akra-piece-${name}`).click(); };
  const sent = (name) => asked.filter((each) => each.method === `akra/project/piece/${name}`).map((each) => each.params);
  /** 숨긴 창은 바뀐 것이 없으면 프레임을 만들지 않고, 바뀌는 중이면 앞 프레임을 준다. 보이지 않는 점 하나를 계속 그리게 하고 찍는다. */
  const shot = async (name) => {
    await page.evaluate(() => {
      const dot = Object.assign(document.createElement("i"), { id: "test-paint" });
      dot.style.cssText = "position:fixed;right:0;bottom:0;width:1px;height:1px";
      document.body.append(dot);
      dot.animate([{ background: "#7771" }, { background: "#7772" }], { duration: 100, iterations: Infinity });
    });
    await page.waitForTimeout(200);
    await hidden.captureViewport({ path: join(output, `${name}.png`), stage: name });
    await page.evaluate(() => document.getElementById("test-paint").remove());
  };
  /** 기본 화면에 안쪽의 이름이 없고, 어느 화면에도 잠긴 프로젝트의 이름이 없다. */
  const plain = async (inside = /봇|조각|토막|장부|색인|영수증|Codex|Claude|\bdot\b|thread|turn:|repo-/) => {
    const text = await workspace.innerText();
    assert.doesNotMatch(text, inside);
    assert.ok(!(await page.content()).includes(LOCKED), "a locked project is never named");
  };
  /** 좌우로 넘치는 것이 없다. */
  const fits = async () => assert.deepEqual(await workspace.evaluate((box) => {
    const edge = box.getBoundingClientRect();
    return [...box.querySelectorAll("*")].filter((node) => {
      const at = node.getBoundingClientRect();
      return at.width > 0 && !node.closest(".akra-lent") && (at.left < edge.left - 1 || at.right > edge.right + 1);
    }).map((node) => node.outerHTML.slice(0, 120));
  }), []);

  // 꺼져 있으면 읽은 맥락과 후보가 있는 말도 글로만 보인다.
  await open();
  await at("akra-talk").getByText("어느 프로젝트의 버튼인가요?").waitFor();
  await page.waitForFunction(() => document.querySelector("[data-testid=akra-workspace]") !== null);
  for (let i = 0; !asked.length && i < 100; i += 1) await page.waitForTimeout(20);
  await page.waitForTimeout(100);
  const off = await workspace.evaluate((box) => box.outerHTML);
  assert.doesNotMatch(off, /akra-(read|candidates|map|context|piece)|구조 보기|맥락/);
  assert.match(off, /akra-alone/);
  assert.deepEqual([...new Set(asked.map((each) => each.method))], ["akra/project/status"]);
  passed("off keeps the screen as it is and reads no list");

  enabled = true;
  changed("project");
  await context.getByText("말랭이 체험 맥락").waitFor();
  assert.equal(await context.locator("h3").innerText(), "말랭이 체험 맥락대화 18개에서 모았습니다.");
  assert.equal(await context.getByTestId("akra-piece").count(), 3);
  assert.equal(await context.locator("b").count(), 0, "context text is never read as HTML");
  // 맥락이 없는 답은 그대로이다.
  assert.equal(await page.locator('[data-said="2"]').evaluate((node) => node.outerHTML), '<p class="akra-reply" data-said="2">적어 두었습니다.</p>');
  assert.equal(await page.locator('[data-said="2"] + [data-testid="akra-read"]').count(), 0);
  const reads = at("akra-read");
  assert.deepEqual(await reads.locator("summary").allInnerTexts(), ["키캡 맥락 3개", "말랭이 체험, 잠긴 프로젝트 맥락 3개"]);
  await reads.first().locator("summary").click();
  await reads.first().getByText("다시 봐야 함").waitFor();
  await reads.last().locator("summary").click();
  await reads.last().getByText("잠긴 프로젝트의 맥락입니다.").waitFor();
  await plain();
  await fits();
  await shot("sheet-wide-light");
  passed("an answer shows what it read, and the list follows the project of the talk");

  // 대화는 말한 날을 보인다. 그날을 모르면 읽은 날이라고 한다.
  const from = (text) => reads.getByTestId("akra-piece").filter({ hasText: text }).getByTestId("akra-source").innerText();
  assert.equal(await from("염료 승화"), "1월 2일 대화");
  assert.equal(await from("상품 페이지"), "1월 5일에 읽은 대화");
  // 목록의 순서도 말한 날이다. 1월 7일에 읽은 1월 5일의 말이 1월 6일에 읽은 대화보다 뒤이다.
  assert.deepEqual(await context.getByTestId("akra-source").allInnerTexts(), ["1월 8일에 한 말", "1월 6일에 읽은 대화", "1월 5일에 한 말"]);
  passed("a talk shows the day it was held, or else the day it was read");

  // 원본: 내 말은 이 대화에서, 지난 대화는 그 턴에서 연다. 없으면 없다고 한다.
  await row("한 번에 8명").getByTestId("akra-source").click();
  assert.equal(await page.evaluate(() => document.activeElement.dataset.said), "1");
  await row("하루 전까지").getByTestId("akra-source").click();
  await row("하루 전까지").getByText("원본이 없습니다").waitFor();
  unknownThread = true;
  const missing = reads.first().getByTestId("akra-piece").filter({ hasText: "상품 페이지" });
  await missing.getByTestId("akra-source").click();
  await missing.getByText("원본을 열지 못했습니다. 다시 열어 주세요.").waitFor();
  unknownThread = false;
  await missing.getByTestId("akra-source").click();
  await missing.getByText("원본이 없습니다").waitFor();
  assert.equal(await reads.first().getByTestId("akra-piece").filter({ hasText: "주문서" }).getByTestId("akra-source").count(), 0);
  await reads.first().getByTestId("akra-piece").filter({ hasText: "염료 승화" }).getByTestId("akra-source").click();
  await page.waitForFunction(() => {
    const view = document.querySelector("[data-testid=conversation]"), turn = document.querySelector('[data-turn-id="turn:5"]');
    return view && turn && Math.abs(turn.getBoundingClientRect().top - view.getBoundingClientRect().top) < 40;
  });
  assert.ok(turnPages.includes(70), "an old turn is found beyond the pages that a reading place reads");
  await open();
  await row("예약 페이지까지").getByTestId("akra-source").click();
  await page.locator(".toast").filter({ hasText: "원본이 없습니다" }).getByRole("button").click();
  passed("a source opens its place, and a missing original says so");

  // 어느 프로젝트인지 고르는 단추이다. 입력하던 글은 남는다.
  await open();
  await at("akra-input").fill("쓰던 초안");
  said = [...said, line(9, "me", "버튼 말이야"), line(10, "akra", "어느 프로젝트인가요?", { projectCandidates: candidates })];
  changed("work");
  await page.waitForFunction(() => document.querySelectorAll("[data-testid=akra-candidates]").length === 2);
  const [older, newer] = [at("akra-candidates").first(), at("akra-candidates").last()];
  assert.ok(await older.getByTestId("akra-project-keycap").isDisabled(), "a question that has a pick stays closed");
  assert.deepEqual(await newer.getByRole("button").allInnerTexts(), ["키캡", "말랭이 체험"]);
  await newer.getByText("잠긴 프로젝트가 있습니다.").waitFor();
  await plain();
  await shot("question-wide-light");
  await newer.getByTestId("akra-project-keycap").click();
  await page.locator('[data-said="11"]').waitFor();
  assert.deepEqual(says, [{ text: "키캡", workspace: "/fixture/talk", projectId: "keycap", questionNumber: 10 }]);
  assert.ok(await newer.getByTestId("akra-project-mallang").isDisabled(), "an answered question is closed");
  assert.equal(await at("akra-input").inputValue(), "쓰던 초안");
  await context.getByText(/^키캡 맥락/).waitFor();
  passed("a picked project is sent once and its question closes");

  // 고치기가 되지 않아도 쓴 글이 남는다. 새 답이 다른 프로젝트로 가도 남는다.
  await tool("염료 승화", "edit");
  assert.equal(await page.evaluate(() => document.activeElement.dataset.testid), "akra-edit-text");
  const field = at("akra-edit-text"), failed = at("akra-edit-failed"), save = at("akra-edit-save");
  await field.fill("각인은 염료 승화로만 한다");
  projects[0].project.generation = 2;
  for (const [reason, shown] of [[undefined, "그 사이 프로젝트의 설정이 바뀌었습니다."], ["project_context_ask_person", "저절로 바꿀 수 없는 맥락입니다."], ["secret_in_text", "비밀번호나 열쇠처럼 보이는 글이 있습니다."], ["cannot_cover", "바꾸지 않았습니다."]]) {
    refuse = reason;
    await save.click();
    await failed.getByText(shown).waitFor();
    assert.match(await failed.innerText(), /쓴 글은 남겨 두었습니다\.$/);
    assert.equal(await field.inputValue(), "각인은 염료 승화로만 한다");
  }
  said = [...said, line(12, "akra", "8명까지 받습니다.", { readPieces: read("m-size") })];
  changed("work");
  await page.locator('[data-said="12"]').waitFor();
  assert.equal(await field.inputValue(), "각인은 염료 승화로만 한다");
  await at("akra-map-toggle").click();
  await at("akra-map-toggle").click();
  assert.equal(await field.inputValue(), "각인은 염료 승화로만 한다");
  await field.fill("가".repeat(201));
  await at("akra-edit").getByText("200자까지 쓸 수 있습니다. 지금 201자입니다.").waitFor();
  assert.ok(await save.isDisabled());
  await field.fill("각인은 염료 승화로만 한다");
  await plain();
  await fits();
  await shot("edit-wide-light");
  await save.click();
  await at("akra-edit").waitFor({ state: "detached" });
  assert.deepEqual(sent("edit").at(-1), { piece: { pieceId: "k-engrave", projectId: "keycap" }, ask: "각인 방식", text: "각인은 염료 승화로만 한다", expectedGeneration: 2 });
  // 다 고쳤으면 다시 이야기하는 프로젝트를 따라간다. 답이 읽은 글은 그때의 글이다.
  await context.getByText("말랭이 체험 맥락").waitFor();
  await reads.first().locator("summary").click();
  await reads.first().getByText("레이저는 표면이 녹아 번졌다").waitFor();
  await tool("한 번에 8명", "pin");
  await row("한 번에 8명").getByText("고정", { exact: false }).first().waitFor();
  await page.waitForFunction(() => document.querySelector("[data-testid=akra-context]").innerText.includes("고정 해제"));
  await tool("하루 전까지", "delete");
  await at("confirm").getByRole("button", { name: "취소" }).click();
  assert.equal(sent("delete").length, 0);
  await tool("하루 전까지", "delete");
  await at("confirm").getByRole("button", { name: "지우기" }).click();
  await row("하루 전까지").waitFor({ state: "detached" });
  assert.deepEqual([sent("pin").length, sent("delete").length], [1, 1]);
  passed("editing keeps the text through refusals, and pin and delete change the list");

  // 구조 보기에만 봇과 엔진이 있다.
  const view = structuredClone(feature.works[0]);
  // Gateway 의 값과 같다: 일의 저장소 id 와 이름은 GitHub 의 것이고, 폴더만 목록과 같다. git 은 Windows 의 폴더도 `/` 로 적는다.
  view.work = { ...view.work, project: "sample/mallang", repository: { id: "R_fixture", workspace: "C:/fixture/mallang", baseBranch: "main" }, stage: "doing" };
  view.bots = [{ attemptId: "attempt-dev", chunkId: view.work.chunks[0]?.id ?? null, role: "build", engine: "codex", state: "looking" }, { attemptId: "attempt-price", chunkId: null, role: "research", engine: "dot", state: "thrown" }];
  works = [view];
  said = [...said, line(13, "me", "후기를 남길 수 있게 해 줘", { workId: view.work.id }), line(14, "akra", "키캡에서 정한 결제 방식도 함께 보고 시작했습니다.", { workId: view.work.id, readPieces: read("m-now", "m-size", "k-pay") })];
  changed("work");
  await at("akra-sheet").waitFor();
  assert.ok(await at("akra-sheet").getByTestId("akra-context").isVisible(), "the sheet of a work keeps the context under it");
  await plain(/봇|토막|장부|색인|영수증|Codex|Claude|thread|turn:|repo-/);
  await shot("work-wide-light");
  await at("akra-map-toggle").click();
  const map = at("akra-map"), bots = at("akra-bot");
  await bots.first().getByText("키캡에서 빌림").waitFor();
  assert.deepEqual(await bots.locator("strong").allInnerTexts(), ["sample/mallang 개발 봇", "sample/mallang 리서치 봇"]);
  // 자기 프로젝트의 맥락은 빌렸다고 하지 않는다.
  assert.deepEqual(await bots.locator(".akra-lent").evaluateAll((lists) => lists.map((list) => list.querySelectorAll("[data-other]").length)), [2, 0]);
  await bots.first().getByText("잠긴 프로젝트에서 빌림").waitFor();
  await map.getByText("sample/mallang 개발 봇이 빌림").first().waitFor();
  await map.getByText("잠긴 프로젝트가 있습니다.").waitFor();
  await plain(/조각|토막|장부|색인|영수증|thread|turn:|repo-/);
  await fits();
  for (const name of ["맥락", "봇"]) await map.getByRole("heading", { name, exact: true, level: 2 }).waitFor();
  await map.getByText("작업이 끝나도 맥락은 프로젝트에 남습니다.", { exact: true }).waitFor();
  await map.getByText("작업이 끝나면 목록에서 사라집니다.", { exact: true }).waitFor();
  await shot("map-wide-light");
  passed("only the structure view shows bots, and it says what each one borrowed");

  // 어두운 테마와 좁은 창이다. 좁은 창에서도 모두 누를 수 있다.
  const dark = (on) => page.evaluate((theme) => { document.documentElement.dataset.theme = theme; }, on ? "dark" : "light");
  await dark(true);
  await shot("map-wide-dark");
  await at("akra-map-toggle").click();
  await shot("work-wide-dark");
  await resize(800, 600);
  await fits();
  await reads.last().locator("summary").click();
  await reads.last().getByText("주문서를 먼저 저장하고").waitFor();
  await fits();
  await shot("work-narrow-dark");
  await dark(false);
  await shot("work-narrow-light");
  await row("한 번에 8명").scrollIntoViewIfNeeded();
  await tool("한 번에 8명", "edit");
  await at("akra-edit").scrollIntoViewIfNeeded();
  await fits();
  await shot("edit-narrow-light");
  await at("akra-edit-cancel").click();
  await at("akra-map-toggle").click();
  await bots.first().getByText("키캡에서 빌림").waitFor();
  await fits();
  const headersFit = await map.locator("h2").evaluateAll(headings => headings.map(heading => {
    const description = heading.nextElementSibling;
    const scroll = heading.closest("section").querySelector(".akra-scroll");
    return description.getBoundingClientRect().top >= heading.getBoundingClientRect().bottom &&
      description.getBoundingClientRect().bottom <= scroll.getBoundingClientRect().top &&
      description.scrollWidth <= description.clientWidth + 1 && scroll.clientHeight > 0;
  }));
  assert.deepEqual(headersFit, [true, true], "both descriptions fit between their heading and scrollable list");
  await shot("map-narrow-light");
  await at("akra-map-toggle").click();
  await plain(/봇|토막|장부|색인|영수증|Codex|Claude|thread|turn:|repo-/);
  passed("a narrow window and both themes stay usable");

  // 고르지 않은 물음이 겹쳐도 새 물음의 단추는 누를 수 있다. 앞의 물음은 끝났다.
  await resize(1280, 800);
  said = [...said, line(15, "akra", "어느 쪽인가요?", { projectCandidates: candidates }), line(16, "akra", "어느 프로젝트를 말하나요?", { projectCandidates: candidates.slice(0, 2) })];
  changed("work");
  await page.locator('[data-said="16"]').waitFor();
  const closed = () => at("akra-candidates").getByRole("button").evaluateAll((buttons) => buttons.map((button) => button.disabled));
  assert.deepEqual(await closed(), [...Array(6).fill(true), false, false]);
  await shot("two-questions-wide-light");
  await at("akra-candidates").last().getByTestId("akra-project-mallang").click();
  await page.locator('[data-said="17"]').waitFor();
  assert.deepEqual(says.at(-1), { text: "말랭이 체험", workspace: "/fixture/talk", projectId: "mallang", questionNumber: 16 });
  assert.deepEqual(await closed(), Array(8).fill(true));
  passed("a pick answers its own question also when another question is open");

  // 다른 창에서 잠갔다. Gateway 가 알리지 않아도 이 창으로 돌아오면 고치던 글을 숨기고, 풀면 그대로 보인다.
  const back = () => page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await tool("한 번에 8명", "edit");
  await field.fill("잠그기 전에 쓰던 글");
  projects[1].project.locked = true;
  await back();
  await at("akra-edit").waitFor({ state: "detached" });
  const hiddenText = await page.content();
  for (const secret of ["잠그기 전에 쓰던 글", "말랭이 체험 맥락", "sample/mallang"]) assert.ok(!hiddenText.includes(secret), secret);
  await context.getByText("잠긴 프로젝트가 있습니다.").waitFor();
  assert.match(await at("akra-work-select").textContent(), /잠긴 프로젝트 · /);
  await at("akra-input").focus();
  projects[1].project.locked = false;
  await back();
  await field.waitFor();
  assert.equal(await field.inputValue(), "잠그기 전에 쓰던 글");
  assert.equal(await page.evaluate(() => document.activeElement.dataset.testid), "akra-input", "the returned field takes no focus");
  await at("akra-edit-cancel").click();
  passed("locking hides an open edit and keeps its text");

  // 지난 답을 빌려 기획한 뒤에 잠그거나, 목록을 다시 읽지 못했다. 봇은 답을 풀어 쓰므로 봇이 쓴 부품을 통째로 가린다.
  const copy = "내 컴퓨터에만 남긴다", sheet = at("akra-sheet"), covered = "이전 답변을 표시할 수 없어 관련 내용도 숨겼습니다.";
  const planned = structuredClone(view);
  planned.work.chunks[0].title = copy;
  planned.work.decisions[0] = { ...planned.work.decisions[0], ask: "어디에 두나요?", answer: "샘플은 로컬에 둔다.", by: "past", borrowed: { pieceId: "k-pay", projectId: "keycap" } };
  const decided = { kind: "decision", decisionId: planned.work.decisions[0].id };
  planned.work.sheet = [
    { id: "written", title: copy, folded: false, body: { kind: "text", text: copy } },
    { id: "made", title: null, folded: false, body: { kind: "list", rows: [{ kind: "chunk", chunkId: planned.work.chunks[0].id }] } },
    { id: "past", title: "지난 기획에서 확인한 물음", folded: false, body: { kind: "facts", rows: [decided, { kind: "value", name: "이번에는 아님", value: copy, source: "", mark: null }] } },
  ];
  planned.pastProjects = Object.fromEntries(["written", "past", planned.work.chunks[0].id, decided.decisionId].map((id) => [id, ["keycap"]]));
  works = [planned];
  said = [...said, line(said.at(-1).number + 1, "akra", "지난 답으로 채웠습니다.", { workId: planned.work.id })];
  changed("work");
  await sheet.getByText("샘플은 로컬에 둔다.").waitFor();
  assert.equal((await sheet.innerText()).split(copy).length - 1, 4);
  await shot("past-shown");
  for (const [name, hide, restore] of [
    ["locked", () => { projects[0].project.locked = true; }, () => { projects[0].project.locked = false; }],
    ["list-failed", () => { listFails = true; }, () => { listFails = false; }],
  ]) {
    hide();
    await back();
    await sheet.getByText(covered).first().waitFor();
    assert.equal(await sheet.getByText(covered).count(), 2, name);
    await sheet.getByText("숨긴 질문").waitFor();
    await shot(`past-${name}`);
    await at("akra-map-toggle").click();
    await bots.first().waitFor();
    const all = await page.content();
    for (const secret of [copy, "어디에 두나요?", "샘플은 로컬에 둔다."]) assert.ok(!all.includes(secret), `${name}: ${secret}`);
    await at("akra-map-toggle").click();
    restore();
    await back();
    await sheet.getByText("샘플은 로컬에 둔다.").waitFor();
    assert.equal((await sheet.innerText()).split(copy).length - 1, 4, name);
  }
  passed("a part that a bot wrote from a past answer is hidden while that answer cannot be shown");

  // 새로 접속했다. 첫 목록이 오기 전이거나 읽지 못했으면 일의 이름을 보이지 않는다. 그 사이에 잠갔을 수 있다.
  const reopen = async () => { gateway.disconnectClients(); await at("akra-open").waitFor({ state: "hidden" }); await open(); };
  const named = async (text) => {
    await sheet.getByText(text, { exact: true }).waitFor();
    assert.equal((await page.content()).includes("sample/mallang"), text === "sample/mallang", text);
  };
  const late = async () => {
    let answer;
    statusAfter = new Promise((done) => { answer = done; });
    await reopen();
    await named("프로젝트 확인 중");
    statusAfter = undefined;
    answer();
  };
  await named("sample/mallang");
  projects[1].project.locked = true;
  await late();
  await named("잠긴 프로젝트");
  listFails = true;
  await reopen();
  await named("프로젝트 확인 중");
  await shot("name-unknown");
  listFails = false;
  projects[1].project.locked = false;
  await back();
  await named("sample/mallang");
  // 읽는 동안 잠갔다. 잠그기 전에 시작한 읽기의 답이 늦게 와도 이름이 한 번도 다시 보이지 않는다.
  const holdList = async (start) => {
    let answer;
    const before = asked.length;
    listAfter = new Promise((done) => { answer = done; });
    await start();
    for (let i = 0; i < 200 && !asked.slice(before).some((each) => each.method === "akra/project/list"); i += 1) await page.waitForTimeout(20);
    assert.ok(asked.slice(before).some((each) => each.method === "akra/project/list"));
    return answer;
  };
  // 옛 Gateway 의 알림은 무엇이 바뀌었는지 말하지 않는다. 지금의 Gateway 는 잠금이 바뀐 수를 말한다.
  for (const [locked, unlocked] of [[{}, {}], [{ lockChanges: 1 }, { lockChanges: 2 }]]) {
    const quoted = "8명까지 받습니다.";
    const borrowed = "키캡에서 정한 결제 방식도 함께 보고 시작했습니다.";
    await page.locator('[data-said="12"]').filter({ hasText: quoted }).waitFor();
    const answerOld = await holdList(back);
    projects[1].project.locked = true;
    changed("project", locked);
    await named("프로젝트 확인 중");
    const assertContextHidden = async () => {
      const html = await workspace.evaluate((node) => node.outerHTML);
      for (const secret of ["말랭이 체험 맥락", "예약 페이지까지 됨. 결제는 없음", quoted, borrowed]) {
        assert.ok(!html.includes(secret), `a delayed list must hide the earlier quote and the context panel: ${secret}`);
      }
    };
    await assertContextHidden();
    await page.evaluate(() => {
      globalThis.namedAgain = 0;
      globalThis.watching = new MutationObserver(() => { if (document.documentElement.outerHTML.includes("sample/mallang")) globalThis.namedAgain += 1; });
      globalThis.watching.observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true });
    });
    const answerNew = await holdList(answerOld);
    changed("project", locked);
    await page.waitForTimeout(200);
    await named("프로젝트 확인 중");
    await assertContextHidden();
    listAfter = undefined;
    answerNew();
    await named("잠긴 프로젝트");
    await assertContextHidden();
    assert.equal(await page.evaluate(() => { globalThis.watching.disconnect(); return globalThis.namedAgain; }), 0, "the late answer never names the work again");
    projects[1].project.locked = false;
    changed("project", unlocked);
    await named("sample/mallang");
  }
  // 지난 대화를 모으는 동안에는 알림이 이어 온다. 이름도 물음의 단추도 한 번도 사라지지 않는다.
  const asking = structuredClone(planned);
  asking.work.questions = [{ id: "q-past", decisionId: decided.decisionId, text: "후기를 어디에 보일까요?", options: [{ id: "below", label: "체험 소개 바로 아래" }] }];
  works = [asking];
  changed("work");
  await at("akra-pick-below").waitFor();
  await page.evaluate(() => {
    globalThis.gone = 0;
    globalThis.watching = new MutationObserver(() => {
      if (!document.querySelector("[data-testid=akra-pick-below]") || !document.querySelector("[data-testid=akra-sheet]").textContent.includes("sample/mallang")) globalThis.gone += 1;
    });
    globalThis.watching.observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true });
  });
  const lists = () => asked.filter((each) => each.method === "akra/project/list").length;
  const readBefore = lists();
  pieces = [...pieces, piece("m-new", "mallang", "fact", "모으는 동안 새로 온 맥락", "said", "1", day(1, 9))];
  for (let notice = 0; notice < 10; notice += 1) { changed("project", { lockChanges: 2 }); await page.waitForTimeout(40); }
  await row("모으는 동안 새로 온 맥락").waitFor();
  assert.ok(lists() - readBefore > 1, "the list is read again behind the screen");
  assert.equal(await page.evaluate(() => { globalThis.watching.disconnect(); return globalThis.gone; }), 0, "nothing disappears while conversations are read");
  works = [planned];
  changed("work");
  enabled = false;
  await late();
  await named("sample/mallang");
  assert.equal(await at("akra-map-toggle").count(), 0);
  enabled = true;
  await back();
  await at("akra-map-toggle").waitFor();
  passed("a work is named only after the first list says that its project is open, or that context is off");

  // 지난 대화가 없는 새 저장소의 일이다. 목록에 없지만 Gateway 가 새 것이라고 하면 이름이 보인다. worktree 는 그렇게 말하지 않는다.
  const inFolder = (folder) => { const view = structuredClone(planned); view.work.repository.workspace = folder; works = [view]; changed("work"); };
  fresh = ["C:/fixture/new"];
  inFolder("C:/fixture/new-worktree");
  await named("프로젝트 이름 미확인");
  inFolder("C:/fixture/new");
  await named("sample/mallang");
  await shot("name-new");
  // 첫 대화가 생긴 뒤에 잠갔다. 화면은 목록을 다시 읽기 전에 이름을 가린다.
  fresh = [];
  projects.push({ project: { ...projects[1].project, id: "new", name: "새 가게", places: [{ kind: "folder", path: "C:\\fixture\\new" }], locked: true }, talks: 1 });
  const answerLock = await holdList(async () => changed("project", { lockChanges: 3 }));
  await named("프로젝트 확인 중");
  listAfter = undefined;
  answerLock();
  await named("잠긴 프로젝트");
  // 잊으면 목록에도 없고 새 것도 아니다.
  projects.pop();
  changed("project", { lockChanges: 4 });
  await named("프로젝트 이름 미확인");
  works = [planned];
  changed("work");
  await named("sample/mallang");
  passed("a new repository is named although it is not on the list, until it is locked or forgotten");

  // 끄면 저절로 사라진다. 다시 접속해도 고치던 글은 남는다.
  await tool("한 번에 8명", "edit");
  await field.fill("한 번에 10명까지 받는다");
  await reopen();
  assert.equal(await field.inputValue(), "한 번에 10명까지 받는다");
  await at("akra-edit-cancel").click();
  enabled = false;
  works = [];
  said = said.slice(0, 8);
  changed("project");
  await at("akra-map-toggle").waitFor({ state: "detached" });
  assert.doesNotMatch(await workspace.evaluate((box) => box.outerHTML), /akra-(read|candidates|map|context|piece)|구조 보기/);
  passed("turning it off removes the context again");

  assert.deepEqual(errors, []);
  await hidden.assertHidden("end");
} finally {
  if (app) await closeApp(app);
  await gateway.close();
  await rm(profile, { force: true, recursive: true });
}
