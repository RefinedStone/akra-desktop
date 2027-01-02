// Synthetic Gateway only. Hidden windows and isolated userData never touch the running product.
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import { BASIC_RECORDING, startFakeGateway, uniqueTestEndpoint } from "../fake-gateway/fakeGateway.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const executablePath = createRequire(import.meta.url)("electron");
const userData = mkdtempSync(join(tmpdir(), "akra-engine-settings-"));
let settings = { on: ["codex"], dotId: null, plan: null };
let supported = true, modelsAvailable = true, catalogFailed = false, rejectWrite = false;
let updates = 0, readDelay = 0, serverCatalogFailed = false;
let listenFailure, workFailure, many = false, retries = 0;
const models = ["fixture-alpha", "fixture-beta"].map((model, index) => ({ model, displayName: model,
  supportedReasoningEfforts: [{ reasoningEffort: "medium", description: "Medium" }, { reasoningEffort: "high", description: "High" }],
  defaultReasoningEffort: "medium", isDefault: index === 0 }));
const dots = ["a", "b"].map(id => ({ id: `fixture-dot-${id}`, displayName: `Fixture Dot ${id.toUpperCase()}`, messagingRoomId: `fixture-room-${id}`, paused: false }));
const read = () => {
  if (!modelsAvailable && !serverCatalogFailed) settings = { ...settings, plan: null };
  return { settings, ready: ["dot", "codex"] };
};
const workId = "fixture-work";
const workSnapshot = () => ({
  answering: true, ...(many && { projects: [], parts: [], others: { count: 0, working: 0 }, lockChanges: 0 }), ...(listenFailure && { listening: "failed", listenFailure, listenFailureVersion: 1 }),
  works: [{ work: { id: workId, version: 1, project: "Fixture Project", repository: null,
    goal: "Fixture Work", check: null, revision: 1, stage: "doing", decisions: [], chunks: [], questions: [],
    sheet: [], budget: { sendsLeft: 1, until: 0 } }, dotRoom: null, ...(workFailure && { modelFailures: [workFailure] }) }],
  said: [{ number: 1, who: "me", text: "Fixture Work", at: 1, workId, workspace: null, answers: [] }],
});
const endpoint = uniqueTestEndpoint();
const gateway = await startFakeGateway(endpoint, BASIC_RECORDING, { hosts: [], workSnapshot, work(method) {
  assert.equal(method, "akra/work/listen");
  retries++;
  listenFailure = undefined;
  return { result: {} };
}, appServer(method, params) {
  if (method === "akra/engines/read") return supported ? { result: read(), ...(readDelay ? { replyAfter: new Promise(done => setTimeout(done, readDelay)) } : {}) } : { error: { code: -32601, message: "unknown method" } };
  if (method === "akra/engines/update") {
    updates++;
    if (rejectWrite) return { error: { code: -32603, message: "uncertain" } };
    if (JSON.stringify(params.expected) !== JSON.stringify(settings)) return { error: { code: -32009, message: "stale" } };
    settings = { on: params.on, dotId: params.dotId, ...(params.stages && { stages: params.stages }), plan: params.plan };
    return { result: read() };
  }
  if (method === "model/list") return catalogFailed ? { error: { code: -32603, message: "catalog failed" } }
    : { result: { data: modelsAvailable ? models : [], nextCursor: null } };
  if (method === "akra/dots/list") return { result: { dots } };
  return undefined;
} });
let app;
const check = name => console.log(`PASS ${name}`);
const open = async page => {
  await page.getByTestId("settings-open").click();
  await page.getByTestId("settings-nav-chat").click();
  await page.getByTestId("engine-settings").waitFor();
};
const close = async page => { await page.keyboard.press("Escape"); await page.getByTestId("settings").waitFor({ state: "detached" }); };
const wait = async condition => { for (let i = 0; i < 100 && !await condition(); i++) await new Promise(done => setTimeout(done, 50)); assert.ok(await condition()); };

