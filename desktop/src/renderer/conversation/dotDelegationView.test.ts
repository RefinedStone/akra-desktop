import { describe, expect, it } from "vitest";

import type { Delegation, DotBackendStatus } from "../../shared/kernel-protocol/generated";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { dotActions, dotBarView, dotCardView, failureText, lastRequest, threadDelegation, unusable, usageText, watching } from "./dotDelegationView";
import type { TurnView } from "./transcript";

const READY: DotBackendStatus = { state: "ready", reason: null, name: "worker", circuit: "closed" };
const SENT_AT = Date.UTC(2026, 11, 16, 3, 0, 0);
function job(overrides: Partial<Delegation> = {}): Delegation {
  return {
    id: "job-1", caller: "desktop", state: "running", delivery: "accepted", phase: "working", reason: null,
    conversation_url: null, outcome_unknown: false, created_at: SENT_AT, updated_at: SENT_AT, source_thread_id: "thr-1",
    ...overrides,
  };
}
const user = (text: string) => ({ type: "userMessage", id: text, content: [{ type: "text", text, text_elements: [] }] }) as unknown as ThreadItem;
const agent = (text: string) => ({ type: "agentMessage", id: text, text }) as unknown as ThreadItem;
const turn = (items: ThreadItem[]) => ({ items }) as TurnView;

