// 서버 요청 화면 회귀. 합성 녹화와 가짜 Gateway만 사용하며 실제 codex/모델은 호출하지 않는다.
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);

const failures = [];
const check = (name, ok, detail = "") => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${!ok && detail ? ` | ${detail}` : ""}`);
  if (!ok) failures.push(name);
};

let lastRequest;
const answeredWrites = [];
function recordingWith(folder, method, params, additionalRequests = []) {
  let requestId;
  const lines = readFileSync(fake.APPROVAL_TURN_RECORDING, "utf8").split(/\r?\n/).filter(Boolean).flatMap((line) => {
    const entry = JSON.parse(line);
    const message = JSON.parse(entry.text);
    if (entry.direction === "gateway" && message.method === "item/commandExecution/requestApproval") {
      const { threadId, turnId, itemId } = message.params;
      requestId = String(message.id);
      lastRequest = { threadId, turnId };
      const requests = [{ method, id: message.id, params }, ...additionalRequests];
      return requests.map((request) => JSON.stringify({
        ...entry, text: JSON.stringify({ ...request, params: { threadId, turnId, itemId, ...request.params } }),
      }));
    }
    return [JSON.stringify(entry)];
  });
  const path = join(folder, `${method.replaceAll("/", "-")}.jsonl`);
  writeFileSync(path, lines.join("\n"));
  return { path, requestId };
}

const permissions = {
  network: { enabled: true },
  fileSystem: {
    read: null, write: null, entries: [
      { path: { type: "path", path: "/workspace/source" }, access: "read" },
      { path: { type: "glob_pattern", pattern: "/workspace/build/**" }, access: "write" },
      { path: { type: "special", value: { kind: "project_roots", subpath: "secrets" } }, access: "deny" },
    ],
  },
};
const permissionParams = { environmentId: "local", startedAtMs: 0, cwd: "/work/example-app", reason: "needs access", permissions };
const noNetwork = { permissions: {}, scope: "turn" };
const question = { id: "q1", header: "Note", question: "Enter a note", isOther: false, isSecret: false, options: null };

const shell = "'C:\\Program Files\\WindowsApps\\Example.Runtime.v26-1218-836-0_26.1218.836.0_x64__abcdefghijklm\\native\\powershell\\pwsh.exe' -Command ";
const cases = [
  {
    name: "command with its shell",
    method: "item/commandExecution/requestApproval",
    params: { startedAtMs: 0, cwd: "/work/example-app", reason: null, command: `${shell}'git push origin main'`, commandActions: [{ type: "unknown", command: "git push origin main" }] },
    answer: async (card, page) => {
      check("the composer says where the approval is answered", (await page.getByTestId("composer-input").getAttribute("placeholder")).startsWith("위 승인에는 카드에서 답하세요."));
      check("the card shows the command without the shell", (await card.locator(".approval-command").first().innerText()) === "$ git push origin main");
      await page.mouse.move(700, 300); // 포인터가 목록 위에 있으면 이유의 줄이 생기지 않는다.
      await page.getByTestId("thread-reason").filter({ hasText: "승인 필요 · git push origin main" }).waitFor({ timeout: 10_000 });
      check("the sidebar names the command that waits", true);
      const full = card.getByTestId("full-command");
      await full.locator("summary").click();
      check("the whole command is one click away", (await full.locator("pre").innerText()) === `${shell}'git push origin main'`);
      await card.getByTestId("approval-accept").click();
    },
    expected: { decision: "accept" },
  },
  {
    name: "long command",
    method: "item/commandExecution/requestApproval",
    params: { startedAtMs: 0, cwd: "/work/example-app", reason: "moves the tables", command: Array.from({ length: 80 }, (_, index) => `node migrate.mjs --table orders_${index}`).join("\n") },
    answer: async (card) => {
      const allow = card.getByTestId("approval-accept"), more = card.getByTestId("approval-more"), box = card.getByTestId("approval-body");
      // 실제로 누를 수 있는 자리인지 본다. 스크롤 영역 밖에 있거나 다른 것에 가려지면 그 자리에 단추가 없다.
      const reachable = () => allow.evaluate((button) => {
        const { left, top, height } = button.getBoundingClientRect();
        return button.contains(document.elementFromPoint(left + 8, top + height / 2));
      });
      await card.page().waitForFunction(() => document.querySelector(".approvals").getAnimations({ subtree: true }).length === 0);
      check("the answer buttons of a long command are in view without scrolling", await box.evaluate(({ scrollTop, scrollHeight, clientHeight }) => scrollTop === 0 && scrollHeight > clientHeight * 2) && await reachable());
      await more.waitFor({ state: "visible" });
      await box.evaluate((element) => { element.scrollTop = element.scrollHeight; });
      await more.waitFor({ state: "hidden" });
      check("the end of the command is above the buttons after scrolling", await reachable() && await card.locator("p").evaluate((reason, button) => reason.getBoundingClientRect().bottom <= button.getBoundingClientRect().top, await allow.elementHandle()));
      // 긴 초안이 있어도 대화, 명령의 첫 줄, 답하는 단추, 보내기 단추가 함께 보인다. 확대하면 명령부터 줄지만 사라지지 않는다.
      const page = card.page(), input = page.getByTestId("composer-input"), draft = Array.from({ length: 20 }, (_, index) => `${index + 1}째 줄`).join("\n");
      await box.evaluate((element) => { element.scrollTop = 0; });
      await input.fill(draft);
      const room = () => page.evaluate(() => {
        const rect = (selector) => document.querySelector(selector).getBoundingClientRect();
        const seen = (selector) => { const { left, top, height } = rect(selector); return !!document.elementFromPoint(left + 12, top + Math.min(height, 40) / 2)?.closest(selector); };
        return { zoom: document.querySelector(".main-view").currentCSSZoom, conversation: rect(".conversation-wrap").height, command: rect(".approval-body").height,
          seen: [".approval-command", '[data-testid="approval-accept"]', '[data-testid="composer-send"]'].filter((selector) => !seen(selector)) };
      });
      const fits = async (steps, zoom) => {
        await page.evaluate((ways) => { for (const way of ways) window.akra.zoom.step("thread", way); }, steps);
        let now;
        for (let wait = 0; wait < 100; wait += 1) {
          now = await room();
          if (now.zoom === zoom && now.conversation >= 119 && now.command >= 40 * zoom && now.seen.length === 0) return true;
          await page.waitForTimeout(50);
        }
        console.log(zoom, JSON.stringify(now));
        return false;
      };
      check("a long draft leaves room for the conversation, the command, and the answer", await fits(["reset"], 1));
      check("the same at 125%", await fits(["in", "in"], 1.25));
      check("the same at 150%", await fits(["in"], 1.5));
      await page.evaluate(() => window.akra.zoom.step("thread", "reset"));
      check("the draft is unchanged", await input.inputValue() === draft);
      await input.fill("");
      await allow.click();
    },
    expected: { decision: "accept" },
  },
  {
    name: "two long commands",
    method: "item/commandExecution/requestApproval",
    params: { startedAtMs: 0, cwd: "/work/example-app", reason: "first", command: Array.from({ length: 13 }, (_, index) => `node first.mjs --step ${index}`).join("\n") },
    additionalRequests: [{ id: "second-command", method: "item/commandExecution/requestApproval",
      params: { startedAtMs: 0, cwd: "/work/example-app", reason: "second", command: Array.from({ length: 60 }, (_, index) => `node second.mjs --step ${index}`).join("\n") } }],
    answer: async (_card, page) => {
      const box = page.getByTestId("approvals"), second = page.getByTestId("approval").nth(1);
      await second.waitFor();
      // 단추가 그 카드의 제목이나 명령의 첫 줄을 덮으면 무엇을 허용하는지 알 수 없다.
      const covered = await box.evaluate(async (element) => {
        const found = [];
        for (let top = 0; top <= element.scrollHeight - element.clientHeight + 20; top += 20) {
          element.scrollTop = top;
          await new Promise(requestAnimationFrame);
          for (const card of element.querySelectorAll("[data-testid=approval]")) {
            const button = card.querySelector("[data-testid=approval-accept]").getBoundingClientRect(), first = card.querySelector(".approval-command").getBoundingClientRect();
            if (button.top < card.getBoundingClientRect().top + 60 || button.top < Math.min(first.top + 20, first.bottom)) found.push(top);
          }
        }
        return found;
      });
      check("the answer buttons never cover the title or the command of their own card", covered.length === 0, `scroll positions ${covered}`);
      await second.getByTestId("approval-accept").click();
      await page.getByTestId("approval").filter({ hasText: "second.mjs" }).waitFor({ state: "detached" });
      await page.getByTestId("approval-decline").click();
    },
    expectedById: (first) => ({ [first]: { decision: "decline" }, "second-command": { decision: "accept" } }),
  },
  {
    name: "two short commands",
    method: "item/commandExecution/requestApproval",
    params: { startedAtMs: 0, cwd: "/work/example-app", reason: "first", command: "node first.mjs" },
    answer: async (card, page, gateway) => {
      const allow = page.getByTestId("approval-accept"), center = async (button) => { const { x, y, width, height } = await button.boundingBox(); return [x + width / 2, y + height / 2]; };
      await allow.click({ trial: true });
      const place = await center(allow);
      await page.mouse.move(...place);
      const { threadId, turnId } = lastRequest;
      gateway.sendServerRequest("local", { id: "late-command", method: "item/commandExecution/requestApproval",
        params: { threadId, turnId, itemId: "late", startedAtMs: 0, cwd: "/work/example-app", reason: "late", command: "node late.mjs" } });
      await card.nth(1).waitFor();
      check("a new card takes the place of the button", JSON.stringify(await center(allow.nth(1))) === JSON.stringify(place));
      await page.mouse.click(...place);
      await allow.nth(1).click({ trial: true });
      check("a click at the moment when a card comes answers nothing", await card.count() === 2 && gateway.answeredRequests.length === 0);
      await page.mouse.dblclick(...place);
      await allow.click({ trial: true });
      check("a double click answers only the card that was there", await card.count() === 1 && await card.getByText("node first.mjs").count() === 1);
      // ChatGPT 도구의 카드는 화면 위에 떠 있다. 쉬는 동안의 클릭이 뒤로 빠지지 않아야 한다.
      const write = page.getByTestId("mcp-write-approve"), box = page.getByTestId("mcp-write-approvals");
      for (const id of ["one", "two"]) gateway.sendAppServerNotification("akra/mcp/writeApproval/requested", { id, server: "docs", tool: "write", arguments: { id } });
      await page.waitForFunction(() => {
        const last = [...document.querySelectorAll('[data-testid="mcp-write-approve"]')][1]?.getBoundingClientRect();
        if (last) globalThis.behind = !document.elementFromPoint(last.x + 5, last.y + 5)?.closest('[data-testid="mcp-write-approvals"]');
        return last;
      });
      check("a click on a new tool card does not reach the screen behind it", !await page.evaluate(() => globalThis.behind));
      await write.nth(1).click({ trial: true });
      await page.mouse.dblclick(...await center(write.nth(1)));
      await write.click({ trial: true });
      check("a double click answers only one tool card", await box.getByTestId("mcp-write-approval").count() === 1 && answeredWrites.length === 1);
      await write.click();
      await box.waitFor({ state: "detached" });
      await page.getByTestId("approval-decline").click();
    },
    expectedById: (first) => ({ [first]: { decision: "decline" }, "late-command": { decision: "accept" } }),
  },
  {
    name: "permissions",
    method: "item/permissions/requestApproval",
    params: permissionParams,
    answer: async (card) => {
      const detail = await card.getByTestId("approval-permissions").textContent();
      check("the permission card exposes network, every path and access mode",
        ["네트워크", "/workspace/source", "/workspace/build/**", "project_roots", "secrets", "(read)", "(write)", "(deny)"].every((text) => detail.includes(text)));
      await card.getByTestId("approval-acceptForSession").click();
    },
    expected: { permissions, scope: "session" },
  },
  {
    name: "user input",
    method: "item/tool/requestUserInput",
    params: { isBlocking: true, autoResolutionMs: null, questions: [{ id: "q1", header: "Branch", question: "Which branch?\n\n```\ngit branch\n```", isOther: true, isSecret: false, options: [{ label: "main", description: "default" }] }] },
    answer: async (card, page) => {
      check("the first choice, which the model recommends, is chosen", await card.getByLabel("main").isChecked());
      check("a question of the model does not say approval", await page.getByTestId("approval-badge").count() === 0
        && await page.getByTestId("question-badge").count() === 1 && (await page.locator(".working").innerText()).startsWith("답을 기다리는 중"));
      await page.mouse.move(700, 300);
      await page.getByTestId("thread-reason").filter({ hasText: "답변 필요 · Which branch?" }).waitFor({ timeout: 10_000 });
      await page.getByRole("button", { name: "질문으로 이동" }).click();
      check("the keyboard goes to the question", await card.getByLabel("main").evaluate((input) => input === document.activeElement));
      // 답을 정하려고 다른 화면에 다녀온다.
      await card.getByLabel("직접 입력").check();
      check("an empty answer cannot be sent", await card.getByTestId("user-input-submit").isDisabled());
      check("the composer says where the question is answered", (await page.getByTestId("composer-input").getAttribute("placeholder")).startsWith("위 질문에는 카드에서 답하세요."));
      await card.getByTestId("user-input-text").fill("release/1.2");
      await lookElsewhere(card, page);
      check("a written answer stays while the user looks elsewhere", await card.getByTestId("user-input-text").inputValue() === "release/1.2");
      await card.getByLabel("main").check();
      await lookElsewhere(card, page);
      check("a chosen answer stays too", await card.getByLabel("main").isChecked() && await card.getByTestId("user-input-text").count() === 0);
      await card.getByTestId("user-input-submit").click();
    },
    expected: { answers: { q1: { answers: ["main"] } } },
  },
  {
    name: "secret user input with the other send key",
    method: "item/tool/requestUserInput",
    params: { isBlocking: true, autoResolutionMs: null, questions: [question, { ...question, id: "q2", question: "Enter a token", isSecret: true }] },
    answer: async (card, page) => {
      await page.evaluate(() => new Promise((done) => {
        const stop = window.akra.settings.onChanged(() => { stop(); setTimeout(done); });
        void window.akra.settings.set({ sendKey: "mod-enter" });
      }));
      const [note, token] = [card.getByTestId("user-input-text").first(), card.getByTestId("user-input-text").last()];
      await token.fill("secret");
      await note.fill("a");
      await note.press("End");
      await note.press("Enter");
      await note.pressSequentially("b");
      check("Enter is a new line in an answer", await note.inputValue() === "a\nb");
      await token.press("Enter");
      await page.waitForTimeout(300);
      check("Enter does not send a secret answer", await card.getByTestId("user-input-submit").isEnabled() && await token.inputValue() === "secret");
      await token.press("ControlOrMeta+Enter");
    },
    expected: { answers: { q1: { answers: ["a\nb"] }, q2: { answers: ["secret"] } } },
  },
  {
    name: "MCP elicitation",
    method: "mcpServer/elicitation/request",
    params: { serverName: "notion", mode: "form", _meta: null, message: "Pick a page", requestedSchema: { type: "object", properties: { page: { type: "string", title: "Page", enum: ["a", "b"] }, count: { type: "integer", title: "Count" } }, required: ["page"] } },
    answer: async (card, page) => {
      await card.locator("label", { hasText: "Page" }).locator("select").selectOption({ label: "b" });
      await lookElsewhere(card, page);
      await card.locator("label", { hasText: "Count" }).locator("input").fill("3");
      await card.getByTestId("elicitation-accept").click();
    },
    expected: { action: "accept", content: { page: "b", count: 3 }, _meta: null },
  },
  {
    name: "MCP tool approval",
    method: "mcpServer/elicitation/request",
    params: { serverName: "linear", mode: "form", message: 'Allow the linear MCP server to run tool "create_issue"?', requestedSchema: { type: "object", properties: {} },
      _meta: { codex_approval_kind: "mcp_tool_call", persist: ["session", "always"], tool_params: { title: "주문 이력 조회가 느립니다", description: "첫 줄\n둘째 줄", labels: ["bug", "db"], priority: 2 } } },
    answer: async (card, page) => {
      const sent = await card.getByTestId("approval-params").innerText();
      check("the card names the tool and says how far the session answer goes", await card.getByText("linear · create_issue", { exact: true }).count() === 1
        && await card.getByText("보낼 값이 달라도 이 도구를 다시 묻지 않습니다", { exact: false }).count() === 1);
      check("the card shows every value that the tool gets", ["title", "주문 이력 조회가 느립니다", "첫 줄\n둘째 줄", '"bug"', "priority", "2"].every((text) => sent.includes(text)), sent);
      await page.mouse.move(700, 300);
      await page.getByTestId("thread-reason").filter({ hasText: "승인 필요 · linear · create_issue" }).waitFor({ timeout: 10_000 });
      await page.getByRole("button", { name: "승인으로 이동" }).click();
      check("the keyboard goes to the decision", await card.locator("[data-approval-decisions]").evaluate((element) => element === document.activeElement));
      await card.getByTestId("approval-acceptForSession").click();
    },
    expected: { action: "accept", content: null, _meta: { persist: "session" } },
  },
  {
    name: "MCP address",
    method: "mcpServer/elicitation/request",
    params: { serverName: "fixture", mode: "url", _meta: null, message: "Sign in", url: "https://example.invalid/sign-in?state=1", elicitationId: "e1" },
    answer: async (card, page) => {
      const link = card.getByTestId("elicitation-url");
      check("the address is shown whole and opens in the browser", await link.innerText() === "https://example.invalid/sign-in?state=1"
        && await link.getAttribute("href") === "https://example.invalid/sign-in?state=1" && await link.getAttribute("target") === "_blank");
      await page.getByRole("button", { name: "질문으로 이동" }).click();
      check("the keyboard goes to the address, not to the button that says it is done", await link.evaluate((element) => element === document.activeElement));
      await card.getByTestId("elicitation-accept").click();
    },
    expected: { action: "accept", content: null, _meta: null },
  },
  {
    name: "constrained MCP elicitation",
    method: "mcpServer/elicitation/request",
    params: { serverName: "fixture", mode: "form", _meta: null, message: "Constrained values", requestedSchema: {
      type: "object", properties: {
        count: { type: "integer", title: "Count", minimum: 2, maximum: 4, default: 3 },
        text: { type: "string", title: "Text", minLength: 2, maxLength: 3, default: "ok" },
        tags: { type: "array", title: "Tags", minItems: 1, maxItems: 2, items: { type: "string", enum: ["a", "b", "c"] } },
      }, required: ["count", "text", "tags"],
    } },
    answer: async (card, _page, gateway) => {
      const reject = async (label) => {
        await card.getByTestId("elicitation-accept").click();
        await card.getByTestId("elicitation-error").waitFor({ state: "visible" });
        check(label + " keeps the request open without responding", gateway.answeredRequests.length === 0 && await card.count() === 1);
      };
      await reject("minItems");
      for (const option of ["a", "b", "c"]) await card.getByRole("checkbox", { name: option, exact: true }).check();
      await reject("maxItems");
      await card.getByRole("checkbox", { name: "c", exact: true }).uncheck();
      await card.locator("label", { hasText: "Count" }).locator("input").fill("1");
      await reject("minimum");
      await card.locator("label", { hasText: "Count" }).locator("input").fill("3");
      await card.locator("label", { hasText: "Text" }).locator("input").fill("x");
      await reject("minLength");
      await card.locator("label", { hasText: "Text" }).locator("input").fill("😀😀");
      await card.getByTestId("elicitation-accept").click();
    },
    expected: { action: "accept", content: { count: 3, text: "😀😀", tags: ["a", "b"] }, _meta: null },
  },
  {
    name: "MCP empty values and defaults",
    method: "mcpServer/elicitation/request",
    params: { serverName: "fixture", mode: "form", _meta: null, message: "Default values", requestedSchema: {
      type: "object", properties: {
        empty: { type: "string" },
        array: { type: "array", items: { enum: ["a"] } },
        selection: { type: "string", enum: ["", "x"], default: "" },
        flag: { type: "boolean", default: false },
        count: { type: "integer", default: 0, minimum: null, maximum: null },
        optionalText: { type: "string", minLength: 2 },
        optionalTags: { type: "array", minItems: 1, items: { enum: ["a"] } },
      }, required: ["empty", "array", "selection", "flag", "count"],
    } },
    answer: async (card) => { await card.getByTestId("elicitation-accept").click(); },
    expected: { action: "accept", content: { empty: "", array: [], selection: "", flag: false, count: 0 }, _meta: null },
  },
  {
    name: "unsupported MCP constraint",
    method: "mcpServer/elicitation/request",
    params: { serverName: "fixture", mode: "openai/form", _meta: null, message: "Unsupported pattern", requestedSchema: {
      type: "object", properties: { text: { type: "string", pattern: "^[a-z]+$" } },
    } },
    answer: async (card) => {
      check("unsupported constraints cannot be partially accepted", await card.getByTestId("elicitation-unsupported").count() === 1 && await card.getByTestId("elicitation-accept").count() === 0);
      await card.getByTestId("elicitation-cancel").click();
    },
    expected: { action: "cancel", content: null, _meta: null },
  },
  {
    name: "concurrent approval and forms",
    method: "item/permissions/requestApproval",
    params: permissionParams,
    additionalRequests: [
      { id: "review-permission-second", method: "item/permissions/requestApproval", params: permissionParams },
      { id: "review-question", method: "item/tool/requestUserInput", params: { isBlocking: true, autoResolutionMs: null, questions: [question] } },
      { id: "review-elicitation", method: "mcpServer/elicitation/request", params: { serverName: "fixture", mode: "form", _meta: null, message: "Enter metadata", requestedSchema: { type: "object", properties: { note: { type: "string", title: "Metadata" } } } } },
    ],
    answer: async (_cards, page, gateway) => {
      const settle = () => page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      await page.getByTestId("user-input-text").press("Control+Enter");
      await settle();
      check("Ctrl+Enter in a user-input form never grants the earlier permission card", await page.getByTestId("approval-permissions").count() === 2
        && gateway.answeredRequests.every((reply) => reply.requestId === "review-question"));
      await page.locator("label", { hasText: "Metadata" }).locator("input").press("Control+Backspace");
      await settle();
      check("Ctrl+Backspace in an empty elicitation form never rejects the earlier permission card", await page.getByTestId("approval-permissions").count() === 2
        && gateway.answeredRequests.every((reply) => reply.requestId === "review-question"));
      const composer = page.getByTestId("composer-input");
      await composer.fill("실행 전에 계획만 먼저 설명해 주세요");
      await composer.press("Control+Enter");
      await settle();
      const queued = page.getByTestId("queued-inputs");
      check("the composer reserves the text and does not authorize a pending command", await page.getByTestId("approval-permissions").count() === 2
        && await composer.inputValue() === "" && (await queued.innerText()).includes("실행 전에 계획만 먼저 설명해 주세요"));
      await queued.getByRole("button", { name: "삭제" }).click();
      await composer.press("Control+Backspace");
      await composer.press("Control+Enter");
      await settle();
      check("empty composer cannot decide either request", await page.getByTestId("approval-permissions").count() === 2);
      await composer.fill("아직 보내지 않을 초안");
      const controls = page.locator("[data-approval-decisions]");
      await controls.nth(1).focus();
      await controls.nth(1).dispatchEvent("keydown", { key: "Enter", ctrlKey: true, isComposing: true });
      await controls.nth(1).dispatchEvent("keydown", { key: "Enter", ctrlKey: true, repeat: true });
      await settle();
      check("IME and key repeat cannot grant permission", await controls.count() === 2);
      await page.keyboard.down("Control");
      await page.keyboard.down("Backspace");
      await page.keyboard.down("Backspace");
      await page.keyboard.up("Backspace");
      await page.keyboard.up("Control");
      check("holding decline cannot delete the draft", await composer.inputValue() === "아직 보내지 않을 초안");
      await settle();
      check("decline targets the second card and restores typing focus", await controls.count() === 1
        && await composer.evaluate(el => el === document.activeElement));
      await page.getByRole("button", { name: "승인으로 이동" }).press("Enter");
      check("focus moves to the remaining decision", await controls.evaluate(el => el === document.activeElement));
      await page.keyboard.down("Control");
      await page.keyboard.down("Enter");
      await page.keyboard.up("Control");
      await page.keyboard.down("Enter");
      await page.keyboard.up("Enter");
      check("holding accept cannot send the draft", await composer.inputValue() === "아직 보내지 않을 초안");
      await settle();
      check("the focused permission is accepted and focus returns", await controls.count() === 0
        && await composer.evaluate(el => el === document.activeElement));
      if (await page.getByTestId("user-input-skip").count()) await page.getByTestId("user-input-skip").click();
      await page.getByTestId("elicitation-cancel").click();
    },
    expectedById: (first) => ({
      [first]: { permissions, scope: "turn" },
      "review-permission-second": noNetwork,
      "review-question": { answers: {} },
      "review-elicitation": { action: "cancel", content: null, _meta: null },
    }),
  },
];

async function lookElsewhere(card, page) {
  await page.getByTestId("new-thread").first().click();
  await card.waitFor({ state: "detached" });
  await page.getByTestId("thread-entry").first().click();
  await card.waitFor();
}

const folder = mkdtempSync(join(tmpdir(), "akra-e2e-server-requests-"));
try {
  for (const testCase of cases) {
    const userData = mkdtempSync(join(folder, "user-data-"));
    const endpoint = fake.uniqueTestEndpoint();
    const recording = recordingWith(folder, testCase.method, testCase.params, testCase.additionalRequests);
    const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, recording.path], { appServer(method, params) {
      if (method === "akra/mcp/writeApproval/answer") { answeredWrites.push(params.id); return { result: {} }; }
    } });
    const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
    delete env.ELECTRON_RUN_AS_NODE;
    const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
    try {
      const page = await app.firstWindow();
      await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
      await page.getByTestId("thread-entry").first().click();
      const card = page.getByTestId("approval");
      await card.first().waitFor({ timeout: 15_000 });
      check(`the ${testCase.name} request shows a card above the composer`, (await page.getByTestId("approvals").count()) === 1);
      await testCase.answer(card, page, gateway);
      await card.first().waitFor({ state: "detached", timeout: 5_000 });
      const expectedById = testCase.expectedById?.(recording.requestId) ?? { [recording.requestId]: testCase.expected };
      const deadline = Date.now() + 5_000;
      while (gateway.answeredRequests.length < Object.keys(expectedById).length && Date.now() < deadline) await new Promise((resolve) => setTimeout(resolve, 50));
      const actualById = Object.fromEntries(gateway.answeredRequests.map((reply) => [reply.requestId, reply.result]));
      check(`the ${testCase.name} answers reach the matching server requests`,
        Object.keys(actualById).length === Object.keys(expectedById).length
        && Object.entries(expectedById).every(([id, result]) => JSON.stringify(actualById[id]) === JSON.stringify(result)),
        JSON.stringify(actualById));
    } catch (error) {
      check(`the ${testCase.name} flow finished without error (${String(error).split("\n")[0]})`, false);
    } finally {
      const exited = new Promise((resolve) => app.process().once("exit", resolve));
      for (const window of app.windows()) await window.close();
      await Promise.race([exited, new Promise((resolve) => setTimeout(resolve, 10_000))]);
      await gateway.close();
    }
  }
} finally {
  rmSync(folder, { recursive: true, force: true, maxRetries: 5 });
}
process.exit(failures.length === 0 ? 0 : 1);
