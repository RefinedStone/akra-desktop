import { describe, expect, it } from "vitest";

import { fileMessage } from "./fileAttachment";
import { appendText } from "./quote";
import { applyNotification, type Transcript } from "./transcript";
import { chatgptProblem, serverMessage, turnImages, turnInput, turnProblem } from "./turnEnding";

const transcript: Transcript = {
  threadId: "t", title: "", cwd: "", status: null, olderTurnsCursor: null, tokenUsage: null,
  turns: [{ id: "turn", status: "inProgress", errorMessage: null, diff: null, plan: null, startedAt: null, durationMs: null,
    items: [{ type: "agentMessage", id: "a", text: "" } as Transcript["turns"][number]["items"][number]] }],
};
const error = (willRetry: boolean) => ({ method: "error", params: { threadId: "t", turnId: "turn", willRetry, error: { message: "Reconnecting... 2/5", codexErrorInfo: null } } });

describe("turn ending", () => {
  it("names only the errors whose meaning is clear", () => {
    expect(turnProblem("usageLimitExceeded")).toContain("사용 한도");
    expect(turnProblem("usageLimitExceeded", "오후 02:00")).toContain("오후 02:00에 초기화됩니다");
    expect(turnProblem("serverOverloaded", "오후 02:00")).not.toContain("오후 02:00");
    expect(turnProblem({ responseStreamDisconnected: { httpStatusCode: null } })).toContain("연결이 끊겼습니다");
    expect(turnProblem({ responseStreamDisconnected: { httpStatusCode: 200 } })).toContain("연결이 끊겼습니다");
    // 서버가 답했으면 네트워크를 확인하라고 하지 않는다.
    expect(turnProblem({ httpConnectionFailed: { httpStatusCode: 401 } })).toContain("로그인");
    expect(turnProblem({ responseTooManyFailedAttempts: { httpStatusCode: 429 } })).toContain("요청이 너무 많았습니다");
    expect(turnProblem({ responseStreamDisconnected: { httpStatusCode: 502 } })).toContain("서버에 오류가 났습니다");
    expect(turnProblem({ httpConnectionFailed: { httpStatusCode: 403 } })).toBeNull();
    for (const unknown of ["other", "toString", { futureError: {} }, {}, null, undefined]) expect(turnProblem(unknown)).toBeNull();
  });

  it("reads the text and the meaning of an error that the server sent as JSON", () => {
    const model = '{"type":"error","status":400,"error":{"type":"invalid_request_error","message":"The \'gpt-x\' model is not supported when using Codex with a ChatGPT account."}}';
    expect(serverMessage(model)).toBe("The 'gpt-x' model is not supported when using Codex with a ChatGPT account.");
    expect(serverMessage("Error running remote compact task: " + model)).toBe("Error running remote compact task: The 'gpt-x' model is not supported when using Codex with a ChatGPT account.");
    expect(serverMessage(JSON.stringify({ error: { message: 'Provider error 400: {"error":"no such option"}' } }))).toBe("Provider error 400: no such option");
    expect(serverMessage('{"detail":"Bad Request"}')).toBe("Bad Request");
    expect(serverMessage('{"error":"invalid_request","message":"Pick a model."}')).toBe("Pick a model.");
    for (const same of ["stream disconnected", "unexpected {token", '{"code":1}', "{}"]) expect(serverMessage(same)).toBe(same);
    expect(turnProblem("other", null, model)).toContain("다른 모델을 고르세요");
    expect(turnProblem("other", null, "The 'gpt-x' model requires a newer version of Codex.")).toContain("업데이트");
    expect(turnProblem("other", null, "The encrypted content for item rs_1 could not be verified.")).toContain("새 스레드");
    expect(turnProblem("other", null, "something else")).toBeNull();
    // 보이는 글로만 뜻을 안다.
    expect(turnProblem("other", null, JSON.stringify({ hint: "model is not supported when using Codex", message: "Bad Request" }))).toBeNull();
    for (const policy of ["cyberPolicy", "bioPolicy"] as const) expect(turnProblem(policy)).toContain("안전 정책");
  });

  // 글은 Gateway 의 `chatgpt_shim/turn.rs` 가 만드는 것과 같다.
  it("says whether ChatGPT got the message, and why it did not", () => {
    expect(chatgptProblem("the ChatGPT page did not send the message (chat_model_unavailable)")).toEqual({ unsent: true, text: "ChatGPT 에 보내지 않았습니다. 고른 모델이 ChatGPT 의 모델 목록에 없습니다. 입력창에서 다른 모델을 고르세요." });
    expect(chatgptProblem("the ChatGPT page did not send the message (chat_rate_limited); retry after 2026-12-28T09:00:00+00:00")?.text).toContain("사용 한도에 닿았습니다");
    expect(chatgptProblem("the delegated ChatGPT page is not ready (chat_host_busy). Nothing was sent.")).toMatchObject({ unsent: true, text: expect.stringContaining("다른 일을 하는 중") });
    expect(chatgptProblem("no local Desktop connection: the ChatGPT page driver lives on the local host connection. Connect Desktop to the local host and send again. Nothing was sent.")).toMatchObject({ unsent: true, text: expect.stringContaining("Gateway 에 연결되어 있지 않았습니다") });
    expect(chatgptProblem("the delegated ChatGPT page is signed in to another account, so this conversation is not continued. Nothing was sent.")).toMatchObject({ unsent: true, text: expect.stringContaining("계정") });
    // 모르는 이유는 뜻을 지어내지 않는다.
    for (const reason of ["", " (chat_new_reason)", " (toString)"]) expect(chatgptProblem("the ChatGPT page did not send the message" + reason)).toEqual({ unsent: true, text: "ChatGPT 에 보내지 않았습니다." });
    // 모델을 고르지 못한 것은 보내기 전이다. Gateway 는 화면의 실패를 먼저 보므로 다른 글로 적을 수 있다.
    expect(chatgptProblem("the ChatGPT page reported a failure (chat_model_unavailable)")).toEqual(chatgptProblem("the ChatGPT page did not send the message (chat_model_unavailable)"));
    // 글이 갔을 수 있으면 이유만 말하고, 이유의 할 일("다시 보내세요")은 말하지 않는다.
    const check = "글은 갔을 수 있습니다. 다시 보내기 전에 ChatGPT 에서 확인하세요.";
    expect(chatgptProblem("the ChatGPT page could not be recovered")).toEqual({ unsent: false, text: "답을 끝까지 읽지 못했습니다. " + check });
    expect(chatgptProblem("the ChatGPT page could not be recovered (chat_login_required)")).toEqual({ unsent: false, text: "답을 끝까지 읽지 못했습니다. ChatGPT 로그인이 풀렸습니다. " + check });
    for (const reason of ["rate_limited", "manual_action", "cloudflare", "message_too_long", "response_error"]) {
      const said = chatgptProblem(`the ChatGPT page reported a failure (chat_${reason})`)!;
      expect(said.unsent).toBe(false);
      expect(said.text).toMatch(/^ChatGPT 가 답을 마치지 못했습니다\. .*글은 갔을 수 있습니다\. 다시 보내기 전에 ChatGPT 에서 확인하세요\.$/);
      expect(said.text).not.toContain("다시 보내세요");
    }
    for (const other of [null, "stream disconnected before completion", "관찰 시간 초과 · 기존 요청의 외부 실행 종료 미확인"]) expect(chatgptProblem(other)).toBeNull();
  });

  it("gives back only the text the person wrote", () => {
    const items = [
      { type: "userMessage", id: "u1", content: [{ type: "text", text: "고쳐 줘", text_elements: [] }, { type: "localImage", path: "/a.png" }] },
      { type: "agentMessage", id: "a", text: "네" },
      { type: "userMessage", id: "u2", content: [{ type: "text", text: "시험도", text_elements: [] }] },
    ] as Transcript["turns"][number]["items"];
    expect(turnInput({ items })).toBe("고쳐 줘\n\n시험도");
    expect(turnInput({ items: [] })).toBe("");
    const url = "data:image/png;base64,AA==";
    expect(turnImages({ items: [{ type: "userMessage", id: "u", content: [{ type: "image", url }, { type: "image", url: "https://example.com/a.png" }, { type: "localImage", path: "/a.png" }] }] as unknown as typeof items })).toEqual([url]);
    const sent = (text: string) => turnInput({ items: [{ type: "userMessage", id: "u", content: [{ type: "text", text, text_elements: [] }] }] as unknown as typeof items });
    expect(sent(fileMessage("이 커밋을 봐", [], { kind: "commit", cwd: "/repo", commit: "a".repeat(40) }))).toBe("이 커밋을 봐");
    const own = JSON.stringify({ instruction: "내 설정", steps: [] }, null, 2);
    expect(sent(own)).toBe(own);
  });

  it("keeps the draft when text is added", () => {
    expect(appendText("", "이어서")).toBe("이어서");
    expect(appendText("먼저 쓴 글 \n", "이어서")).toBe("먼저 쓴 글\n\n이어서");
  });

  it("shows a retry until the turn makes progress or ends", () => {
    const retrying = applyNotification(transcript, error(true));
    expect(retrying.turns[0]?.retrying).toBe("Reconnecting... 2/5");
    expect(applyNotification(transcript, error(false)).turns[0]?.retrying).toBeUndefined();
    const delta = applyNotification(retrying, { method: "item/agentMessage/delta", params: { threadId: "t", turnId: "turn", itemId: "a", delta: "답" } });
    expect(delta.turns[0]?.retrying).toBeNull();
    const ended = applyNotification(retrying, { method: "turn/completed", params: { threadId: "t", turn: { id: "turn", status: "failed", items: [], error: { message: "x", codexErrorInfo: "serverOverloaded" } } } });
    expect(ended.turns[0]).toMatchObject({ retrying: null, errorMessage: "x", errorInfo: "serverOverloaded" });
  });
});
