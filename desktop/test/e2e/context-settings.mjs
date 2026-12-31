// 화면 시험: 설정에서 프로젝트 맥락을 켜고, 잠그고, 잊는다 (plan 65 V2, #4589). 숨긴 제품 창이 가짜 Gateway 에 묻는다.
// Claude Code 대화는 무엇을 읽는지 보고 답한 뒤에만 읽게 한다 (#4585).
// 프로젝트 300개와 대화 수는 모두 지어낸 것이다. 턴과 모델 요청을 보내지 않는다.
import assert from "node:assert/strict";
import { mkdir, mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

import { _electron as electron } from "playwright-core";

import * as fake from "../fake-gateway/fakeGateway.ts";
import { closeApp } from "./fixtures/closeApp.mjs";
import { drawAlways, observeHiddenWindow } from "./fixtures/hiddenWindow.mjs";

const root = resolve(import.meta.dirname, "../..");
const output = process.env.AKRA_E2E_ARTIFACT_DIR ?? join(root, "test-results/context-settings");
await mkdir(output, { recursive: true });
const profile = await mkdtemp(join(tmpdir(), "akra-context-settings-"));

const GROUPS = { ko: ["달여울", "솔구름", "유리산"], en: ["Moonford", "Pinecloud", "Glasshill"] };
const NAMES = { ko: ["그림 일기", "산책 지도", "가계부", "꽃집 예약"], en: ["Sketchbook", "Walking map", "Budget", "Flower orders"] };
const listed = (id, name, talks, extra = {}) => ({ project: { id, name, aliases: [], places: [{ kind: "folder", path: `/fixture/${id}` }], locked: false, generation: 1, ...extra }, talks });
/** 300개이다. 끝의 둘은 폴더의 이름이 같고, 셋째는 어느 저장소의 것인지 몰라 처음부터 잠겨 있다. */
const sampleProjects = (language) => [
  ...Array.from({ length: 298 }, (_, index) => listed(`p-${index}`, `${GROUPS[language][Math.floor(index / 100)]} ${NAMES[language][index % 4]} ${index}`, index % 5 + 1, { locked: index === 2 })).map((each, index) => index === 2 ? { ...each, repositoryUnclear: true } : each),
  listed("p-same-1", "workshop", 2), listed("p-same-2", "workshop", 2),
];
const totalOf = (projects) => projects.reduce((sum, each) => sum + each.talks, 0);

/** `support`: 맥락을 모르는 Gateway, 답하지 않는 Gateway, 아는 Gateway 이다. */
let support = "unknown", enabled = false, projects = [], forgotten = [], progress, refuse, hold;
/** Claude Code 를 읽어도 된다는 답이다. 없으면 그 대화를 모르는 Gateway 이다. */
let claude;
const hosts = [];
const CLAUDE_ONLY = "p-claude";
const status = () => ({ enabled, progress, ...(claude !== undefined && { claudeTalks: claude }) });
let asked = [];
const stale = { error: { code: -32000, message: "project_context_stale" } };
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.BASIC_RECORDING], {
  projectContext: true,
  hosts,
  appServer: (method, _params, _id, host) => host === "claude" && method === "thread/list" ? { result: { data: [], nextCursor: null } } : undefined,
  onRequest(method) { if (/^turn\/|^akra\/dots\/(send|throw)$|^akra\/project\/(find|lend|piece)/.test(method)) throw new Error(method); },
  // 설정 뒤의 Akra 화면은 작업에 답하는 Gateway 에서만 있다.
  work(method) { assert.equal(method, "akra/work/read"); return { result: { answering: true, works: [], said: [] } }; },
  projectReply(method, params) {
    const name = method.slice("akra/project/".length);
    // 검색 모델은 `context-model.mjs` 가 본다. 여기서는 모르는 Gateway 이다.
    if (name === "model") return { error: { code: -32601, message: "unknown gateway method" } };
    asked.push({ name, params });
    if (support === "unknown") return { error: { code: -32601, message: "unknown gateway method" } };
    if (support === "silent") return { result: {}, replyAfter: new Promise(() => {}) };
    const replyAfter = name === "status" || name === "list" ? undefined : hold;
    const answer = () => {
      if (name === "status") return { result: status() };
      if (name === "list") return { result: { projects, pieces: [], ...(forgotten.length > 0 && { forgottenFolders: forgotten }) } };
      if (refuse) { const error = refuse; refuse = undefined; return error; }
      if (name === "configure") {
        if (!params.lockedProjects.every((id) => projects.some((each) => each.project.id === id))) return stale;
        projects = projects.map((each) => params.lockedProjects.includes(each.project.id) ? { ...each, project: { ...each.project, locked: true } } : each);
        enabled = params.enabled;
        if (enabled) progress = { ...progress, totalTalks: totalOf(projects) };
        else claude &&= false;
        return { result: status() };
      }
      if (name === "claude") {
        // 켜기 전에는 답한 동안에만 보인다. 켠 뒤에는 잠근 채로 더하고, 그만 읽어도 목록에 남는다.
        claude = params.read;
        const others = projects.filter((each) => each.project.id !== CLAUDE_ONLY);
        if (claude && others.length === projects.length) projects = [...projects, listed(CLAUDE_ONLY, "claude-only", 4, { locked: enabled })];
        if (!claude && !enabled) projects = others;
        progress = { ...progress, totalTalks: totalOf(projects) };
        // 진짜 Gateway 처럼 다른 창에도 알린다.
        setImmediate(() => gateway.sendAppServerNotification("akra/project/changed", {}));
        return { result: status() };
      }
      if (name === "reading") { progress = { ...progress, state: params.reading ? "reading" : "stopped" }; return { result: status() }; }
      if (name === "index/clear") { progress = { state: "stopped", readTalks: 0, failedTalks: 0, totalTalks: progress.totalTalks }; return { result: status() }; }
      const found = projects.find((each) => each.project.id === params.projectId);
      if (found?.project.generation !== params.expectedGeneration) return stale;
      if (name === "lock") { found.project = { ...found.project, locked: params.locked }; return { result: found.project }; }
      assert.equal(name, "forget");
      projects = projects.filter((each) => each !== found);
      forgotten = [...forgotten, found.project.places[0].path];
      progress = { ...progress, readTalks: progress.readTalks - found.talks, totalTalks: totalOf(projects) };
      return { result: { projectId: params.projectId, generation: params.expectedGeneration + 1, sourceIds: [] } };
    };
    return { ...answer(), ...(replyAfter && { replyAfter }) };
  },
});
const reset = (language) => {
  support = "ok"; enabled = false; projects = sampleProjects(language); forgotten = []; refuse = hold = claude = undefined; asked = [];
  progress = { state: "reading", readTalks: 0, failedTalks: 0, totalTalks: 0 };
};
const sent = (name) => asked.filter((each) => each.name === name).map((each) => each.params);
/** 답을 붙들어 둔다. 돌려준 함수를 부르면 답이 간다. */
const holdReplies = () => { let release; hold = new Promise((done) => { release = done; }); return () => { hold = undefined; release(); }; };

