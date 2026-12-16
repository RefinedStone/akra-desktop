// plan 43 dot 위임의 화면 값이다 (Proposed). 화면 시나리오의 답을 그대로 위임 패널의 값으로 바꾸어 본다.
import { describe, expect, it } from "vitest";

import { OBSERVATIONS, scenario } from "../scenarios/43-dot-delegation";
import type { DotRoomDelegation } from "../src/shared/dotDelegation";
import { delegationReasonHint } from "../src/renderer/work/delegationHints";
import { dotView } from "../src/renderer/work/dotDelegationView";

const JOB = "dlg_7f3a9c21e4b0";

function query(stage: string, type: string, id = JOB): Record<string, unknown> {
  const answer = scenario.answer?.("akra/kernel/query", { query: { type, id } }, stage);
  if (!answer || !("result" in answer)) throw new Error(`no answer: ${type}`);
  return answer.result as Record<string, unknown>;
}

const dotAt = (stage: string) => (query(stage, "delegation").delegation as { dot_room: DotRoomDelegation }).dot_room;

describe("dot delegation view", () => {
  it("shows each subagent with its model, effort, and times", () => {
    const view = dotView(dotAt("parallel"));
    expect(view.subagents.map((agent) => `${agent.title} · ${agent.state} · ${agent.detail}`)).toEqual([
      "변경 파일 분석 · 진행 중 · astra 6.3 · effort high · 03:00:20 시작",
      "시험 목록 정리 · 진행 중 · astra 6.3 · effort xhigh · 03:00:22 시작",
    ]);
    expect(view.usage).toBe("아직 재지 않음");
  });

  it("pins the result message and shows the measured usage change", () => {
    const view = dotView(dotAt("result"));
    expect(view.resultMessage).toBe("msg_9b2e41");
    expect(view.usage).toBe("+3%p · codex 5시간 창 · 12% → 15%");
    expect(query("result", "delegation_result").text).toContain("하위 작업 2개가 끝났습니다");
  });

  it("shows unknown values as unknown", () => {
    const view = dotView({
      dot_name: "akra-worker",
      subagents: [{ thread_id: "t", title: "하위 작업", model: null, effort: null, state: "failed", started_at: null, ended_at: null }],
      result_message_id: null,
      usage_change: { kind: "unknown", reason: "window_reset" },
    });
    expect(view.subagents[0]?.detail).toBe("모델 모름 · effort 모름");
    expect(view.usage).toBe("알 수 없음 (window_reset)");
    expect(view.resultMessage).toBeUndefined();
  });

  it("explains a hold before sending", () => {
    const delegation = query("account-mismatch", "delegation").delegation as { state: string; reason: string };
    expect(delegation).toMatchObject({ state: "awaiting_human", reason: "dot_account_mismatch" });
    expect(delegationReasonHint(delegation.reason)).toContain("보내지 않았습니다");
    expect(delegationReasonHint("login_required")).toBeUndefined();
  });

  it("keeps earlier observations when a later stage adds one", () => {
    const observed = (stage: string) =>
      (query(stage, "delegation").delegation as { attempts: { phase: string; observations: unknown[] }[] }).attempts[0];
    const stages = ["sent", "parallel", "result"].map(observed);
    expect(stages.map((attempt) => attempt?.observations)).toEqual([OBSERVATIONS.slice(0, 1), OBSERVATIONS.slice(0, 2), OBSERVATIONS.slice(0, 3)]);
    expect(stages.map((attempt) => attempt?.phase)).toEqual(["working", "working", "complete"]);
  });

  it("answers the result only for the asked delegation", () => {
    expect(query("result", "delegation_result", "dlg_other").text).toBeNull();
    expect(query("result", "delegation", "dlg_other").delegation).toBeNull();
  });

  it("adds the dot backend next to ChatGPT", () => {
    const backends = query("account-mismatch", "delegation_backends");
    expect(Object.keys(backends)).toEqual(["type", "chatgpt_chat", "dot_room"]);
    expect(backends.dot_room).toMatchObject({ account_match: "mismatch" });
  });
});
