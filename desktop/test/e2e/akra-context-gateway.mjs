// 화면 시험: 프로젝트 맥락을 실제 Gateway 에 이어 켜기부터 끄기까지 쓴다 (plan 65 V2, #4571). 버리는 홈, 지어낸 대화, 가짜 봇이다.
// `akra-context.mjs` 는 CI 에서 도는 가짜 Gateway 의 시험이다. 이것은 빌드한 Gateway 와 Codex CLI 가 있어야 해서 따로 있다.
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { mkdir, readdir, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";

import { _electron as electron } from "playwright-core";

import { closeApp } from "./fixtures/closeApp.mjs";
import { createWorld } from "./fixtures/contextWorld.mjs";
import { drawAlways, observeHiddenWindow } from "./fixtures/hiddenWindow.mjs";

const root = resolve(import.meta.dirname, "../..");
const output = process.env.AKRA_E2E_ARTIFACT_DIR ?? join(root, "test-results/akra-context-gateway");
await mkdir(output, { recursive: true });
const newWorld = () => createWorld({ gateway: process.env.AKRA_GATEWAY_BIN, codex: process.env.AKRA_CODEX_ENTRY });
let world = newWorld();

const MANY = 500;
const ENGRAVE = "각인은 염료 승화로 합니다. 레이저는 표면이 녹아 번졌습니다.", LASER = "각인은 레이저로만 합니다.";
const REFUND = "체험 사흘 전까지 전액 환불로 정했습니다.", WEEK = "체험 이레 전까지 전액 환불합니다.";
const LUNCH = "급식 알림은 하루 전에 한 번만 보내기로 했습니다.";
const INSIDE = /봇|조각|토막|장부|색인|영수증|Codex|Claude|\bdot\b|thread|turn:|repo-/;

let app, page, hidden;
const errors = [];
const passed = (name) => console.log("PASS " + name);
const at = (id) => page.getByTestId(id);
const until = async (condition, what, ms = 20_000) => {
  for (const end = performance.now() + ms; !await condition();) {
    assert.ok(performance.now() < end, what);
    await page.waitForTimeout(50);
  }
};
/** 숨긴 창은 바뀐 것이 없으면 프레임을 만들지 않는다. 보이지 않는 점 하나를 계속 그리게 하고 찍는다. */
const shot = async (name) => {
  // 설정 창은 길다. 맥락의 자리를 찍는다.
  if (await at("context-settings").isVisible()) await at("context-settings").evaluate((box) => box.scrollIntoView({ block: "center" }));
  await page.evaluate(() => {
    const dot = Object.assign(document.createElement("i"), { id: "test-paint" });
    dot.style.cssText = "position:fixed;right:0;bottom:0;width:1px;height:1px";
    (document.querySelector("dialog[open]") ?? document.body).append(dot);
    dot.animate([{ background: "#7771" }, { background: "#7772" }], { duration: 100, iterations: Infinity });
  });
  await page.waitForTimeout(200);
  await hidden.captureViewport({ path: join(output, `${name}.png`), stage: name });
  await page.evaluate(() => document.getElementById("test-paint").remove());
};
const resize = async (width, height) => {
  await hidden.window.evaluate((window, size) => window.setSize(...size), [width, height]);
  await page.waitForFunction((width) => Math.abs(innerWidth - width) < 20, width);
};
const dark = (on) => page.evaluate((theme) => { document.documentElement.dataset.theme = theme; }, on ? "dark" : "light");
async function launch(language = "ko") {
  // Gateway 와 같이 이 셸의 값을 물려주지 않는다: 다른 개발 서버의 화면을 열 수도 있다.
  const env = { ...world.env, AKRA_DESKTOP_USER_DATA: world.env.HOME, AKRA_GATEWAY_ENDPOINT: world.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_LANGUAGE: language };
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, "--force-device-scale-factor=1"], env });
  page = await app.firstWindow();
  page.setDefaultTimeout(20_000);
  page.on("pageerror", (error) => errors.push(String(error)));
  hidden = await observeHiddenWindow(app, page);
  await drawAlways(app);
  await resize(1280, 800);
  await at("akra-open").click({ timeout: 60_000 });
}
async function quit() {
  const closing = app;
  app = undefined;
  if (closing) await closeApp(closing);
}
const settings = async () => { await at("settings-open").click(); await at("settings-nav-chat").click(); await at("context-state").waitFor(); };
const closeSettings = async () => { await page.keyboard.press("Escape"); await at("settings").waitFor({ state: "hidden" }); };
const context = () => at("akra-context");
const row = (text) => context().getByTestId("akra-piece").filter({ hasText: text });
const tool = async (text, name) => { await row(text).hover(); await row(text).getByTestId(`akra-piece-${name}`).click(); };
const project = (name) => at("context-project").filter({ hasText: name });
const lines = () => page.locator("[data-said]").allInnerTexts();
const reads = () => at("akra-read").evaluateAll((all) => all.map((each) => each.textContent));
const talkedOf = (name) => until(async () => (await context().locator("h3").innerText()).startsWith(name), `the sheet shows ${name}`);
const noContext = async () => assert.doesNotMatch(await at("akra-workspace").evaluate((box) => box.outerHTML), /akra-(read|candidates|map|context|piece)|구조 보기|맥락/);
/** 기본 화면에 안쪽의 이름이 없고, 좌우로 넘치는 것이 없다. */
const plain = async (id = "akra-workspace") => {
  assert.doesNotMatch(await at(id).innerText(), id === "akra-workspace" ? INSIDE : /봇|조각|토막|장부|색인|영수증|thread|turn:|repo-/);
  assert.deepEqual(await at(id).evaluate((box) => {
    const edge = box.getBoundingClientRect();
    return [...box.querySelectorAll("*")].filter((node) => {
      const each = node.getBoundingClientRect();
      return each.width > 0 && (each.left < edge.left - 1 || each.right > edge.right + 1);
    }).map((node) => node.outerHTML.slice(0, 120));
  }), []);
};

