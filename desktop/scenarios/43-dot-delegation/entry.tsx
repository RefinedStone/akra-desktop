// 들어가는 길이다 (plan 44 §5.7). 세 시안이 같이 쓴다: 화면 모양과 따로 정한다.
// ChatGPT 위임이 꺼져 있어도 dot 이 준비되면 열린 대화 위에 dot 줄이 보이고, 거기서 이 대화의 일을 맡긴다.
import type { ReactNode } from "react";

import { coreAt } from "./core";

export function DotEntry({ stage, children }: { stage: string; children?: ReactNode }) {
  const core = coreAt(stage);
  const ready = core.dot.state === "ready";
  return (
    <>
      {children}
      <div data-testid="dot-entry" style={{ display: "flex", alignItems: "center", gap: 10, padding: "6px 16px", borderBottom: "1px solid var(--line)", fontSize: "var(--text-s)" }}>
        <span className={ready ? "badge badge-ok" : "badge badge-bad"}>{ready ? "dot · akra-worker 준비됨" : "dot · 계정이 다름"}</span>
        <button type="button" className="button" disabled={core.delegation !== null && core.delegation.state !== "awaiting_human"}>
          이 대화의 일을 dot 에 맡기기
        </button>
        {core.delegation === null && <span className="muted">대화의 마지막 요청을 dot 에 보냅니다. dot 이 일을 나누어 합니다.</span>}
      </div>
    </>
  );
}
