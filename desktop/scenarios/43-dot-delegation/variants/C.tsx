// 시안 C · 진행 타임라인: 일 하나가 나뉘고, 진행되고, 끝나는 과정을 시간 순서로 옆 패널에서 본다.
// core: B 의 값에 더해, 시각이 있는 이벤트 기록 (관찰 기록을 늘린다).
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { DotEntry } from "../entry";
import { clock, coreAt, usageText } from "../core";

export function TopBarC(props: VariantProps) {
  return <DotEntry {...props} />;
}

interface Event {
  at: number;
  text: string;
  detail?: string;
  tone?: "ok" | "bad";
}

export function Timeline({ stage }: VariantProps) {
  const { delegation, result } = coreAt(stage);
  const events: Event[] = [];
  if (delegation) {
    if (delegation.state === "awaiting_human") {
      events.push({ at: delegation.created_at, text: "맡김 · 보내지 않음", detail: "dot 의 계정이 이 Codex 계정과 다릅니다. dot 앱에서 계정을 맞춘 뒤 다시 맡기세요.", tone: "bad" });
    } else {
      events.push({ at: delegation.created_at, text: "dot 에 보냄" });
      const first = delegation.attempts?.[0]?.observations[0];
      if (first) events.push({ at: first.at, text: "dot 이 받음" });
      for (const agent of delegation.dot_room?.subagents ?? []) {
        if (agent.started_at) events.push({ at: agent.started_at, text: `${agent.title} 시작`, detail: `${agent.model} · effort ${agent.effort}` });
        if (agent.ended_at) events.push({ at: agent.ended_at, text: `${agent.title} 끝`, tone: "ok" });
      }
      if (delegation.state === "succeeded") events.push({ at: delegation.updated_at, text: "결과 도착", detail: [result, usageText(delegation)].filter(Boolean).join(" "), tone: "ok" });
    }
  }
  events.sort((a, b) => a.at - b.at);
  return (
    <aside className="right-panel" data-testid="dot-timeline-c" style={{ padding: 16, overflow: "auto" }}>
      <h2 style={{ margin: "0 0 4px", fontSize: "var(--text-m)" }}>맡긴 일 · 시험 정리</h2>
      <p className="muted" style={{ margin: "0 0 16px" }}>dot · akra-worker</p>
      {events.length === 0 && <p className="muted">아직 맡긴 일이 없습니다.</p>}
      <ol style={{ listStyle: "none", margin: 0, padding: 0, borderLeft: "2px solid var(--line-strong)" }}>
        {events.map((event, index) => (
          <li key={index} data-testid="dot-timeline-event" style={{ position: "relative", padding: "0 0 14px 14px" }}>
            <span style={{ position: "absolute", left: -6, top: 4, width: 10, height: 10, borderRadius: 5, background: event.tone === "bad" ? "var(--bad)" : event.tone === "ok" ? "var(--ok)" : "var(--accent)" }} />
            <div><span className="muted">{clock(event.at)}</span> {event.text}</div>
            {event.detail && <div className="muted" style={{ fontSize: "var(--text-s)" }}>{event.detail}</div>}
          </li>
        ))}
      </ol>
      {delegation?.state === "running" && <p className="muted" style={{ marginTop: 8 }}>dot 이 일하는 중입니다.</p>}
    </aside>
  );
}