let asked = 0;
/** 말하고, 봇이 받은 것을 돌려준다. 봇은 `reply` 를 부를 때까지 답하지 않는다. */
async function ask(text) {
  await at("akra-input").fill(text);
  await at("akra-send").click();
  return hearing();
}
async function hearing() {
  const number = asked += 1, heard = await world.heard(number);
  return { heard, async reply(turn, expected = turn.reply) {
    const count = (await lines()).length;
    world.answer(number, { turns: [{ heard: heard.messages.map((each) => each.number), cites: [], action: "reply", workId: "", answers: [], ...(heard.records && { project: "", keep: [] }), ...turn }] });
    const shown = async () => (await lines()).slice(count).find((line) => line.startsWith(expected));
    await until(shown, `the answer “${expected}”`);
    return shown();
  } };
}
/** 기획하거나 나누는 봇이 받은 것이다. 답은 대화에 적히지 않는다. */
async function called() {
  const number = asked += 1, { untrustedData: given } = await world.heard(number);
  return { given, answer: (artifact) => world.answer(number, { result: "ready", line: "지어낸 답", artifact }) };
}
/** 지난 대화의 글로 답하고, 그 글을 결정으로 남긴다. */
async function answerFrom({ heard, reply }, text, question, answer, expected) {
  const { id, project } = heard.records.excerpts.find((each) => each.text === text);
  const owner = heard.records.projects.find((p) => p.id === project);
  const quote = owner.now || text.includes(owner.name) ? text : `${owner.name} · ${text}`;
  return reply({ reply: answer, cites: [id], project, keep: [{ kind: "decision", ask: question, text, source: id, covers: "" }] }, expected ?? quote);
}

/** `field` 에 `ms` 동안 글자를 하나씩 친다. 누른 때부터 그 글자를 그린 프레임까지와, 프레임 사이의 가장 긴 시간을 잰다. */
async function typing(field, ms) {
  await at(field).fill("");
  await at(field).focus();
  await page.evaluate(() => {
    const seen = globalThis.testTyping = { keys: [], gap: 0, last: performance.now(), on: true };
    const frame = (now) => { seen.gap = Math.max(seen.gap, now - seen.last); seen.last = now; if (seen.on) requestAnimationFrame(frame); };
    requestAnimationFrame(frame);
    seen.press = ({ timeStamp }) => requestAnimationFrame(() => requestAnimationFrame(() => seen.keys.push(performance.now() - timeStamp)));
    document.addEventListener("keydown", seen.press, true);
  });
  for (const end = performance.now() + ms; performance.now() < end;) { await page.keyboard.press("a"); await page.waitForTimeout(80); }
  const { keys, gap } = await page.evaluate(() => { const seen = globalThis.testTyping; seen.on = false; document.removeEventListener("keydown", seen.press, true); return { keys: seen.keys, gap: seen.gap }; });
  await at(field).fill("");
  keys.sort((a, b) => a - b);
  return { keys: keys.length, middle: Math.round(keys[Math.floor(keys.length / 2)]), slowest: Math.round(keys.at(-1)), longestFrame: Math.round(gap) };
}