let app, page, hidden, errors;
const passed = (name) => console.log("PASS " + name);
const at = (id) => page.getByTestId(id);
const until = async (condition, what) => { for (let i = 0; i < 200 && !await condition(); i += 1) await page.waitForTimeout(25); assert.ok(await condition(), what); };
const place = () => at("settings-row-project-context");
/** 까닭이 함께 보이는 줄의 이름이다. */
const unclear = () => at("context-project").filter({ hasText: "어느 저장소의 대화인지 알 수 없어서 잠가 두었습니다." }).locator(".context-name").evaluateAll((names) => names.map((name) => name.firstChild.textContent));
const stateIs = (text) => at("context-state").filter({ hasText: text }).waitFor();
const focused = (id) => until(() => page.evaluate((id) => document.activeElement?.dataset.testid === id, id), `focus on ${id}`);
const open = async () => { await at("settings-open").click(); await at("settings-nav-chat").click(); };
const close = async () => { await page.keyboard.press("Escape"); await at("settings").waitFor({ state: "detached" }); };
const rowIds = () => page.locator('[data-testid^="settings-row-"]').evaluateAll((rows) => rows.map((row) => row.dataset.testid));
const answerConfirm = async (accept) => { const buttons = at("confirm").getByRole("button"); await (accept ? buttons.last() : buttons.first()).click(); await at("confirm").waitFor({ state: "detached" }); };
const resize = async (width, height) => {
  await hidden.window.evaluate((window, size) => window.setSize(...size), [width, height]);
  await page.waitForFunction((width) => Math.abs(innerWidth - width) < 20, width);
};
const theme = (name) => page.evaluate((name) => { document.documentElement.dataset.theme = name; }, name);
/** 좌우로 넘치는 것이 없다. */
const fits = async () => assert.deepEqual(await place().evaluate((box) => {
  const edge = box.getBoundingClientRect();
  return [...box.querySelectorAll("*")].filter((node) => { const own = node.getBoundingClientRect(); return own.width > 0 && (own.left < edge.left - 1 || own.right > edge.right + 1); }).map((node) => node.outerHTML.slice(0, 120));
}), []);
/** 안쪽의 이름을 보이지 않는다. */
const plain = async () => assert.doesNotMatch(await place().innerText(), /색인|조각|장부|토막|Gateway|index\b|ledger|project_context|generation|null|undefined/);
const shot = async (name) => {
  await plain();
  await fits();
  if (await at("confirm").count() === 0) await place().evaluate((box) => box.scrollIntoView({ block: "start" }));
  await page.evaluate(() => {
    const dot = Object.assign(document.createElement("i"), { id: "test-paint" });
    dot.style.cssText = "position:fixed;right:0;bottom:0;width:1px;height:1px";
    document.querySelector(".settings-modal").append(dot);
    dot.animate([{ background: "#7771" }, { background: "#7772" }], { duration: 100, iterations: Infinity });
  });
  await page.waitForTimeout(200);
  await hidden.captureViewport({ path: join(output, `${name}.png`), stage: name });
  await page.evaluate(() => document.getElementById("test-paint").remove());
};
const launch = async (language) => {
  const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: profile, AKRA_HOME: profile, AKRA_DESKTOP_LANGUAGE: language };
  delete env.ELECTRON_RUN_AS_NODE;
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, "--force-device-scale-factor=1", ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  errors = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  hidden = await observeHiddenWindow(app, page);
  await drawAlways(app);
  await resize(1280, 800);
  await theme("light");
  await at("settings-open").waitFor({ timeout: 30_000 });
};
/** 설정의 "Claude Code 대화" 이다. */
const showClaude = async (on) => {
  await at("settings-nav-connect").click();
  await at("settings-row-remote-write-claude").getByRole("checkbox").setChecked(on);
  await at("settings-nav-chat").click();
};
const quit = async () => { assert.deepEqual(errors, []); await hidden.assertHidden("end"); const own = app; app = undefined; await closeApp(own); };

