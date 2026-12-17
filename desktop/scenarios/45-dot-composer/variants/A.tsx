// 시안 A · 대화 안에 섞기: 입력창에서 보낼 곳을 Codex 와 dot 사이에서 바꾼다. dot 을 고르면 모델과 effort 가 보이고, 고른
// 곳은 바꿀 때까지 남는다. dot 에 보낸 글과 그 일의 카드는 Codex 의 턴과 같은 대화 흐름에 시간 순서로 들어간다.
// core: 보낼 때 고른 값 (`dot_settings`), 정책이 허락한 값 (`choices`), 위임의 보낸 글 (`instruction_preview`).
import { useState } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { clock, coreAt, pickedAt, type ProposedDotJob } from "../core";
import { countText, jobBadge, jobNote, MockComposer, sendToDot, useFlow } from "../shared";

export function ComposerA(props: VariantProps) {
  const { stage, goTo } = props;
  const core = coreAt(stage);
  const flow = useFlow(props);
  const [target, setTarget] = useState<"codex" | "dot">(stage === "compose" || stage === "handoff" ? "codex" : "dot");
  const [picked, setPicked] = useState(pickedAt(stage));
  const dot = target === "dot";
  const count = countText(core);
  return (
    <MockComposer
      stage={stage}
      accent={dot}
      sendLabel={dot ? "dot 에 보내기" : "보내기"}
      sendTestId={dot ? "dot-send-a" : "codex-send"}
      onSend={dot ? () => sendToDot(core, goTo) : undefined}
      above={
        <div style={{ display: "flex", alignItems: "center", gap: 10, fontSize: "var(--text-s)" }}>
          <span className="muted">보낼 곳</span>
          <div className="goal-mode" role="group" aria-label="보낼 곳" data-testid="dot-target">
            <button type="button" aria-pressed={!dot} data-testid="dot-target-codex" onClick={() => setTarget("codex")}>Codex</button>
            <button type="button" aria-pressed={dot} data-testid="dot-target-dot" onClick={() => setTarget("dot")}>dot · {core.dot.name}</button>
          </div>
          {count && <span className="muted" data-testid="dot-count-a">{count}</span>}
          {flow && <span className="muted">(시나리오: {Math.round(flow.ms / 1000)}초 뒤 첫 일이 끝납니다)</span>}
          {stage === "sent" && <span className="muted">(시나리오: 두 번째 요청을 dot 에 보내 보세요)</span>}
        </div>
      }
      bar={dot && (
        <>
          <label className="muted" style={{ display: "inline-flex", gap: 4, alignItems: "center" }}>모델
            <select data-testid="dot-model-a" value={picked.model} onChange={(event) => setPicked({ ...picked, model: event.target.value })}>
              {core.choices.models.map((model) => <option key={model}>{model}</option>)}
            </select>
          </label>
          <label className="muted" style={{ display: "inline-flex", gap: 4, alignItems: "center", marginLeft: 8 }}>effort
            <select data-testid="dot-effort-a" value={picked.effort} onChange={(event) => setPicked({ ...picked, effort: event.target.value })}>
              {core.choices.efforts.map((effort) => <option key={effort}>{effort}</option>)}
            </select>
          </label>
          <span className="muted" style={{ marginLeft: 8 }}>dot 은 이 글만 받습니다. 앞 대화는 가지 않습니다.</span>
        </>
      )}
    />
  );
}

function DotItem({ job, goTo }: { job: ProposedDotJob; goTo: VariantProps["goTo"] }) {
  const badge = jobBadge(job);
  const note = jobNote(job);
  const done = job.delegation.state === "succeeded";
  return (
    <article className="turn" data-testid="dot-item-a">
      <div className="user-message" data-testid="dot-sent-a" style={{ borderLeft: "3px solid var(--accent)" }}>
        <div className="muted" style={{ fontSize: "var(--text-s)", marginBottom: 4 }}>
          dot 에 보냄 · {job.model} · effort {job.effort} · {clock(job.delegation.created_at)}
        </div>
        <p style={{ margin: 0 }}>{job.instruction}</p>
      </div>
      <div className="dot-card" data-testid="dot-job-a" style={{ margin: 0 }}>
        <div className="dot-card-head">
          <strong>dot</strong>
          <span className={badge.className}>{badge.text}</span>
          <span className="dot-card-meta muted">{done ? `결과 ${clock(job.delegation.updated_at)}` : "akra-worker"}</span>
        </div>
        {note && <p className="muted">{note}</p>}
        {done && <p style={{ whiteSpace: "pre-wrap" }}>{job.result}</p>}
        <div style={{ display: "flex", gap: 8 }}>
          {done && <button type="button" className="button primary" data-testid="dot-handoff" onClick={() => goTo?.("handoff")}>Codex 에 넘기기</button>}
          {job.delegation.state === "queued" && <button type="button" className="button" data-testid="dot-cancel-a">취소 (보내지 않음)</button>}
        </div>
      </div>
    </article>
  );
}

/** 대화의 마지막 턴 뒤에 dot 일을 시간 순서로 놓는다. 제품의 dot 카드는 이것으로 바뀐다. */
export function ConversationA({ stage, goTo }: VariantProps) {
  const { jobs } = coreAt(stage);
  if (jobs.length === 0) return null;
  return <>{jobs.map((job) => <DotItem key={job.delegation.id} job={job} goTo={goTo} />)}</>;
}