// 새 홈에서 설정을 열거나 켜기를 누르기 전부터 읽는다. 나머지 시험은 맥락이 없던 기존 설치에서 한다.
let local;
try {
  const calendar = world.repository("달력 인쇄");
  world.talk(calendar, ["인쇄할 크기는?", "인쇄할 크기는 A4입니다."], 6);
  world.talk(calendar, ["공휴일 색상은?", "공휴일은 빨간색입니다."], 3);
  assert.equal(world.migrate(), 2);
  assert.deepEqual(await readdir(world.at("akra")), []);
  await world.start();
  local = await world.second();
  const first = await local.ask("akra/project/status");
  assert.ok(first.enabled && !first.claudeTalks);
  await launch();
  await settings();
  await until(async () => await at("context-reading").getAttribute("data-phase") === "done", "a new home reads without a click");
  assert.equal(await at("context-state").innerText(), "켜짐");
  assert.equal(await at("context-count").innerText(), "대화 2개 중 2개 읽음");
  await plain("context-settings");
  await shot("00-new-install");
  assert.deepEqual(await readdir(world.at("bot")), []);
  for (const name of ["search-model", "akra-work/cycle-enabled", "akra-work/many-projects-enabled"]) {
    assert.ok(!existsSync(world.at("akra", name)), name);
  }
  await at("context-turn-off").click();
  await at("confirm").getByRole("button", { name: "맥락 끄기" }).click();
  await at("context-begin").waitFor();
  await quit();
  local.close();
  await world.stop();
  await world.start();
  local = await world.second();
  assert.equal((await local.ask("akra/project/status")).enabled, false);
  passed("a new home reads Codex alone, shows progress and stays off after a restart");
} finally {
  local?.close();
  try { await quit(); } finally { await world.close(); }
}