try {
  for (const language of ["ko", "en"]) {
    const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData, AKRA_DESKTOP_LANGUAGE: language };
    delete env.ELECTRON_RUN_AS_NODE;
    app = await electron.launch({ executablePath, args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
    const page = await app.firstWindow();
    await page.getByTestId("settings-open").waitFor({ timeout: 30_000 });
    await page.getByTestId("akra-open").click();
    const stage = page.getByTestId("akra-model-stage");
    const workStage = page.getByTestId("akra-stage");
    await workStage.waitFor();
    assert.equal(await workStage.count(), 1);
    assert.equal(await workStage.innerText(), language === "ko" ? "하는 중" : "Doing");
    assert.equal(await stage.count(), 1);
    const model = page.getByTestId("akra-stage-model");
    const effort = page.getByTestId("akra-stage-effort");
    assert.equal(await stage.inputValue(), "plan");
    assert.equal(await stage.locator("option").count(), 7);
    for (const role of ["split", "build", "review", "explore", "research", "read"]) {
      await stage.selectOption(role);
      assert.equal(await model.inputValue(), "");
      await model.selectOption("fixture-alpha");
      await effort.selectOption("high");
      await model.selectOption("fixture-beta");
      await wait(() => settings.stages?.[role]?.model === "fixture-beta");
      assert.equal(settings.stages[role].effort, "medium");
    }
    await model.selectOption("");
    await wait(() => !settings.stages.read);
    assert.equal(Object.keys(settings.stages).length, 5);
    const beforeRetry = retries;
    listenFailure = { stage: "read", kind: "unknown", reason: "interrupted" };
    gateway.sendAppServerNotification("akra/work/changed", {});
    await page.getByTestId("akra-model-failure").waitFor();
    await wait(async () => await stage.inputValue() === "read");
    assert.equal(await page.getByTestId("akra-listen").count(), 0);
    await model.selectOption("fixture-beta");
    await effort.selectOption("high");
    await wait(() => settings.stages?.read?.effort === "high");
    assert.equal(retries, beforeRetry);
    listenFailure = { stage: "read", kind: "failed", reason: "quota" };
    gateway.sendAppServerNotification("akra/work/changed", {});
    await page.getByTestId("akra-listen").click();
    await wait(() => retries === beforeRetry + 1);
    gateway.sendAppServerNotification("akra/work/changed", {});
    await page.getByTestId("akra-model-failure").waitFor({ state: "detached" });
    await model.selectOption("");
    await wait(() => !settings.stages.read);
    check(language + ": failed stage selection changes no execution; explicit retry only");
    // V3 keeps settings collapsed until a failure needs attention, without retrying.
    many = true;
    gateway.sendAppServerNotification("akra/work/changed", {});
    const focusSettings = page.locator(".akra-focus-settings");
    await focusSettings.waitFor();
    assert.equal(await focusSettings.evaluate(el => el.open), false);
    workFailure = { stage: "research", kind: "unknown", reason: "interrupted" };
    gateway.sendAppServerNotification("akra/work/changed", {});
    await page.getByTestId("akra-model-failure").waitFor();
    assert.equal(await focusSettings.evaluate(el => el.open), true);
    await wait(async () => await stage.inputValue() === "research");
    await effort.selectOption("high");
    await wait(() => settings.stages?.research?.effort === "high");
    assert.equal(retries, beforeRetry + 1);
    await effort.selectOption("medium");
    await wait(() => settings.stages?.research?.effort === "medium");
    workFailure = undefined;
    gateway.sendAppServerNotification("akra/work/changed", {});
    await page.getByTestId("akra-model-failure").waitFor({ state: "detached" });
    assert.equal(await focusSettings.evaluate(el => el.open), false);
    many = false;
    gateway.sendAppServerNotification("akra/work/changed", {});
    await focusSettings.waitFor({ state: "detached" });
    check(language + ": V3 model failure opens model settings without automatic retry");
    await stage.selectOption("plan");
    assert.equal(await model.inputValue(), "");
    await open(page);
    await page.getByTestId("engine-codex").waitFor();
    await page.getByTestId("engine-dot-choice").locator('option[value="fixture-dot-a"]').waitFor({ state: "attached" });
    assert.equal(await page.getByTestId("engine-dot").isChecked(), false);
    assert.equal(await page.getByTestId("engine-dot").isDisabled(), true);
    assert.equal(await page.getByTestId("engine-codex").isChecked(), true);
    assert.equal(await page.getByTestId("engine-plan-auto").getAttribute("aria-pressed"), "true");
    assert.equal(await page.getByTestId("engine-claude").getByRole("checkbox").count(), 0);
    assert.equal(await page.getByTestId("engine-tunnel").getByRole("checkbox").count(), 0);
    check(`${language}: defaults and unready engines`);

    await page.getByTestId("engine-dot-choice").selectOption("fixture-dot-a");
    await wait(() => settings.dotId === "fixture-dot-a");
    assert.equal(settings.on.includes("dot"), false);
    await page.getByTestId("engine-dot").check();
    await wait(() => settings.on.includes("dot"));
    await page.getByTestId("engine-dot-choice").selectOption("fixture-dot-b");
    await wait(() => settings.dotId === "fixture-dot-b" && !settings.on.includes("dot"));
    check(`${language}: explicit selection never implicitly authorizes a different dot`);

    await page.getByTestId("engine-plan-manual").click();
    await page.getByTestId("engine-model").selectOption("fixture-beta");
    await page.getByTestId("engine-effort").selectOption("high");
    await wait(() => settings.plan?.model === "fixture-beta" && settings.plan?.effort === "high");
    await close(page);
    assert.equal(await model.inputValue(), "fixture-beta");
    assert.equal(await effort.inputValue(), "high");
    assert.equal(Object.keys(settings.stages).length, 5);
    assert.equal(settings.dotId, "fixture-dot-b");
    check(language + ": composer and settings share planning without changing other stages");
    await open(page);
    await page.getByTestId("engine-model").waitFor();
    assert.equal(await page.getByTestId("engine-model").inputValue(), "fixture-beta");
    assert.equal(await page.getByTestId("engine-effort").inputValue(), "high");
    check(`${language}: model/list choices and saved state after reopening`);

    if (language === "ko") {
      await page.getByTestId("engine-dot").check();
      await wait(() => settings.on.includes("dot"));
      catalogFailed = true; readDelay = 16_000;
      await page.getByTestId("engine-refresh").click();
      await page.waitForFunction(() => document.querySelector('[data-testid="engine-dot"]')?.disabled === false, null, { timeout: 24_000 });
      assert.equal(await page.getByTestId("engine-dot").isChecked(), true);
      await page.getByTestId("engine-dot").uncheck();
      await wait(() => !settings.on.includes("dot"));
      assert.equal(settings.plan.model, "fixture-beta");
      catalogFailed = false; readDelay = 0;
      check("slow catalog fallback still permits revoking Dot without losing the plan");
    }

    // Gateway validation fails transiently, while Desktop's separate model/list
    // succeeds without the saved model. Do not claim a persisted reset.
    serverCatalogFailed = true; modelsAvailable = false;
    const beforeMissing = updates;
    await page.getByTestId("engine-refresh").click();
    await page.getByTestId("engine-plan-unavailable").waitFor();
    assert.equal(await page.getByTestId("engine-plan-auto").getAttribute("aria-pressed"), "false");
    assert.equal(await page.getByTestId("engine-plan-manual").getAttribute("aria-pressed"), "true");
    assert.equal(await page.getByTestId("engine-model").inputValue(), "fixture-beta");
    assert.equal(await page.getByTestId("engine-effort").inputValue(), "high");
    assert.equal(settings.plan.model, "fixture-beta");
    assert.equal(updates, beforeMissing);
    modelsAvailable = true;
    await page.getByTestId("engine-refresh").click();
    await page.getByTestId("engine-model").locator('option[value="fixture-beta"]:not([disabled])').waitFor({ state: "attached" });
    await page.getByTestId("engine-plan-unavailable").waitFor({ state: "detached" });
    assert.equal(await page.getByTestId("engine-model").inputValue(), "fixture-beta");
    check(language + ": missing renderer model preserves the saved manual selection without writing");

    const efforts = models[1].supportedReasoningEfforts;
    models[1].supportedReasoningEfforts = efforts.filter(effort => effort.reasoningEffort !== "high");
    await page.getByTestId("engine-refresh").click();
    await page.getByTestId("engine-plan-unavailable").waitFor();
    assert.equal(await page.getByTestId("engine-effort").inputValue(), "high");
    assert.equal(settings.plan.effort, "high");
    assert.equal(updates, beforeMissing);
    await page.getByTestId("engine-plan-auto").click();
    await wait(() => settings.plan === null);
    assert.equal(await page.getByTestId("engine-plan-auto").getAttribute("aria-pressed"), "true");
    models[1].supportedReasoningEfforts = efforts;
    check(language + ": missing effort remains visible until explicit Automatic is saved");

    await page.getByTestId("engine-plan-manual").click();
    await wait(() => settings.plan !== null);
    serverCatalogFailed = false; modelsAvailable = false;
    await page.getByTestId("engine-refresh").click();
    await page.getByTestId("engine-model").waitFor({ state: "detached" });
    assert.equal(await page.getByTestId("engine-plan-auto").getAttribute("aria-pressed"), "true");
    assert.equal(settings.plan, null);
    check(`${language}: a removed planning model returns to automatic`);
    modelsAvailable = true; catalogFailed = true;
    await page.getByTestId("engine-refresh").click();
    await page.getByTestId("engine-plan").getByRole("status").waitFor();
    assert.equal(await page.getByTestId("engine-plan-manual").isDisabled(), true);
    assert.equal(await page.getByTestId("engine-codex").isDisabled(), false);
    await close(page);
    await stage.selectOption("review");
    assert.equal(await model.inputValue(), "fixture-beta");
    assert.equal(await effort.inputValue(), "medium");
    assert.equal(await model.isEnabled(), true);
    assert.equal(await effort.isEnabled(), true);
    assert.equal(await model.locator('option[value="fixture-beta"]').isDisabled(), true);
    assert.equal(await effort.locator('option[value="medium"]').isDisabled(), true);
    const beforeReset = structuredClone(settings);
    const beforeResetUpdates = updates;
    await model.selectOption("");
    await wait(() => !settings.stages.review);
    delete beforeReset.stages.review;
    assert.deepEqual(settings, beforeReset);
    assert.equal(updates, beforeResetUpdates + 1);
    await wait(async () => await model.inputValue() === "");
    assert.equal(await model.isDisabled(), true);
    assert.equal(await effort.isDisabled(), true);
    await stage.selectOption("build");
    await effort.selectOption("");
    await wait(() => !settings.stages.build);
    delete beforeReset.stages.build;
    assert.deepEqual(settings, beforeReset);
    assert.equal(updates, beforeResetUpdates + 2);
    catalogFailed = false;
    await open(page);
    check(`${language}: catalog failure permits explicit Auto only, preserving other stages and permissions`);

    // A different window revokes dot. The stale page's unrelated edit must not restore permission.
    await page.getByTestId("engine-refresh").click();
    await page.getByTestId("engine-dot").check();
    await wait(() => settings.on.includes("dot"));
    settings = { ...settings, on: settings.on.filter(engine => engine !== "dot") };
    await page.getByTestId("engine-codex").uncheck();
    await page.getByTestId("engine-settings").getByRole("alert").waitFor();
    assert.deepEqual(settings.on, ["codex"]);
    assert.equal(await page.getByTestId("engine-codex").isDisabled(), true);
    await page.getByTestId("engine-refresh").click();
    await wait(async () => !await page.getByTestId("engine-codex").isDisabled());
    check(`${language}: stale updates cannot restore revoked dot permission`);

    rejectWrite = true;
    await page.getByTestId("engine-codex").uncheck();
    await page.getByTestId("engine-settings").getByRole("alert").waitFor();
    const count = updates;
    await page.waitForTimeout(100);
    assert.equal(updates, count);
    rejectWrite = false;
    await page.getByTestId("engine-refresh").click();
    check(`${language}: uncertain saves disable editing without retrying`);

    // Narrow hidden window, large text: control rows remain within the scroll area.
    const window = await app.browserWindow(page);
    await window.evaluate(own => own.setSize(800, 600));
    await page.evaluate(() => window.akra.settings.set({ fonts: { ui: 24 } }));
    await page.waitForFunction(() => document.documentElement.style.getPropertyValue("--text-m") === "24px");
    assert.deepEqual(await page.locator('[data-testid^="settings-row-engine"]').evaluateAll(rows => rows.filter(row => row.scrollWidth > row.clientWidth + 1).map(row => row.dataset.testid)), []);
    check(`${language}: large text and narrow layout do not overflow`);

    supported = false;
    await page.getByTestId("engine-refresh").click();
    await page.getByTestId("engine-settings").getByRole("status").waitFor();
    assert.equal(await page.getByTestId("engine-codex").isDisabled(), true);
    await page.getByTestId("settings-search").fill(language === "ko" ? "테마" : "Theme");
    assert.equal(await page.getByTestId("settings-theme").getByRole("button").first().isEnabled(), true);
    check(`${language}: old Gateway disables only engine settings`);
    supported = true;
    settings = { on: ["codex"], dotId: null, plan: null };
    await app.close(); app = undefined;
  }
  const methods = [...gateway.receivedMethods, ...gateway.remoteReceivedMethods];
  assert.equal(methods.some(method => ["turn/start", "turn/steer", "akra/dots/throw", "akra/dots/send"].includes(method)), false);
  check("no real or fake model turns or dot messages were sent");
} finally {
  await app?.close(); await gateway.close();
  rmSync(userData, { recursive: true, force: true, maxRetries: 5 });
}