try {
  await launch("ko");

  // 맥락을 모르거나 답하지 않는 Gateway 에서는 설정 창이 앞과 같다.
  await until(() => asked.length > 0, "a connection asks once whether an answer about Claude Code must be taken back");
  asked = [];
  await open();
  await until(() => asked.length > 0, "the status is asked");
  await page.waitForTimeout(200);
  const usual = await rowIds();
  assert.equal(await page.getByText("맥락").count(), 0);
  assert.deepEqual(asked.map((each) => each.name), ["status"]);
  await close();
  support = "silent"; asked = [];
  await open();
  await until(() => asked.length > 0, "the status is asked again");
  await page.waitForTimeout(200);
  assert.deepEqual(await rowIds(), usual);
  await close();
  passed("an unknown or silent Gateway leaves the settings as they are");

  // 켜기 전: 무엇을 읽고 어디에 두는지 보인다. 아직 목록도 읽지 않는다.
  reset("ko");
  await open();
  await stateIs("꺼짐");
  assert.deepEqual((await rowIds()).filter((id) => id !== "settings-row-project-context"), usual);
  await place().getByText("Codex에서 나눈 대화를 읽고, 검색용 사본을 이 컴퓨터에만 저장합니다.").waitFor();
  assert.deepEqual([...new Set(asked.map((each) => each.name))], ["status"]);
  await shot("ko-wide-light-1-off");
  await at("context-begin").click();
  await at("context-all").filter({ hasText: "전체 300" }).waitFor();
  await focused("context-search");
  assert.equal(await at("context-lock-p-2").isDisabled(), true);
  await place().getByText("이미 잠긴 프로젝트는 맥락을 켠 뒤에 풀 수 있습니다.").waitFor();
  assert.deepEqual(await unclear(), ["달여울 가계부 2"]);
  await at("context-search").fill("유리산꽃집 예약 203");
  assert.equal(await at("context-project").count(), 1);
  await at("context-lock-p-203").check();
  await at("context-search").fill("workshop");
  await place().getByText("/fixture/p-same-1").waitFor();
  await at("context-lock-p-same-1").check();
  await at("context-search").fill("달여울 그림 일기 1");
  await at("context-pick-all").click();
  await at("context-pick-all").filter({ hasText: "모두 풀기" }).waitFor();
  await at("context-search").fill("");
  const chosen = await at("context-picked").innerText();
  assert.match(chosen, /^잠글 프로젝트 \d+개$/);
  await shot("ko-wide-light-2-choose");
  assert.equal(sent("configure").length, 0);
  // 설정에서 다른 항목을 찾아도 고른 것이 남는다.
  await at("settings-search").fill("테마");
  await place().waitFor({ state: "detached" });
  await at("settings-search").fill("");
  assert.equal(await at("context-picked").innerText(), chosen);
  passed("the projects and their conversations are shown before anything is sent");

  // 그 사이 목록이 바뀌었다. 아직 꺼져 있고, 남아 있는 프로젝트의 고른 것은 남는다.
  projects = projects.filter((each) => each.project.id !== "p-203");
  await at("context-turn-on").click();
  await at("context-note").getByText("아직 켜지 않았습니다").waitFor();
  await stateIs("꺼짐");
  assert.equal(enabled, false);
  await at("context-all").filter({ hasText: "전체 299" }).waitFor();
  assert.equal(await at("context-picked").innerText(), `잠글 프로젝트 ${Number(chosen.match(/\d+/)[0]) - 1}개`);
  assert.equal(await at("context-lock-p-same-1").isChecked(), true);
  await shot("ko-wide-light-3-list-changed");
  refuse = { error: { code: -32000, message: "project_list_unavailable" } };
  await at("context-turn-on").click();
  await at("context-note").getByText("대화 목록을 읽지 못해서 바꾸지 않았습니다.").waitFor();
  await stateIs("꺼짐");
  refuse = { error: { code: -32603, message: "project storage error" } };
  await at("context-turn-on").click();
  await at("context-note").getByText("맥락을 켜지 못했습니다. 아직 꺼져 있습니다.").waitFor();
  await stateIs("꺼짐");
  assert.equal(await at("context-reading").count(), 0);
  passed("a refused or failed request never says that context is on, and keeps the choices");

  // 답이 오기 전에는 켜졌다고 하지 않고, 겹쳐 눌러도 한 번만 보낸다.
  const before = sent("configure").length;
  let release = holdReplies();
  await at("context-turn-on").dblclick();
  await at("context-turn-on").filter({ hasText: "켜는 중…" }).waitFor();
  await page.waitForTimeout(100);
  assert.match(await at("context-state").innerText(), /꺼짐/);
  assert.equal(await at("context-reading").count(), 0);
  progress = { ...progress, readTalks: 360 };
  release();
  await stateIs("켜짐");
  assert.equal(sent("configure").length, before + 1);
  assert.ok(sent("configure").at(-1).lockedProjects.includes("p-same-1") && !sent("configure").at(-1).lockedProjects.includes("p-2"), "only new locks are sent, at once");
  await at("context-count").filter({ hasText: `대화 ${totalOf(projects)}개 중 360개 읽음` }).waitFor();
  await shot("ko-wide-light-4-reading");
  passed("it is on only after the answer, and one request carries every lock");

  // 알림이 없어도 수가 바뀐다. 읽지 못한 수도 보인다.
  asked = [];
  progress = { ...progress, readTalks: 500, failedTalks: 3 };
  await at("context-count").filter({ hasText: "500개 읽음" }).waitFor();
  assert.ok(asked.length <= 2 && asked.every((each) => each.name === "status"), "only the count is read again, slowly");
  await at("context-failed").getByText("읽지 못한 대화 3개").waitFor();
  await at("context-read").filter({ hasText: "잠시 멈추기" }).click();
  await at("context-reading").getByText("잠시 멈춤", { exact: true }).waitFor();
  await focused("context-read");
  await at("context-read").filter({ hasText: "이어서 읽기" }).click();
  await until(() => sent("reading").length === 2);
  progress = { ...progress, state: "done", readTalks: progress.totalTalks - 3 };
  gateway.sendAppServerNotification("akra/project/changed", {});
  await at("context-reading").getByText("대화 3개를 열지 못했습니다.").waitFor();
  await shot("ko-wide-light-5-some-failed");
  await at("context-read").filter({ hasText: "다시 시도" }).click();
  await at("context-reading").getByText("읽지 못한 대화 3개를 다시 읽고 있습니다.").waitFor();
  progress = { ...progress, state: "done", readTalks: progress.totalTalks, failedTalks: 0 };
  gateway.sendAppServerNotification("akra/project/changed", {});
  await at("context-reading").getByText("다 읽음").waitFor();
  assert.deepEqual(sent("reading"), [{ reading: false }, { reading: true }, { reading: true }]);
  passed("the read, total and unread counts follow the Gateway with and without a notification");

  // 잠그기와 풀기. 답이 온 뒤에만 바뀌고, 사라진 줄의 옆에서 키보드가 이어진다.
  release = holdReplies();
  await at("context-lock-p-0").dblclick();
  await page.waitForTimeout(100);
  assert.equal(await at("context-lock-p-0").innerText(), "잠그기");
  release();
  await at("context-lock-p-0").filter({ hasText: "잠금 풀기" }).waitFor();
  assert.deepEqual(sent("lock"), [{ projectId: "p-0", locked: true, expectedGeneration: 1 }]);
  await at("context-locked").click();
  await at("context-lock-p-0").press("Enter");
  await at("context-lock-p-0").waitFor({ state: "detached" });
  await focused("context-lock-p-2");
  assert.deepEqual(await unclear(), ["달여울 가계부 2"]);
  await at("context-lock-p-2").press("Enter");
  await until(() => projects[2].project.locked === false, "a project that was locked before can be unlocked here");
  await at("context-all").click();
  await at("context-lock-p-2").waitFor();
  assert.deepEqual(await unclear(), []);
  refuse = stale;
  await at("context-lock-p-1").click();
  await at("context-note").getByText("바꾸지 않았습니다").waitFor();
  assert.equal(await at("context-lock-p-1").innerText(), "잠그기");
  passed("a lock changes after its answer, once, and a refusal leaves it as it was");

  // 잊기는 무엇이 지워지고 남는지 보인 뒤에만 보낸다.
  await at("context-forget-p-1").press("Enter");
  const question = await at("confirm").innerText();
  for (const part of ["달여울 산책 지도 1", "지우는 것: 대화 2개에서 저장한 말과 검색용 사본, 정한 내용", "남는 것: 원본 대화와 파일", "새 대화까지 다시 읽지 않습니다", "되돌릴 수 없습니다"]) assert.ok(question.includes(part), part);
  await shot("ko-wide-light-6-forget");
  await page.keyboard.press("Escape");
  await at("confirm").waitFor({ state: "detached" });
  await focused("context-forget-p-1");
  assert.equal(sent("forget").length, 0);
  await at("context-forget-p-1").click();
  await answerConfirm(true);
  await at("context-forget-p-1").waitFor({ state: "detached" });
  await at("context-note").getByText("맥락을 지웠습니다").waitFor();
  assert.deepEqual(sent("forget"), [{ projectId: "p-1", expectedGeneration: 1 }]);
  await focused("context-lock-p-2");
  passed("forgetting is sent only after the person saw what is deleted and what stays");

  // 잊은 폴더는 목록의 끝에 까닭과 함께 남는다 (#4714). 찾을 수 있고, 잠긴 것만 볼 때는 없다.
  const left = at("context-forgotten").filter({ hasText: "이 폴더는 잊은 프로젝트라서 지난 대화를 모으지 않습니다." });
  await left.getByText("/fixture/p-1", { exact: true }).waitFor();
  assert.equal(await left.locator("button").count(), 0);
  await at("context-search").fill("p-1");
  await place().getByText("검색 결과 1개").waitFor();
  assert.equal(await left.count(), 1);
  await shot("ko-wide-light-6-forgotten-folder");
  await at("context-locked").click();
  await place().getByText("일치하는 프로젝트가 없습니다.").waitFor();
  assert.equal(await left.count(), 0);
  await at("context-all").click();
  await at("context-search").fill("");
  await at("context-lock-p-2").waitFor();
  passed("a forgotten folder stays in the list with the reason");

  // 검색용 사본만 지운다.
  await at("context-clear").click();
  assert.match(await at("confirm").innerText(), /남는 것: 원본 대화, 정한 내용, 다른 일에 쓴 기록, 잠금/);
  await answerConfirm(false);
  assert.equal(sent("index/clear").length, 0);
  await at("context-clear").click();
  await answerConfirm(true);
  await at("context-reading").getByText("읽은 대화 없음").waitFor();
  await at("context-note").getByText("정한 내용은 남아 있습니다").waitFor();
  assert.deepEqual(sent("index/clear"), [{ projectId: null }]);
  await shot("ko-wide-light-7-copy-deleted");
  await at("context-read").filter({ hasText: "다시 읽기" }).click();
  await at("context-reading").getByText("읽는 중", { exact: true }).waitFor();
  passed("deleting only the searchable copy says that decisions stay");

  // 첫 대화를 읽다가 멈추거나 열지 못하면 읽은 수는 0이지만 읽던 데까지의 사본이 있다. 그때도 지울 수 있다.
  progress = { ...progress, state: "done", readTalks: 0, failedTalks: progress.totalTalks };
  gateway.sendAppServerNotification("akra/project/changed", {});
  await at("context-read").filter({ hasText: "다시 시도" }).waitFor();
  assert.equal(await at("context-clear").isEnabled(), true);
  progress = { ...progress, state: "reading", failedTalks: 0 };
  gateway.sendAppServerNotification("akra/project/changed", {});
  await at("context-read").filter({ hasText: "잠시 멈추기" }).click();
  await at("context-read").filter({ hasText: "다시 읽기" }).waitFor();
  assert.match(await at("context-count").innerText(), / 0개 읽음/);
  await at("context-clear").click();
  await answerConfirm(true);
  await until(() => sent("index/clear").length === 2, "a partly read conversation can be deleted");
  await at("context-read").filter({ hasText: "다시 읽기" }).click();
  await at("context-read").filter({ hasText: "잠시 멈추기" }).waitFor();
  passed("a copy of a partly read conversation can be deleted too");

  // 창을 닫은 뒤나 접속이 바뀐 뒤에 온 답은 새 화면을 바꾸지 않는다.
  release = holdReplies();
  await at("context-forget-p-3").click();
  await answerConfirm(true);
  await place().getByText("잊는 중…").waitFor();
  await close();
  await open();
  await stateIs("켜짐");
  release();
  await page.waitForTimeout(200);
  assert.equal(await at("context-note").count(), 0);
  release = holdReplies();
  await at("context-lock-p-4").click();
  asked = [];
  gateway.disconnectClients();
  await until(() => sent("list").length > 0, "a new connection reads again");
  release();
  await stateIs("켜짐");
  await page.waitForTimeout(200);
  assert.deepEqual([await at("context-note").count(), sent("lock").length], [0, 0]);
  passed("an answer after closing or reconnecting does not change the new screen");

  // 설정을 닫으면 뒤의 Akra 화면이 잠금과 잊은 것을 다시 읽는다.
  asked = [];
  await close();
  await until(() => sent("list").length > 0, "the Akra screen behind the settings reads the new locks");
  await open();
  await stateIs("켜짐");
  passed("closing the settings refreshes the Akra screen behind it");

  // 끄기는 저장한 것을 지우지 않는다.
  progress = { ...progress, state: "stopped", readTalks: 200 };
  await at("context-turn-off").click();
  assert.match(await at("confirm").innerText(), /이미 저장한 내용과 잠금은 그대로입니다/);
  await answerConfirm(true);
  await stateIs("꺼짐");
  await place().getByText("저장한 내용과 잠금은 그대로입니다").waitFor();
  await focused("context-begin");
  assert.deepEqual(sent("configure").at(-1), { enabled: false, lockedProjects: [] });
  await at("context-begin").click();
  assert.equal(await at("context-lock-p-same-1").isDisabled(), true);
  await place().getByText("이미 잠김").first().waitFor();
  await at("context-cancel").click();
  await at("context-begin").waitFor();
  passed("turning off keeps what was saved, and old locks are shown as locked");

  // Claude Code 대화이다. 앞의 Gateway 는 그것을 모르므로 묻지 않았다. 아는 Gateway 라도 "Claude Code 대화" 를 켠 사람에게만 묻는다.
  assert.equal(await at("context-claude").count(), 0);
  await close();
  claude = false; hosts.push("claude"); asked = [];
  gateway.disconnectClients();
  await until(() => asked.length > 0, "the new connection asks the status");
  await open();
  await at("context-begin").click();
  await at("context-all").filter({ hasText: "전체 297" }).waitFor();
  assert.equal(await at("context-claude").count(), 0);
  await showClaude(true);
  assert.equal(await at("context-claude").isChecked(), false);
  for (const part of ["터미널에서 한 것까지 읽고", "검색용 사본을 이 컴퓨터에만 저장합니다", "답을 만드는 Codex에도 보냅니다"]) assert.ok((await page.locator("#context-claude-hint").innerText()).includes(part), part);
  await shot("ko-wide-light-8-claude-ask");
  assert.equal(sent("claude").length, 0);
  await at("context-claude").click();
  await at("context-all").filter({ hasText: "전체 298" }).waitFor();
  assert.equal(await at("context-claude").isChecked(), true);
  await at("context-search").fill("claude-only");
  await at(`context-lock-${CLAUDE_ONLY}`).check();
  await place().getByText("Codex와 Claude Code에서 나눈 대화를 읽고").waitFor();
  await shot("ko-wide-light-9-claude-projects");
  await at("context-cancel").click();
  await at("context-begin").waitFor();
  assert.deepEqual([sent("claude"), sent("configure"), claude], [[{ read: true }, { read: false }], [], false]);
  // 취소하지 않고 닫아도 거둔다.
  await at("context-begin").click();
  await at("context-claude").click();
  await at("context-all").filter({ hasText: "전체 298" }).waitFor();
  await close();
  await until(() => sent("claude").length === 4 && claude === false, "closing the settings takes the answer back");
  await open();
  passed("Claude Code projects can be locked before anything is on, and cancelling takes the answer back");

  await at("context-begin").click();
  await at("context-claude").click();
  await at("context-all").filter({ hasText: "전체 298" }).waitFor();
  await at("context-search").fill("claude-only");
  await at(`context-lock-${CLAUDE_ONLY}`).check();
  await at("context-turn-on").click();
  await stateIs("켜짐");
  assert.deepEqual(sent("configure"), [{ enabled: true, lockedProjects: [CLAUDE_ONLY] }]);
  await place().getByText("Claude Code 대화도 읽습니다.").waitFor();
  await shot("ko-wide-light-10-claude-on");
  await at("context-claude").click();
  await at("context-note").getByText("이미 읽은 말은 계속 찾을 수 있습니다").waitFor();
  await place().getByText("Claude Code 대화는 읽지 않습니다.").waitFor();
  assert.equal(await at(`context-forget-${CLAUDE_ONLY}`).count(), 1, "a project that was read can still be forgotten");
  await shot("ko-wide-light-11-claude-stopped");
  asked = [];
  await at("context-claude").click();
  const claudeQuestion = await at("confirm").innerText();
  for (const part of ["터미널에서 한 것까지 읽고", "답을 만드는 Codex에도 보냅니다", "잠근 채로 더합니다"]) assert.ok(claudeQuestion.includes(part), part);
  await shot("ko-wide-light-12-claude-confirm");
  await answerConfirm(false);
  assert.equal(sent("claude").length, 0);
  release = holdReplies();
  await at("context-claude").click();
  await answerConfirm(true);
  await at("context-claude").filter({ hasText: "바꾸는 중…" }).waitFor();
  await place().getByText("Claude Code 대화는 읽지 않습니다.").waitFor();
  release();
  await place().getByText("Claude Code 대화도 읽습니다.").waitFor();
  assert.deepEqual(sent("claude"), [{ read: true }]);
  passed("a person who already uses context is asked first, and can stop at any time");

  // "Claude Code 대화" 를 끄면 동의도 거둔다. 맥락은 그대로 켜져 있다.
  await showClaude(false);
  await until(() => sent("claude").length === 2, "turning Claude Code off takes the answer back");
  await until(async () => await at("context-claude").count() === 0, "nothing is asked while Claude Code is off");
  await stateIs("켜짐");
  claude = true; asked = [];
  gateway.disconnectClients();
  await until(() => sent("claude").length === 1, "an answer that stayed on the Gateway is taken back on the next connection");
  assert.deepEqual([sent("claude"), sent("configure"), enabled], [[{ read: false }], [], true]);
  await stateIs("켜짐");
  await showClaude(true);
  await at("context-claude").waitFor();
  await page.waitForTimeout(200);
  assert.deepEqual([sent("claude").length, claude], [1, false]);
  await at("context-turn-off").click();
  await answerConfirm(true);
  await stateIs("꺼짐");
  passed("turning Claude Code off stops the reading without turning context off, and turning it on asks again");

  // 어두운 테마와 좁은 창이다. 큰 글자에서도 넘치지 않는다.
  const narrow = async (language, words) => {
    forgotten = [`C:\\Users\\someone\\Documents\\${"a-long-folder-name-".repeat(6)}\\keepsake`];
    await theme("dark");
    await at("context-begin").click();
    await at("context-lock-p-4").check();
    await shot(`${language}-wide-dark-1-choose`);
    await at("context-turn-on").click();
    await stateIs(words.on);
    progress = { state: "done", readTalks: progress.totalTalks - 3, failedTalks: 3, totalTalks: progress.totalTalks };
    await page.evaluate(() => window.dispatchEvent(new Event("focus")));
    await at("context-read").filter({ hasText: words.retry }).waitFor();
    await shot(`${language}-wide-dark-2-some-failed`);
    await resize(800, 600);
    await shot(`${language}-narrow-dark-3-some-failed`);
    await theme("light");
    await shot(`${language}-narrow-light-4-some-failed`);
    await at("context-forget-p-4").click();
    await shot(`${language}-narrow-light-5-forget`);
    await answerConfirm(false);
    await at("context-search").fill("keepsake");
    assert.equal(await at("context-forgotten").locator(".context-name").evaluate((node) => node.firstChild.data), "keepsake");
    await shot(`${language}-narrow-light-8-forgotten-folder`);
    await at("context-search").fill("");
    await at("context-turn-off").click();
    await answerConfirm(true);
    await stateIs(words.off);
    await shot(`${language}-narrow-light-6-off`);
    await at("context-begin").click();
    await at("context-all").waitFor();
    await shot(`${language}-narrow-light-7-choose`);
    await page.evaluate(() => window.akra.settings.set({ fonts: { ui: 24 } }));
    await page.waitForFunction(() => document.documentElement.style.getPropertyValue("--text-m") === "24px");
    await fits();
    await page.evaluate(() => window.akra.settings.set({ fonts: { ui: 13 } }));
    await page.waitForFunction(() => document.documentElement.style.getPropertyValue("--text-m") === "13px");
  };
  await narrow("ko", { on: "켜짐", off: "꺼짐", retry: "다시 시도" });
  passed("both themes, a narrow window and large text stay usable");
  await quit();

  // 영어이다. 화면에 한국어가 남지 않는다.
  await launch("en");
  reset("en");
  claude = false;
  await open();
  await stateIs("Off");
  await place().getByText("keeps a searchable copy only on this computer").waitFor();
  await shot("en-wide-light-1-off");
  await at("context-begin").click();
  await at("context-lock-p-0").check();
  await at("context-picked").getByText("1 project to lock").waitFor();
  await at("context-claude").click();
  await at("context-all").filter({ hasText: "All 301" }).waitFor();
  await shot("en-wide-light-2-choose");
  await at("context-turn-on").click();
  await stateIs("On");
  await place().getByText("Claude Code conversations are read too.").waitFor();
  await shot("en-wide-light-3-reading");
  await at("context-claude").click();
  await at("context-note").getByText("To delete it, forget the project.").waitFor();
  await at("context-claude").click();
  assert.doesNotMatch(await at("confirm").innerText() + await place().innerText(), /[가-힣]/);
  await shot("en-wide-light-5-claude-confirm");
  await answerConfirm(false);
  await at("context-forget-p-1").click();
  const asks = await at("confirm").innerText();
  for (const part of ["Deleted: what was saved from 2 conversations", "Kept: the original conversations and files", "cannot be undone"]) assert.ok(asks.includes(part), part);
  assert.doesNotMatch(asks + await place().innerText(), /[가-힣]/);
  await shot("en-wide-light-4-forget");
  await answerConfirm(false);
  await at("context-turn-off").click();
  await answerConfirm(true);
  await stateIs("Off");
  await narrow("en", { on: "On", off: "Off", retry: "Retry" });
  assert.doesNotMatch(await place().innerText(), /[가-힣]/);
  passed("English has every text");
  await quit();
} finally {
  if (app) await closeApp(app);
  await gateway.close();
  await rm(profile, { force: true, recursive: true });
}
