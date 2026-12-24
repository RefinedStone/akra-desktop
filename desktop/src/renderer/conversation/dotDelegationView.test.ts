import { describe, expect, it } from "vitest";

import type { Delegation, DotBackendStatus } from "../../shared/kernel-protocol/generated";
import { dotActions, dotCardView, dotCountText, dotSendView, failureText, readJobs, unusable, usageText, watching } from "./dotDelegationView";

const READY: DotBackendStatus = { state: "ready", reason: null, name: "worker", circuit: "closed" };
const SENT_AT = Date.UTC(2026, 11, 16, 3, 0, 0);
function job(overrides: Partial<Delegation> = {}): Delegation {
  return {
    id: "job-1", caller: "desktop", state: "running", delivery: "accepted", phase: "working", reason: null,
    conversation_url: null, outcome_unknown: false, created_at: SENT_AT, updated_at: SENT_AT, source_thread_id: "thr-1",
    ...overrides,
  };
}

describe("dot jobs of a conversation (plan 45 variant B)", () => {
  it("shows the send button only from a dot status, with the policy choices and the reason when it cannot send", () => {
    expect(dotSendView(null, [])).toBeNull();
    expect(dotSendView({ ...READY, state: "unavailable", reason: "dot_backend_disabled" }, [])).toBeNull();
    expect(dotSendView({ ...READY, state: "unavailable", reason: "dot_backend_disabled" }, [job({ state: "succeeded" })])?.blocked)
      .toBe("이 저장소에서 dot 위임이 꺼져 있습니다.");
    // 정책이 목록을 주지 않으면 고르는 칸이 없고 기본값으로 보낸다.
    expect(dotSendView(READY, [])).toMatchObject({ name: "worker", blocked: null, queues: false, models: [], efforts: [], initial: null });
    const choices = { models: ["gpt-5.5"], efforts: ["low", "high"], default_model: "gpt-5.5", default_effort: "high" };
    // 하나뿐인 모델은 고르지 않는다.
    expect(dotSendView({ ...READY, choices }, [job()])).toMatchObject({
      queues: true, models: [], efforts: ["low", "high"], initial: { model: "gpt-5.5", effort: "high" },
    });
    expect(dotSendView({ ...READY, circuit: "open" }, [])?.blocked).toBe("dot 위임을 잠시 멈췄습니다. 확인 목록을 보세요.");
    expect(dotSendView({ ...READY, state: "unavailable", reason: "dot_paused" }, [])?.blocked).toBe("dot 이 멈춰 있습니다. dot 앱에서 다시 켜세요.");
  });

  it("reads the pages a person opened from the top each time, once per job", async () => {
    // 장부: j1..j5, 새것부터. 페이지 크기 2.
    let ledger = ["j5", "j4", "j3", "j2", "j1"];
    const calls: (string | undefined)[] = [];
    const actions = {
      async list(_thread: string, beforeId?: string) {
        calls.push(beforeId);
        const from = beforeId ? ledger.indexOf(beforeId) + 1 : 0;
        return ledger.slice(from, from + 2).map((id) => job({ id }));
      },
    };
    const ids = (read: { jobs: Delegation[] }) => read.jobs.map((item) => item.id);
    expect(await readJobs(actions, "thr-1", 1, 2)).toMatchObject({ more: true });
    expect(ids(await readJobs(actions, "thr-1", 2, 2))).toEqual(["j5", "j4", "j3", "j2"]);
    // 새 일 j6 이 j4 를 앞 페이지로 밀어도, 다시 읽으면 빠지지 않는다.
    ledger = ["j6", ...ledger];
    calls.length = 0;
    const read = await readJobs(actions, "thr-1", 2, 2);
    expect(ids(read)).toEqual(["j6", "j5", "j4", "j3"]);
    expect(read.more).toBe(true);
    expect(calls).toEqual([undefined, "j5"]);
    // 끝까지 펼치면 더 볼 것이 없다.
    expect(await readJobs(actions, "thr-1", 9, 2)).toMatchObject({ more: false });
  });

  it("counts the jobs for the line above the composer", () => {
    expect(dotCountText([])).toBeNull();
    expect(dotCountText([job(), job({ state: "queued" }), job({ state: "succeeded" }), job({ state: "failed" })]))
      .toBe("dot 일 4 · 진행 1 · 줄 1 · 결과 1");
  });

  it("shows the card state, the sent time and only a measured usage", () => {
    const seoul = (delegation: Delegation) => dotCardView(delegation, "worker", "Asia/Seoul");
    expect(seoul(job())).toMatchObject({ tone: "working", badge: "dot 이 일하는 중", meta: "worker · 12:00 보냄", canRetry: false, canCancel: false });
    expect(seoul(job({ reason: "dot_needs_attention" })).badge).toBe("확인 필요");
    expect(seoul(job({ state: "succeeded", dot_usage: { points: 3 } }))).toMatchObject({ tone: "result", badge: "결과 도착", usage: "계정 사용량 +3%p" });
    expect(seoul(job({ state: "succeeded" })).usage).toBeNull();
    expect(seoul(job({ state: "queued", delivery: "not_sent", can_cancel: true }))).toMatchObject({ tone: "queued", badge: "줄에 섬", canCancel: true });
    // 보낸 일은 Akra 가 멈출 수 없다: kernel 이 취소를 허락해도 보내지 않음 취소는 없다.
    expect(seoul(job({ can_cancel: true })).canCancel).toBe(false);
    expect(seoul(job({ dot_settings: { model: "gpt-5.5", effort: "low" }, origin: "agent_turn" })))
      .toMatchObject({ settings: "gpt-5.5 · effort low", origin: "Codex 가 보냄" });
    expect(seoul(job())).toMatchObject({ settings: null, origin: null });
    // kernel 은 멈춘 위임에 `can_retry` 를 주지 않는다. 일은 취소를 보이고, 취소한 뒤 입력창에서 새로 보낸다.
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

  it("asks the kernel for this thread's dot jobs, a bound submit, and an unsent-only cancel", async () => {
    const calls: { method: string; params: { query?: Record<string, unknown>; command?: Record<string, unknown>; idempotency_key?: string } }[] = [];
    const answers: unknown[] = [
      { type: "dot_backend" },
      { type: "delegations", delegations: [job()] },
      { type: "delegations", delegations: [] },
      { processed: true, result: { type: "delegation_submitted", delegation: job() } },
      { processed: true, result: { type: "delegation_submitted", delegation: job() } },
      { processed: true, failure: "dot_target_changed" },
      { processed: true, result: { type: "delegation_cancelled", delegation: job(), refused: "already_sent" } },
    ];
    const actions = dotActions(async <T,>(method: string, params: unknown) => {
      calls.push({ method, params: params as never });
      return answers.shift() as T;
    });
    expect(await actions.status()).toBeNull();
    // 대화마다 읽으므로 Codex 를 띄우는 `delegation_backends` 가 아니라 가벼운 `dot_backend` 를 묻는다.
    expect(calls[0]!.params).toEqual({ query: { type: "dot_backend" } });
    expect((await actions.list("thr-1")).map((item) => item.id)).toEqual(["job-1"]);
    expect(calls[1]!.params.query).toEqual({ type: "delegations", source_thread_id: "thr-1", backend: "dot_room" });
    await actions.list("thr-1", "job-1");
    expect(calls[2]!.params.query).toMatchObject({ before_id: "job-1" });
    expect((await actions.send("thr-1", "요청", { model: "gpt-5.5", effort: "low" }, "v1")).id).toBe("job-1");
    const submit = calls[3]!.params;
    expect(submit.command).toMatchObject({
      type: "submit_delegation", instruction: "요청", source_thread_id: "thr-1", backend: "dot_room", session: { mode: "new" },
      dot_settings: { model: "gpt-5.5", effort: "low" }, expected_dot_target: "v1",
    });
    expect(submit.command?.idempotency_key).toBe(submit.idempotency_key);
    // 고를 값과 판이 없으면 칸을 보내지 않는다 (옛 Gateway).
    await actions.send("thr-1", "요청", null, null);
    expect(calls[4]!.params.command).not.toHaveProperty("dot_settings");
    expect(calls[4]!.params.command).not.toHaveProperty("expected_dot_target");
    await expect(actions.send("thr-1", "요청", null, "v1")).rejects.toThrow("dot_target_changed");
    expect(await actions.cancel("job-1")).toMatchObject({ refused: "already_sent" });
    expect(calls[6]!.params.command).toEqual({ type: "cancel_delegation", id: "job-1", only_if_not_sent: true });
    expect(failureText("already_sent")).toBe("이미 dot 에 보냈습니다. Akra 는 보낸 일을 멈출 수 없습니다.");
    expect(failureText("backend_not_in_route")).toBe("이 저장소의 위임 경로에 dot 이 없습니다.");
    expect(failureText("other")).toBe("other");
  });

  it("sends the same draft again as the same job until the kernel confirms it", async () => {
    const keys: string[] = [];
    let lost = true;
    const actions = dotActions(async <T,>(_method: string, params: unknown) => {
      keys.push((params as { idempotency_key: string }).idempotency_key);
      if (lost) throw new Error("연결이 끊겼습니다.");
      return { processed: true, result: { type: "delegation_submitted", delegation: job() } } as T;
    });
    const send = (text: string, effort = "low") => actions.send("thr-1", text, { model: "gpt-5.5", effort }, "v1");
    await expect(send("요청")).rejects.toThrow();
    // 고른 값이 다르면 다른 일이다.
    await expect(send("요청", "high")).rejects.toThrow();
    lost = false;
    await send("요청", "high");
    // 다른 요청이 접수된 뒤에도 첫 요청은 자기 키를 쓴다.
    await send("요청");
    // 접수를 확인한 뒤에 같은 글을 보내면 새 일이다.
    await send("요청", "high");
    expect(keys[1]).not.toBe(keys[0]);
    expect(keys[2]).toBe(keys[1]);
    expect(keys[3]).toBe(keys[0]);
    expect(keys[4]).not.toBe(keys[2]);
  });
});