describe("dot delegation in the conversation (plan 43 variant A)", () => {
  it("finds the newest job of this thread and its last user request", () => {
    const jobs = [job({ id: "old", created_at: 1 }), job({ id: "new", created_at: 2 }), job({ id: "other", created_at: 3, source_thread_id: "thr-2" })];
    expect(threadDelegation(jobs, "thr-1")?.id).toBe("new");
    expect(threadDelegation(jobs, "thr-9")).toBeNull();
    expect(lastRequest([turn([user("첫 요청"), agent("답")]), turn([user("  "), agent("둘째 답")])])).toBe("첫 요청");
    expect(lastRequest([turn([agent("답만")])])).toBeNull();
  });

  it("draws the bar only from a dot status and lets one job run at a time", () => {
    expect(dotBarView(null, null, "요청")).toBeNull();
    expect(dotBarView({ ...READY, state: "unavailable", reason: "dot_backend_disabled" }, null, "요청")).toBeNull();
    expect(dotBarView(READY, null, "요청")).toMatchObject({ ready: true, label: "dot · worker 준비됨", canSend: true });
    expect(dotBarView(READY, null, null)).toMatchObject({ canSend: false, note: "보낼 요청이 없습니다. 먼저 대화에 요청을 쓰세요." });
    expect(dotBarView(READY, job(), "요청")).toMatchObject({ canSend: false, note: null });
    expect(dotBarView(READY, job({ state: "succeeded" }), "요청")?.canSend).toBe(true);
    expect(dotBarView({ ...READY, circuit: "open" }, null, "요청")).toMatchObject({ ready: false, label: "dot · worker 멈춤", canSend: false });
    expect(dotBarView({ ...READY, state: "unavailable", reason: "dot_paused" }, null, "요청")?.note).toBe("dot 이 멈춰 있습니다. dot 앱에서 다시 켜세요.");
    const mismatch = job({ state: "awaiting_human", reason: "dot_account_mismatch", delivery: "not_sent" });
    expect(dotBarView(READY, mismatch, "요청")).toMatchObject({ ready: false, label: "dot · 계정이 다름", canSend: false });
  });

  it("shows the card state, the sent time and only a measured usage", () => {
    const seoul = (delegation: Delegation) => dotCardView(delegation, "worker", "Asia/Seoul");
    expect(seoul(job())).toMatchObject({ tone: "working", badge: "dot 이 일하는 중", meta: "worker · 12:00 보냄", canRetry: false, canCancel: false });
    expect(seoul(job({ reason: "dot_needs_attention" })).badge).toBe("확인 필요");
    expect(seoul(job({ state: "succeeded", dot_usage: { points: 3 } }))).toMatchObject({ tone: "result", badge: "결과 도착", usage: "계정 사용량 +3%p" });
    expect(seoul(job({ state: "succeeded" })).usage).toBeNull();
    // kernel 은 멈춘 위임에 `can_retry` 를 주지 않는다. 카드는 취소를 보이고, 취소한 뒤 dot 줄에서 새로 맡긴다.
    const blocked = seoul(job({ state: "awaiting_human", reason: "dot_account_mismatch", delivery: "not_sent", can_cancel: true }));
    expect(blocked).toMatchObject({ tone: "blocked", badge: "확인 필요", meta: "worker · 12:00 맡김 · 보내지 않음", canRetry: false, canCancel: true });
    expect(blocked.message).toContain("보내지 않았습니다");
    expect(blocked.message).toContain("지금 계정으로 보냅니다");
    // 끝난 일이지만 봉투 뒤에 다른 메시지가 있어 결과를 받지 않았다 (plan 43 §5.2.1).
    const interleaved = seoul(job({ state: "awaiting_human", reason: "dot_other_message", can_cancel: true }));
    expect(interleaved).toMatchObject({ tone: "blocked", badge: "확인 필요" });
    expect(interleaved.message).toContain("결과를 받지 않았습니다");
    expect(seoul(job({ state: "failed", reason: "dot_room_missing", can_retry: true }))).toMatchObject({ tone: "ended", badge: "실패", canRetry: true });
    expect(usageText({ points: null })).toBe("계정 사용량 변화를 잴 수 없었습니다");
  });

  it("keeps reading a success until its usage is recorded and an unusable dot until it recovers", () => {
    const done = job({ state: "succeeded", updated_at: 1_000 });
    expect(watching(job(), 0)).toBe(true);
    // kernel 은 성공을 저장한 뒤 사용량을 적는다. 1 분까지 그 기록을 기다린다.
    expect(watching(done, 1_000 + 59_000)).toBe(true);
    expect(watching(done, 1_000 + 60_000)).toBe(false);
    expect(watching({ ...done, dot_usage: { points: null } }, 1_000)).toBe(false);
    expect(watching(job({ state: "failed" }), 0)).toBe(false);
    expect(unusable(null)).toBe(false);
    expect(unusable(READY)).toBe(false);
    expect(unusable({ ...READY, circuit: "open" })).toBe(true);
    expect(unusable({ ...READY, state: "unavailable", reason: "dot_paused" })).toBe(true);
  });

  it("asks the kernel for a dot-only job linked to this thread", async () => {
    const calls: { method: string; params: { command?: Record<string, unknown>; idempotency_key?: string } }[] = [];
    const answers: unknown[] = [
      { type: "dot_backend" },
      { processed: true, result: { type: "delegation_submitted", delegation: job() } },
      { processed: true, failure: "backend_not_in_route" },
    ];
    const actions = dotActions(async <T,>(method: string, params: unknown) => {
      calls.push({ method, params: params as never });
      return answers.shift() as T;
    });
    expect(await actions.status()).toBeNull();
    // 대화마다 읽으므로 Codex 를 띄우는 `delegation_backends` 가 아니라 가벼운 `dot_backend` 를 묻는다.
    expect(calls[0]!.params).toEqual({ query: { type: "dot_backend" } });
    expect((await actions.send("thr-1", "요청")).id).toBe("job-1");
    const submit = calls[1]!.params;
    expect(submit.command).toMatchObject({ type: "submit_delegation", instruction: "요청", source_thread_id: "thr-1", backend: "dot_room", session: { mode: "new" } });
    expect(submit.command?.idempotency_key).toBe(submit.idempotency_key);
    await expect(actions.send("thr-1", "요청")).rejects.toThrow("backend_not_in_route");
    expect(failureText("backend_not_in_route")).toBe("이 저장소의 위임 경로에 dot 이 없습니다.");
    expect(failureText("other")).toBe("other");
  });
});