world = newWorld();
try {
  await writeFile(world.at("akra", "previous-install"), "", { mode: 0o600 });
  const [keycap, booking, lunch, parcel] = ["키캡 가게", "체험 예약", "급식 알림", "묶음 발송"].map((name) => world.repository(name));
  world.talk(keycap, ["각인 방식은 어떻게 할까?", ENGRAVE, ...Array.from({ length: 60 }, (_, index) => index % 2 ? `포장 상자 ${index}번은 그대로 둡니다.` : `포장 상자 ${index + 1}번도 필요한가?`)], 12);
  world.talk(keycap, ["배송 상자는 무엇으로 할까?", "배송 상자는 종이 상자로 합니다."], 9);
  world.talk(booking, ["환불 규정은 어떻게 할까?", REFUND, "좌석 수는?", "좌석은 여덟 개로 합니다."], 6);
  world.talk(lunch, ["급식은 언제 알릴까?", LUNCH], 3);
  // 찾기가 아니라 양을 보는 대화이다. 뒤의 물음과 같은 말을 쓰지 않는다.
  for (let talk = 1; talk <= MANY; talk += 1) {
    world.talk(parcel, Array.from({ length: 20 }, (_, index) => index % 2 ? `${talk}호 상자의 ${index}째 물건은 창고 왼쪽 칸에 둡니다. `.repeat(8) : `${talk}호 상자의 ${index + 1}째 물건은 어디에 둘까?`), 20 + talk / 10);
  }
  assert.equal(world.migrate(), MANY + 4);
  await world.start();
  await launch();
  await until(() => world.withheld() > 0, "the app's request for the user's own folder stops before the Gateway");

  // 꺼져 있으면 맥락이 없던 때의 화면이고, 파일도 봇이 받는 기록도 없다.
  const off = await ask("각인 방식은 어떻게 하기로 했지?");
  assert.equal(off.heard.records, undefined);
  await off.reply({ reply: "지금은 모릅니다.", action: "talk" });
  await noContext();
  await plain();
  assert.ok(!existsSync(world.at("akra", "context")), "nothing is stored while it is off");
  await shot("01-off");
  await settings();
  await plain("context-settings");
  await shot("02-settings-off");
  await dark(true);
  await shot("03-settings-off-dark");
  await dark(false);
  assert.ok(!existsSync(world.at("akra", "context")));
  passed("off keeps the screen as it is and stores nothing");

  // 잠글 프로젝트를 고르고 켠다. 좁은 창에서도 고를 수 있다.
  await at("context-begin").click();
  await at("context-all").waitFor();
  await page.getByRole("checkbox", { name: /급식 알림/ }).check();
  await plain("context-settings");
  await shot("04-choose");
  await resize(800, 600);
  await plain("context-settings");
  await shot("05-choose-narrow");
  await dark(true);
  await shot("06-choose-narrow-dark");
  await dark(false);
  await resize(1280, 800);
  await closeSettings();
  const quiet = await typing("akra-input", 5_000);
  await settings();
  await at("context-begin").click();
  await page.getByRole("checkbox", { name: /급식 알림/ }).check();
  const other = await world.second();
  const turnedOn = performance.now();
  await at("context-turn-on").click();
  await at("context-reading").waitFor();
  assert.match(await project("급식 알림").innerText(), /잠금 풀기/);
  await shot("07-reading");
  await plain("context-settings");
  await closeSettings();

  // 읽는 동안 Gateway 는 바뀌었다고 5초에 한 번까지 알리고, 두 화면은 그때마다 목록을 다시 읽는다. 그동안 글을 치고 묻는다.
  const whileReading = await typing("akra-input", 16_000);
  const readingAt = performance.now();
  const early = await ask("오늘은 무엇부터 할까?");
  const heardWhileReading = Math.round(performance.now() - readingAt);
  await early.reply({ reply: "정한 순서가 없습니다.", action: "talk" });
  await settings();
  const partly = await at("context-count").innerText();
  const inSettings = await typing("context-search", 12_000);
  assert.notEqual(await at("context-count").innerText(), partly, "the settings window follows the reading by itself");
  const listAt = performance.now();
  await other.ask("akra/project/list");
  const listMs = Math.round(performance.now() - listAt);
  await until(async () => await at("context-reading").getAttribute("data-phase") === "done", "every conversation is read", 600_000);
  const readInMs = Math.round(performance.now() - turnedOn);
  // 켠 요청의 알림은 바로 온다. 그 뒤의 것이 읽은 만큼의 알림이다.
  const gaps = other.notices.slice(1).map((each, index) => Math.round(each - other.notices[index]));
  console.log("MEASURED", JSON.stringify({ talks: MANY + 4, quiet, whileReading, inSettings, heardWhileReading, listMs, partly, readInMs, gaps }));
  assert.ok(gaps.length >= 3, "the Gateway tells that more was read");
  assert.equal(await at("context-count").innerText(), `대화 ${MANY + 4}개 중 ${MANY + 4}개 읽음`);
  assert.equal(await at("context-failed").count(), 0);
  for (const each of [whileReading, inSettings]) assert.ok(each.slowest < 1_000 && each.longestFrame < 1_000, "the screen does not stop while conversations are read");
  await shot("08-read");
  await closeSettings();
  passed("turning it on reads every conversation without stopping the screen");

  // 코드가 찾은 것이 먼저, 답이 다음이다. 잠긴 프로젝트의 글은 봇에 가지 않는다.
  const first = await ask("각인 방식은 어떻게 하기로 했지?");
  await until(async () => (await lines()).at(-1).startsWith("찾은 지난 기록은"), "what the code found comes before the answer");
  await until(async () => await at("akra-note").innerText() === "Akra가 듣는 중입니다…", "Akra still listens");
  await shot("09-found-first");
  const firstReply = await answerFrom(first, ENGRAVE, "각인 방식", "염료 승화로 하기로 했습니다.");
  await talkedOf("키캡 가게 맥락");
  await row(ENGRAVE).waitFor();
  await plain();
  await shot("10-answer");
  const second = await ask("체험 환불은 언제까지 되지? 급식 알림은?");
  assert.equal(second.heard.records.locked, true);
  assert.equal(second.heard.before.akra, firstReply);
  for (const { heard } of [first, second]) assert.doesNotMatch(JSON.stringify(heard.records), /급식/);
  // 잠긴 대상을 함께 물은 답은 보류한다. 따로 물으면 원문으로만 답한다 (#4750, #4780).
  const held = await answerFrom(second, REFUND, "환불 규정", "사흘 전까지 전액 환불입니다.", "물으신 내용과 일치하는 기록을 확인하지 못했습니다.");
  assert.ok(held.includes("잠긴 프로젝트는 확인하지 않았습니다.") && !held.includes(REFUND));
  await answerFrom(await ask("체험 예약 환불은 언제까지 되지?"), REFUND, "환불 규정", "사흘 전까지 전액 환불입니다.");
  await talkedOf("체험 예약 맥락");
  await row(REFUND).waitFor();
  assert.equal(await row(ENGRAVE).count(), 0);
  await shot("11-other-project");
  passed("the found text comes first, the answer follows, and the sheet follows the project");

  // 원본은 지난 대화의 그 자리에서 열린다. 뒤에 물음이 30개 더 있다.
  const openEngrave = async () => {
    await at("akra-read").first().evaluate((node) => { node.open = true; });
    await at("akra-read").first().getByTestId("akra-source").click();
    await page.waitForFunction(() => {
      const view = document.querySelector("[data-testid=conversation]"), turn = document.querySelector('[data-turn-id="turn-0"]');
      return view && turn?.innerText.includes("각인은 염료 승화로") && Math.abs(turn.getBoundingClientRect().top - view.getBoundingClientRect().top) < 40;
    });
  };
  await openEngrave();
  await shot("12-source");
  await at("akra-open").click();
  passed("a source opens the conversation at its place");

  // 고친 글은 다음 답부터 쓰인다. 앞의 답은 그때 읽은 글이다.
  await (await ask("키캡 가게 각인 이야기를 다시 해 줘")).reply({ reply: "네.", action: "talk" });
  await talkedOf("키캡 가게 맥락");
  await tool(ENGRAVE, "edit");
  await at("akra-edit-text").fill(LASER);
  await shot("13-edit");
  await at("akra-edit-save").click();
  await row(LASER).waitFor();
  const third = await ask("키캡 각인 방식은 지금 어떻지?");
  const [piece] = third.heard.records.pieces;
  assert.deepEqual(third.heard.records.pieces.map((each) => each.text), [LASER]);
  await third.reply({ reply: "레이저로만 합니다.", cites: [piece.id], project: piece.project }, LASER);
  await until(async () => (await reads()).at(-1).includes(LASER), "the new answer read the new text");
  assert.ok((await reads())[0].includes(ENGRAVE) && !(await reads())[0].includes(LASER), "the earlier answer keeps the text it read");
  // 다른 접속에서 바꾼 것은 이 창이 알림을 듣고 다시 읽는다.
  const { pieces, projects } = await other.ask("akra/project/list");
  const { id: pieceId, projectId } = pieces.find((each) => each.piece.text === LASER).piece;
  await other.ask("akra/project/piece/pin", { piece: { pieceId, projectId }, expectedGeneration: projects.find((each) => each.project.id === projectId).project.generation, pinned: true });
  await until(async () => (await row(LASER).innerText()).includes("고정 해제"), "the screen follows a change of another client", 5_000);
  await tool(LASER, "delete");
  await shot("14-delete");
  await at("confirm").getByRole("button", { name: "지우기" }).click();
  await row(LASER).waitFor({ state: "detached" });
  const fourth = await ask("키캡 각인 방식은 아직 그대로인가?");
  assert.deepEqual(fourth.heard.records.pieces, []);
  await fourth.reply({ reply: "정한 것이 없습니다.", action: "talk" });
  assert.ok((await reads()).at(-1).includes(LASER));
  await plain();
  await shot("15-deleted");
  passed("an edit and a deletion count from the next answer on");

  // 어느 프로젝트인지 두 번 물어도 새 물음의 단추를 누를 수 있다. 고른 말은 그 물음의 답이다.
  const unsure = [];
  for (const text of ["각인과 환불은 어디에 적었지?", "환불과 각인을 정한 곳은?"]) {
    unsure.push(text);
    await (await ask(text)).reply({ reply: `어느 프로젝트인가요? (${unsure.length})`, action: "ask" });
  }
  const [older, newer] = [at("akra-candidates").first(), at("akra-candidates").last()];
  await until(async () => await newer.getByRole("button", { name: "체험 예약" }).isEnabled(), "the newest question is open");
  assert.ok(await older.getByRole("button", { name: "체험 예약" }).isDisabled(), "a newer question closes the older one");
  await plain();
  await shot("16-question");
  await newer.getByRole("button", { name: "체험 예약" }).click();
  const picked = await hearing();
  assert.equal(picked.heard.messages[0].picked.question, unsure[1]);
  assert.doesNotMatch(JSON.stringify(picked.heard.records), /키캡/);
  // 일반 대화로 보낸 잘못된 결론에는 확인할 출처가 없다. 프로젝트 이름을 가려도 남을 말이다.
  const unsupported = "사흘 전으로 정했습니다.";
  const noSource = "물으신 내용과 일치하는 기록을 확인하지 못했습니다. (출처 없음)";
  await picked.reply({ reply: `체험 예약에서 ${unsupported}`, action: "talk" }, noSource);
  assert.ok(!(await page.content()).includes(unsupported), "the picked answer requires a source");
  const beforeLock = await other.ask("akra/work/read", { after: 0 });
  const answer = beforeLock.said.find((line) => line.answers?.includes(picked.heard.messages[0].number));
  assert.ok(answer?.text.startsWith(noSource), "another client receives the refusal for this choice");
  assert.ok(!JSON.stringify(beforeLock.said).includes(unsupported), "the unmasked answer omits the unsupported claim");
  assert.ok(await newer.getByRole("button", { name: "키캡 가게" }).isDisabled(), "an answered question is closed");
  passed("a picked project answers the newest question");

  // 연결이 끊기거나, 답하던 Gateway 가 죽거나, 앱을 다시 켜도 앞의 대화와 출처가 그대로이다.
  const kept = async () => ({ lines: await lines(), reads: await reads() });
  const back = async (before) => {
    await at("akra-open").click({ timeout: 60_000 });
    await until(async () => (await reads()).length === before.reads.length, "the context is back");
    const now = await kept();
    assert.deepEqual({ ...now, lines: now.lines.slice(0, before.lines.length) }, before);
  };
  const before = await kept();
  other.close();
  world.disconnect();
  await at("akra-open").waitFor({ state: "hidden" });
  await back(before);
  await at("akra-input").fill("배송 상자는 무엇이지?");
  await at("akra-send").click();
  await world.heard(asked += 1);
  const waiting = await kept();
  await world.stop("SIGKILL");
  await at("akra-open").waitFor({ state: "hidden" });
  await world.start();
  await back(waiting);
  await (await hearing()).reply({ reply: "종이 상자입니다.", action: "talk" });
  assert.equal((await lines()).filter((line) => line.startsWith("종이 상자입니다.")).length, 1);
  const answered = await kept();
  await quit();
  await launch();
  await back(answered);
  await openEngrave();
  await at("akra-open").click();
  await shot("17-restarted");
  passed("a lost connection, a killed Gateway and a new window keep the talk and its sources");

  // 잠그면 그 프로젝트의 글이 화면과 봇에서 사라진다.
  await settings();
  await project("체험 예약").getByRole("button", { name: /잠그기/ }).click();
  await project("체험 예약").getByRole("button", { name: /잠금 풀기/ }).waitFor();
  await shot("18-locked");
  await closeSettings();
  await until(async () => (await lines()).some((each) => each.includes("이 답을 가렸습니다.")), "the locked answer is covered");
  assert.ok(!(await page.content()).includes(REFUND), "a locked text is not on the page");
  assert.ok(!(await page.content()).includes(unsupported), "the unsupported answer did not return");
  const reader = await world.second();
  try {
    const locked = await reader.ask("akra/work/read", { after: 0 });
    assert.ok(!JSON.stringify(locked.said).includes(REFUND), "the Gateway no longer sends the quote");
    assert.ok(!JSON.stringify(locked.said).includes(unsupported), "the Gateway does not send the unsupported answer after locking");
  } finally { reader.close(); }
  await shot("19-after-lock");
  const fifth = await ask("체험 환불은 며칠 전까지였지?");
  assert.equal(fifth.heard.records.locked, true);
  assert.doesNotMatch(JSON.stringify(fifth.heard.records), /체험|환불/);
  await fifth.reply({ reply: "잠긴 프로젝트가 있어 그 안은 보지 않았습니다.", action: "talk" });
  passed("a locked project leaves the screen and the bot");

  // 잊으면 저장한 글이 지워지고 다시 찾지 못한다.
  assert.ok(world.stored("염료 승화"));
  await settings();
  await project("키캡 가게").getByRole("button", { name: /잊기/ }).click();
  await shot("20-forget");
  await dark(true);
  await shot("21-forget-dark");
  await dark(false);
  await at("confirm").getByRole("button", { name: "프로젝트 잊기" }).click();
  await at("context-note").waitFor();
  assert.equal(await project("키캡 가게").count(), 0);
  // 다시 켠 Gateway 는 다 읽은 대화의 끝도 한 번씩 다시 확인한다.
  console.log("AFTER RESTART", await at("context-reading").getAttribute("data-phase"), await at("context-count").innerText());
  await until(async () => await at("context-count").innerText() === `대화 ${MANY + 2}개 중 ${MANY + 2}개 읽음`, "the count follows the forgotten project", 600_000);
  await shot("22-forgot");
  await closeSettings();
  assert.ok(!world.stored("염료 승화"), "no file of the context has the forgotten text");
  assert.ok(!(await page.content()).includes(ENGRAVE), "the old reply and its citation no longer show the forgotten text");
  const sixth = await ask("키캡 각인 방식은 어떻게 하기로 했지?");
  assert.doesNotMatch(JSON.stringify(sixth.heard.records), /각인|키캡/);
  await sixth.reply({ reply: "모릅니다.", action: "talk" });
  passed("a forgotten project is deleted and is not found again");

  // 기획은 지난 결정으로 빈칸을 채운다. 부르는 동안 구조 보기에 무엇을 어디에서 빌렸는지 보인다.
  await settings();
  await project("체험 예약").getByRole("button", { name: /잠금 풀기/ }).click();
  await project("체험 예약").getByRole("button", { name: /잠그기/ }).waitFor();
  await closeSettings();
  // #4752 뒤에는 두 번째 답을 쓸 때 첫 번째 답도 받았다. 잊은 쪽을 본 결정은
  // 다시 빌릴 수 없다. 지금도 허용된 체험 대화 원문에서 확인한 새 결정을 쓴다.
  const fresh = await ask("체험 환불 규정을 다시 확인해 줘.");
  assert.ok(!fresh.heard.records.pieces.some(piece => piece.text === REFUND));
  await answerFrom(fresh, REFUND, "환불 규정", "사흘 전까지 전액 환불입니다.");
  await talkedOf("체험 예약 맥락");
  const guide = world.repository("안내문", "sample/guide");
  await app.evaluate(({ dialog }, folder) => { dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [folder] }); }, guide);
  await at("akra-project").locator(".picker > button").click();
  await at("akra-project").getByText("폴더 고르기…", { exact: true }).last().click();
  await at("akra-project").getByText("안내문").first().waitFor();
  await (await ask("체험 환불 규정을 안내문에 적어 줘")).reply({ reply: "기획을 시작합니다.", action: "plan" });
  const planner = await called();
  assert.equal(planner.given.pastComplete, true);
  const [{ number, answers: [{ piece: lent, project: lender }] }, ...others] = planner.given.pastQuestions;
  assert.deepEqual([lent.text, lender, others], [REFUND, "체험 예약", []]);
  await at("akra-map-toggle").click();
  await until(async () => (await at("akra-bot").allInnerTexts()).some((bot) => bot.includes(`체험 예약에서 빌림 환불 규정 — ${REFUND}`)), "the structure view shows what the plan borrowed");
  // 안내문에는 지난 대화가 없어 목록에 없다. 잠근 적이 없는 새 저장소이므로 이름을 적는다.
  assert.match(await at("akra-map").locator("[data-lent]").innerText(), /전액 환불로 정했습니다\.\s*sample\/guide 기획 봇이 빌림/);
  await shot("23-lent");
  await dark(true);
  await shot("24-lent-dark");
  await dark(false);
  await at("akra-map-toggle").click();
  planner.answer({
    plan: { check: "안내문에 환불 규정이 있다", sheet: [{ title: "정한 것", text: `환불 — ${REFUND}`, folded: false }], decisions: [{ ask: "환불 규정", personAsk: "환불은 언제까지 되나요?", answer: REFUND, by: "past", source: lent.sourceRef, check: "안내문을 읽는다", options: [] }] },
    coverage: [{ number, decision: "환불 규정", why: "", pieceId: lent.pieceId, projectId: lent.projectId }],
  });
  const splitter = await called();
  const [filled] = splitter.given.decisions;
  assert.deepEqual([filled.by, filled.answer, filled.source, filled.borrowed], ["past", REFUND, lent.sourceRef, { pieceId: lent.pieceId, projectId: lent.projectId }]);
  const sheet = page.getByTestId(/^akra-part-/);
  const summary = sheet.filter({ hasText: "지난 기획에서 확인한 물음" });
  await summary.getByRole("button").click();
  assert.match(await summary.innerText(), /채움 1개 · 고침 0개[^]*환불은 언제까지 되나요\?[^]*사흘/);
  // 봇이 한 장에 옮겨 적은 답이다.
  const copied = sheet.filter({ hasText: `환불 — ${REFUND}` });
  await copied.getByText("정한 것").waitFor();
  await shot("25-filled");
  passed("a plan fills a gap with a past decision and shows where it came from");

  // 빌린 뒤에 그 프로젝트를 잠그면 한 장에 답이 없다. 답을 본 봇이 쓴 물음도, 부품의 제목과 글도 가린다. 잠금을 풀면 다시 보인다.
  const lockLender = async (now, next) => {
    await settings();
    await project("체험 예약").getByRole("button", { name: now }).click();
    await project("체험 예약").getByRole("button", { name: next }).waitFor();
    await closeSettings();
  };
  await lockLender(/잠그기/, /잠금 풀기/);
  await summary.getByText("지금 보일 수 없는 지난 답입니다.").waitFor();
  await summary.getByText("가려진 물음").waitFor();
  await sheet.getByText("지금 보일 수 없는 지난 답을 보고 쓴 글이라 가렸습니다.").waitFor();
  // 위의 셋은 잠금의 알림만으로 가려진다. 새 저장소의 이름은 목록을 다시 읽은 뒤에 돌아온다. 아래의 맥락도 그때 바뀐다.
  await at("akra-sheet").getByText("sample/guide", { exact: true }).waitFor();
  assert.doesNotMatch(await at("akra-sheet").innerText(), /사흘|체험 예약|정한 것|환불은 언제까지/);
  await shot("26-locked-after");
  await lockLender(/잠금 풀기/, /잠그기/);
  await summary.getByText(REFUND).waitFor();
  await copied.getByText("정한 것").waitFor();
  passed("locking the project after the plan borrowed from it hides the answer on the sheet");

  // 사람이 고친 답만 남는다: 다음 봇이 받는 글에도, 화면의 한 장에도 앞의 답이 없다. 앞의 답을 옮겨 적은 부품은 빠진다.
  const change = await ask("환불은 이레 전까지로 바꾸자");
  await change.reply({ reply: "이레 전까지로 고쳤습니다.", action: "decide", workId: change.heard.cards[0].id, answers: [{ decisionId: filled.id, answer: WEEK }] });
  // 앞의 답으로 부른 나누기가 이제 끝난다. 버리고, 고친 답으로 다시 부른다.
  splitter.answer({ chunks: [{ title: "안내문", task: REFUND, needs: [], after: [], keeps: [filled.id], expectedLines: 5, model: "", effort: "" }], unneeded: [] });
  const corrected = await called();
  assert.deepEqual(corrected.given.decisions.map((each) => [each.by, each.answer]), [["person", WEEK]]);
  assert.doesNotMatch(JSON.stringify(corrected.given), /사흘/);
  await summary.getByText(WEEK).waitFor();
  assert.match(await summary.innerText(), /채움 0개 · 고침 1개/);
  assert.doesNotMatch((await sheet.allInnerTexts()).join("\n"), /사흘/);
  await shot("27-corrected");
  // 나누기에 답하면 만드는 봇을 부른다. 답하지 않고 일을 멈춘다.
  await at("akra-stop").click();
  await at("akra-stop-confirm").click();
  await at("akra-stop").waitFor({ state: "detached" });
  passed("a corrected answer replaces the borrowed one on the screen and in what is sent");

  // 끄면 처음 화면이다. 저장한 것과 잠금은 남는다.
  await settings();
  await at("context-turn-off").click();
  await shot("28-turn-off");
  await at("confirm").getByRole("button", { name: "맥락 끄기" }).click();
  await at("context-begin").waitFor();
  await dark(true);
  await shot("29-turned-off-dark");
  await dark(false);
  await closeSettings();
  await noContext();
  const last = await ask("각인 방식은?");
  assert.equal(last.heard.records, undefined);
  await last.reply({ reply: "모르겠습니다.", action: "talk" });
  assert.ok(world.stored(REFUND));
  await shot("30-off-again");
  passed("turning it off returns to the first screen and keeps what was saved");

  // 영어 화면이다.
  await quit();
  await launch("en");
  await settings();
  await shot("31-en-off");
  await at("context-begin").click();
  await at("context-all").waitFor();
  await shot("32-en-choose");
  await at("context-turn-on").click();
  await at("context-reading").waitFor();
  await shot("33-en-on");
  assert.doesNotMatch((await at("context-settings").innerText()).replaceAll(/급식 알림|체험 예약|묶음 발송|키캡 가게/g, ""), /[가-힣]/);
  await project("묶음 발송").getByRole("button", { name: /Forget/ }).click();
  await shot("34-en-forget");
  await page.keyboard.press("Escape");
  await closeSettings();
  await at("akra-read").first().waitFor();
  await shot("35-en-akra");
  passed("the same screens work in English");

  assert.deepEqual(errors, []);
  await hidden.assertHidden("end");
} catch (error) {
  // 아래의 정리도 실패하면 그 오류가 이것을 가린다.
  console.error(error, world.log().slice(-3000));
  throw error;
} finally {
  // 창이 이미 죽었어도 Gateway 와 버리는 홈은 지운다.
  try { await quit(); } finally { await world.close(); }
}
