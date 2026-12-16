// 들어가는 길이다 (plan 44 §5.7). 세 시안이 같이 쓴다: 화면 모양과 따로 정한다.
// ChatGPT 위임이 꺼져 있어도 dot 이 준비되면 열린 대화 위에 dot 줄이 보이고, 거기서 이 대화의 일을 맡긴다.
// "맡기기" 를 누르면 `sent` 로 가고, dot 이 일하는 시간을 흉내 내어 `parallel`, `result` 로 저절로 넘어간다.
import { useEffect, type ReactNode } from "react";

import type { VariantProps } from "../../src/renderer/scenario/scenarioBridge";
import { coreAt } from "./core";

/** 흐름 중에 저절로 넘어가는 다음 단계와 기다리는 시간이다. 마지막 단계에서 흐름이 끝난다. */
const FLOW: Record<string, { next: string; ms: number }> = {
  sent: { next: "parallel", ms: 2500 },
  parallel: { next: "result", ms: 3500 },
};

export function DotEntry({ stage, children, goTo, playing, extra, onSend }: VariantProps & { extra?: ReactNode; onSend?: () => void }) {
  const core = coreAt(stage);
  const ready = core.dot.state === "ready";
  const flow = playing ? FLOW[stage] : undefined;
  useEffect(() => {
    if (!flow || !goTo) return;
    const timer = window.setTimeout(() => goTo(flow.next, flow.next in FLOW), flow.ms);
    return () => window.clearTimeout(timer);
  }, [flow, goTo]);
  return (
    <>
      {children}
      <div data-testid="dot-entry" style={{ display: "flex", alignItems: "center", gap: 10, padding: "6px 16px", borderBottom: "1px solid var(--line)", fontSize: "var(--text-s)" }}>
        <span className={ready ? "badge badge-ok" : "badge badge-bad"}>{ready ? "dot · akra-worker 준비됨" : "dot · 계정이 다름"}</span>
        <button type="button" className="button" data-testid="dot-send" disabled={!ready || core.delegation !== null}
          onClick={() => { onSend?.(); goTo?.("sent", true); }}>
          이 대화의 일을 dot 에 맡기기
        </button>
        {extra}
        {!ready && <span className="warning">dot 의 계정이 이 Codex 계정과 다릅니다. dot 앱에서 계정을 맞추면 맡길 수 있습니다.</span>}
        {ready && core.delegation === null && <span className="muted">대화의 마지막 요청을 dot 에 보냅니다. dot 이 일을 나누어 합니다.</span>}
        {flow && <span className="muted">dot 이 일하는 중… (시나리오가 {Math.round(flow.ms / 1000)}초 뒤 다음 단계로 갑니다)</span>}
      </div>
    </>
  );
}
