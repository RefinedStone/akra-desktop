// 두 시안이 같이 쓰는 것이다: 입력창의 모양, 흐름의 시간, 일의 상태 글. 시안마다 다른 것은 variants/ 에 있다.
// 입력창은 기존 입력창의 class 를 쓰는 모형이다. 시나리오는 Codex 에 보내지 않는다.
import { useEffect, useState, type ReactNode } from "react";

import type { VariantProps } from "../../src/renderer/scenario/scenarioBridge";
import { coreAt, type DotComposerCore, type ProposedDotJob } from "./core";

/** 흐름 중에 저절로 넘어가는 다음 단계와 기다리는 시간이다. 줄에 선 일은 앞 일이 끝나면 dot 에 간다. */
const FLOW: Record<string, { next: string; ms: number }> = {
  queued: { next: "result", ms: 4000 },
};

export function useFlow({ stage, playing, goTo }: VariantProps): { next: string; ms: number } | undefined {
  const flow = playing ? FLOW[stage] : undefined;
  useEffect(() => {
    if (!flow || !goTo) return;
    const timer = window.setTimeout(() => goTo(flow.next, flow.next in FLOW), flow.ms);
    return () => window.clearTimeout(timer);
  }, [flow, goTo]);
  return flow;
}

/** dot 에 보낸다: 맡긴 일이 없으면 `sent`, 일하는 일이 있으면 두 번째 일이 줄에 선다 (`queued`). */
export function sendToDot(core: DotComposerCore, goTo: VariantProps["goTo"]): void {
  if (core.jobs.length === 0) goTo?.("sent");
  else goTo?.("queued", true);
}

/** 일의 상태 글과 badge 이다. */
export function jobBadge(job: ProposedDotJob): { className: string; text: string } {
  switch (job.delegation.state) {
    case "queued":
      return { className: "badge", text: "줄에 섬" };
    case "succeeded":
      return { className: "badge badge-ok", text: "결과 도착" };
    default:
      return { className: "badge badge-warn", text: "dot 이 일하는 중" };
  }
}

export function jobNote(job: ProposedDotJob): string | null {
  switch (job.delegation.state) {
    case "queued":
      return "앞 일이 끝나면 dot 에 보냅니다. dot 은 한 번에 일 하나만 합니다.";
    case "running":
      return "dot 이 일을 나누어 하는 중입니다. 끝나면 결과가 옵니다. Akra 는 dot 의 일을 멈출 수 없습니다.";
    default:
      return null;
  }
}

export function countText(core: DotComposerCore): string | null {
  if (core.jobs.length === 0) return null;
  const count = (state: string) => core.jobs.filter((job) => job.delegation.state === state).length;
  const parts = [["진행", count("running")], ["줄", count("queued")], ["결과", count("succeeded")]]
    .filter(([, n]) => n !== 0).map(([label, n]) => `${label} ${n}`);
  return `dot 일 ${core.jobs.length} · ${parts.join(" · ")}`;
}

/** 대화 위의 dot 줄을 지운다: 두 시안 모두 입력창에서 dot 에 보낸다. */
export function NoDotBar() {
  return null;
}

/** 시안이 기존 카드 대신 그린다 (A) 또는 대화에 아무것도 더하지 않는다 (B). */
export function NoProductCard() {
  return null;
}

interface MockComposerProps {
  stage: string;
  /** 입력창 위에 놓을 것이다. */
  above?: ReactNode;
  /** 입력창 위에 뜨는 창이다 (B 의 "dot 에 보내기"). */
  pop?: ReactNode;
  /** 보내기 단추 앞에 놓을 것이다. */
  bar?: ReactNode;
  /** 보내기 단추 뒤에 놓을 것이다. */
  after?: ReactNode;
  accent?: boolean;
  sendLabel: string;
  sendTestId: string;
  /** 없으면 Codex 로 보내는 단추이다. 시나리오는 Codex 에 보내지 않는다. */
  onSend?: () => void;
}

export function MockComposer({ stage, above, pop, bar, after, accent, sendLabel, sendTestId, onSend }: MockComposerProps) {
  const [text, setText] = useState(coreAt(stage).draft);
  return (
    <div className="composer-area">
      <div className="column">
        {above}
        <div className="composer" style={accent ? { borderColor: "var(--accent)", boxShadow: "0 0 0 3px color-mix(in srgb, var(--accent) 18%, transparent)" } : undefined}>
          {pop}
          <textarea data-testid="composer-input" value={text} rows={3} placeholder="무엇을 할까요?" onChange={(event) => setText(event.target.value)} />
          <div className="composer-bar">
            {bar}
            <span className="bar-spacer" />
            <button type="button" className={onSend ? "button primary" : "button"} data-testid={sendTestId}
              disabled={!text.trim()} title={onSend ? undefined : "시나리오는 Codex 에 보내지 않습니다"}
              onClick={() => onSend?.()}>
              {sendLabel}
            </button>
            {after}
          </div>
        </div>
      </div>
    </div>
  );
}
