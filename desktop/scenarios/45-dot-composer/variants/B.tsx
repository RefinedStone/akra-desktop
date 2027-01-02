// 시안 B · dot 칸 따로: 기본 보내기는 늘 Codex 이다. 옆의 "dot 에 보내기" 를 누르면 그때마다 모델과 effort 를 고르는 창이
// 열린다. Codex 대화에는 아무것도 더하지 않는다. 이 대화의 dot 일은 옆 패널 "dot 일" 의 목록에서 보고 관리한다.
// core: A 와 같다 (`dot_settings`, `choices`, `instruction_preview`). 목록은 이 대화의 위임 전부이다.
import { useState } from "react";
import { create } from "zustand";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { clock, coreAt, pickedAt, type ProposedDotJob } from "../core";
import { countText, jobBadge, jobNote, MockComposer, sendToDot, useFlow } from "../shared";

/** 패널이 열렸는지이다. null 이면 단계의 기본값이다: 맡긴 일이 있으면 연다. 단계를 바꾸면 페이지를 다시 열므로 처음으로 간다. */
const usePanel = create<{ open: boolean | null }>(() => ({ open: null }));

function usePanelOpen(stage: string): boolean {
  const open = usePanel((state) => state.open);
  return open ?? coreAt(stage).jobs.length > 0;
}

function SendPop({ stage, goTo, close }: VariantProps & { close: () => void }) {
  const core = coreAt(stage);
  const [picked, setPicked] = useState(pickedAt(stage));
  return (
    <div data-testid="dot-send-pop" style={{ position: "absolute", right: 8, bottom: "100%", marginBottom: 6, zIndex: 30, width: 340, padding: 12,
      border: "1px solid var(--line-strong)", borderRadius: "var(--radius-l)", background: "var(--bg-elevated)", boxShadow: "0 6px 24px rgba(0,0,0,.14)" }}>
      <strong>dot 에 보내기 · {core.dot.name}</strong>
      <p className="muted" style={{ margin: "4px 0 10px", fontSize: "var(--text-s)" }}>dot 은 입력창의 글만 받습니다. 앞 대화는 가지 않습니다.</p>
      <p className="muted" style={{ margin: "0 0 10px", fontSize: "var(--text-s)" }}>(시나리오: 보낸 뒤의 일은 정해 둔 글과 값으로 보입니다)</p>
      <label className="muted" style={{ display: "flex", gap: 6, alignItems: "center", marginBottom: 8 }}>모델
        <select data-testid="dot-model-b" value={picked.model} onChange={(event) => setPicked({ ...picked, model: event.target.value })}>
          {core.choices.models.map((model) => <option key={model}>{model}</option>)}
        </select>
      </label>
      <div role="radiogroup" aria-label="effort" className="goal-mode" style={{ marginBottom: 12 }}>
        {core.choices.efforts.map((effort) => (
          <button key={effort} type="button" role="radio" aria-checked={picked.effort === effort} aria-pressed={picked.effort === effort}
            data-testid="dot-effort-chip" onClick={() => setPicked({ ...picked, effort })}>{effort}</button>
        ))}
      </div>
      <div style={{ display: "flex", gap: 8, justifyContent: "flex-end" }}>
        <button type="button" className="button" onClick={close}>닫기</button>
        <button type="button" className="button primary" data-testid="dot-send-confirm" onClick={() => sendToDot(core, goTo)}>
          {core.jobs.some((job) => job.delegation.state === "running") ? "줄에 세우기" : "보내기"}
        </button>
      </div>
    </div>
  );
}

