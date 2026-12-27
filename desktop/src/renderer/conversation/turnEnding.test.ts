import { describe, expect, it } from "vitest";

import { fileMessage } from "./fileAttachment";
import { appendText } from "./quote";
import { applyNotification, type Transcript } from "./transcript";
import { turnImages, turnInput, turnProblem } from "./turnEnding";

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
