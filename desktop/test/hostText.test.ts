// ChatGPT host 와 Claude host 의 글은 커널의 표와 짝이 맞고, 읽는 자리에서 화면의 말이 된다 (plan 60 §4.3).
import { readFileSync } from "node:fs";
import { join } from "node:path";

import { afterEach, expect, it } from "vitest";

import { toPendingApproval } from "../src/renderer/conversation/approvals";
import { chatgptProblem } from "../src/renderer/conversation/turnEnding";
import { JsonRpcClient } from "../src/renderer/rpc/jsonRpcClient";
import { publicationText } from "../src/renderer/session/goalControl";
import { turnErrorText } from "../src/renderer/session/goalText";
import { hostText } from "../src/renderer/session/hostText";
import { setLanguage } from "../src/shared/i18n";
import { hostText as english } from "../src/shared/i18n/en/hostText";

afterEach(() => setLanguage("ko"));

it("has the English of every code of the kernel", () => {
  const source = readFileSync(join(import.meta.dirname, "../../crates/domain/src/domain/host_text.rs"), "utf8");
  const body = /pub enum HostText \{([^]*?)\n {4}\}/.exec(source)![1]!;
  const snake = (name: string) => name.replace(/(?<!^)(?=[A-Z])/g, "_").toLowerCase();
  const sent = [...body.matchAll(/(\w+) =>\s*(?:\{\s*)?("(?:[^"\\]|\\.)*")/g)].map(([, name, text]) => [`hostText.${snake(name!)}`, JSON.parse(text!)]);
  expect(sent.length).toBe(30);
  expect(Object.entries(english).map(([key, text]) => [key, text.replace(/\{[ab]\}/g, "{}")])).toEqual(sent);
});

it("shows an approval of both hosts, and keeps the words of the page", () => {
  const ids = { threadId: "t", turnId: "u", itemId: "i" };
  const claude = (own?: unknown) => toPendingApproval("item/commandExecution/requestApproval", { ...ids, reason: "Sent reason", hostText: own }, 1)?.reason;
  expect(claude({ code: "unsandboxed" })).toBe("허용하면 sandbox 밖에서 실행할 수 있습니다. 이 PC 의 파일과 네트워크에 접근합니다.");
  expect(claude()).toBe("Sent reason");
  const card = (akraMessage?: unknown) => toPendingApproval("mcpServer/elicitation/request", { ...ids, serverName: "Tunnel", message: "Sent message", akraMessage, requestedSchema: { type: "object", properties: {} } }, 1)?.elicitation?.message;
  const own = { lead: { code: "use_app", values: ["Tunnel"] }, details: "rm -rf {a}", note: { code: "card_answer" } };
  expect(card(own)).toMatch(/^ChatGPT 가 Tunnel 를 쓰려 합니다\.\n\nrm -rf \{a\}\n\nChatGPT 페이지의 승인 카드를/);
  expect(card()).toBe("Sent message");
  // 한 부분이라도 모르면 받은 글 전체를 보인다. 일부만 보이고 묻지 않는다.
  expect(card({ ...own, note: { code: "from_a_newer_gateway" } })).toBe("Sent message");
  expect(card({ ...own, lead: { code: "use_app" } })).toBe("Sent message");
  expect(card({ ...own, details: ["rm"] })).toBe("Sent message");
  expect(card({ ...own, details: null })).not.toContain("rm");
  for (const values of [undefined, [], [1], ["a", "b"]]) expect(hostText("sent", { code: "edit_file", values })).toBe("sent");
  setLanguage("en");
  expect(card(own)).toMatch(/^ChatGPT asks to use Tunnel\.\n\nrm -rf/);
});

it("shows the error of a turn, and still knows that nothing was sent", () => {
  const tunnel = { message: "Sent error", goalText: { code: "turn_no_tunnel_lease" } };
  const login = { message: "Sent error", goalText: { code: "turn_not_ready", values: [{ text: "Sent reason", code: "login_required" }, { text: "goal_login_required" }] } };
  for (const language of ["ko", "en"] as const) {
    setLanguage(language);
    expect(chatgptProblem(turnErrorText(tunnel))?.unsent).toBe(true);
    expect(turnErrorText(login)).toMatch(language === "ko" ? /미전송 \(goal_login_required\)$/ : /Not sent \(goal_login_required\)$/);
  }
  expect(turnErrorText({ message: "stream disconnected" })).toBe("stream disconnected");
  expect(turnErrorText(null)).toBeNull();
});

it("shows the refusal of a request", async () => {
  const sent: string[] = [];
  const client = new JsonRpcClient((message: string) => { sent.push(message); });
  const refused = client.request("turn/start", {});
  const { id } = JSON.parse(sent[0]!) as { id: number };
  client.handleText(JSON.stringify({ jsonrpc: "2.0", id, error: { code: -32602, message: "Sent error", data: { hostText: { code: "open_elsewhere", values: ["42"] } } } }));
  await expect(refused).rejects.toMatchObject({ code: -32602, message: "이 대화는 다른 Claude Code (pid 42) 에 열려 있습니다. 그쪽을 끝낸 다음 보내세요." });
  expect(hostText("sent", { code: "from_a_newer_gateway" })).toBe("sent");
});

it("shows the notice before a goal is published, and keeps the words that go to GitHub", () => {
  const issues = [{ title: "계획", body: "Akra 실행 계획", kept: null }, { title: "작업", body: null, kept: { number: 7, title: "옛 제목" } }];
  const sent = { preview: "Sent preview", urls: [], previewText: { head: "octo · a/b · public", issues } };
  expect(publicationText(sent)).toBe("octo · a/b · public\n이슈와 상하위·선행 관계를 등록합니다. 본문에 중복 방지용 임의 식별자가 포함됩니다.\n\n계획\nAkra 실행 계획\n\n작업\n기존 #7 · 옛 제목 · 본문 유지");
  setLanguage("en");
  expect(publicationText(sent)).toContain("작업\nExisting #7 · 옛 제목 · Body not changed");
  expect(publicationText({ preview: "Sent preview", urls: [] })).toBe("Sent preview");
});