export function ComposerB(props: VariantProps) {
  const { stage } = props;
  const core = coreAt(stage);
  const flow = useFlow(props);
  const [pop, setPop] = useState(stage === "pick");
  const count = countText(core);
  return (
    <MockComposer
      stage={stage}
      sendLabel="보내기"
      sendTestId="codex-send"
      above={(count || flow || stage === "sent") && (
        <div data-testid="dot-strip-b" style={{ display: "flex", alignItems: "center", gap: 10, fontSize: "var(--text-s)" }}>
          {count && <span className="badge">{count}</span>}
          {count && <button type="button" className="subtle-button" data-testid="dot-lane-open" onClick={() => usePanel.setState({ open: true })}>dot 일 보기</button>}
          {flow && <span className="muted">(시나리오: {Math.round(flow.ms / 1000)}초 뒤 첫 일이 끝납니다)</span>}
          {stage === "sent" && <span className="muted">(시나리오: 두 번째 요청을 dot 에 보내 보세요)</span>}
        </div>
      )}
      pop={pop && <SendPop {...props} close={() => setPop(false)} />}
      after={
        <button type="button" className="button" data-testid="dot-send-menu" aria-expanded={pop} onClick={() => setPop(!pop)}>
          dot 에 보내기 ▾
        </button>
      }
    />
  );
}

function LaneJob({ job, goTo }: { job: ProposedDotJob; goTo: VariantProps["goTo"] }) {
  const badge = jobBadge(job);
  const note = jobNote(job);
  const done = job.delegation.state === "succeeded";
  return (
    <li data-testid="dot-lane-job" style={{ padding: "12px 0", borderTop: "1px solid var(--line)" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 8, marginBottom: 4 }}>
        <span className={badge.className}>{badge.text}</span>
        <span className="muted" style={{ fontSize: "var(--text-s)" }}>{job.model} · effort {job.effort}</span>
        <span className="muted" style={{ marginLeft: "auto", fontSize: "var(--text-s)" }}>{clock(job.delegation.created_at)}</span>
      </div>
      <p style={{ margin: "0 0 6px" }}>{job.instruction}</p>
      {note && <p className="muted" style={{ margin: "0 0 6px", fontSize: "var(--text-s)" }}>{note}</p>}
      {done && <p data-testid="dot-lane-result" style={{ margin: "0 0 8px", padding: 10, whiteSpace: "pre-wrap", borderRadius: "var(--radius-m)", background: "var(--bg-active)" }}>{job.result}</p>}
      <div style={{ display: "flex", gap: 8 }}>
        {done && <button type="button" className="button primary" data-testid="dot-handoff" onClick={() => goTo?.("handoff")}>Codex 에 넘기기</button>}
        {done && <button type="button" className="button" onClick={() => void navigator.clipboard.writeText(job.result ?? "")}>복사</button>}
        {job.delegation.delivery === "not_sent" && (
          <button type="button" className="button" data-testid="dot-cancel" disabled title="시나리오는 취소하지 않습니다">취소 (보내지 않음)</button>
        )}
      </div>
    </li>
  );
}

/** 옆 패널 "dot 일" 이다. 닫으면 기존 옆 패널(있으면)이 그대로 보인다. */
export function LaneB({ stage, goTo, children }: VariantProps) {
  const core = coreAt(stage);
  const open = usePanelOpen(stage);
  if (!open) return <>{children}</>;
  return (
    <aside className="right-panel" data-testid="dot-lane-b" style={{ padding: 16, overflow: "auto" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
        <h2 style={{ margin: 0, fontSize: "var(--text-m)" }}>dot 일 · PR 리뷰</h2>
        <button type="button" className="subtle-button" style={{ marginLeft: "auto" }} onClick={() => usePanel.setState({ open: false })}>닫기</button>
      </div>
      <p className="muted" style={{ margin: "4px 0 8px", fontSize: "var(--text-s)" }}>
        {core.dot.name} · 한 번에 일 하나. 뒤 일은 줄에서 기다립니다.
      </p>
      {core.jobs.length === 0 && <p className="muted">이 대화에서 dot 에 보낸 일이 없습니다.</p>}
      <ol style={{ listStyle: "none", margin: 0, padding: 0 }}>
        {core.jobs.map((job) => <LaneJob key={job.delegation.id} job={job} goTo={goTo} />)}
      </ol>
    </aside>
  );
}
