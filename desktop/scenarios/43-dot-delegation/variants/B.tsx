// 시안 B · "맡긴 일" 보드: 맡긴 일을 진행 중, 결과 도착, 내 확인 필요로 나누어 본다. 일 하나를 열면 하위 작업이 보인다.
// core: 하위 작업 목록, 모델, effort, 시각 (M0-2 통과, P1 의 `threads` 읽기, P5).
// 보드는 본문의 한 보기이다: dot 줄의 "맡긴 일 보기" 나 "맡기기" 로 열고, "닫기" 나 사이드바를 누르면 닫는다. 그 밖에는 기존 화면이다.
import { useEffect, useSyncExternalStore } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { DotEntry } from "../entry";
import { clock, coreAt, sentText, usageText, type DotDelegationRecord } from "../core";

// 보드가 열렸는지는 페이지를 다시 열어도 남는다 (단계가 넘어가면 페이지를 다시 연다).
const OPEN_KEY = "scenario:43:board";
const listeners = new Set<() => void>();
function setBoardOpen(open: boolean): void {
  if (open) sessionStorage.setItem(OPEN_KEY, "1");
  else sessionStorage.removeItem(OPEN_KEY);
  for (const listener of listeners) listener();
}
function useBoardOpen(): boolean {
  return useSyncExternalStore(
    (listener) => { listeners.add(listener); return () => listeners.delete(listener); },
    () => sessionStorage.getItem(OPEN_KEY) === "1",
  );
}

export function TopBarB(props: VariantProps) {
  const count = coreAt(props.stage).delegation ? 1 : 0;
  return <DotEntry {...props} onSend={() => setBoardOpen(true)}
    extra={<button type="button" className="ghost" data-testid="dot-board-open" onClick={() => setBoardOpen(true)}>맡긴 일 보기 {count}</button>} />;
}

/** 본문 자리이다. 보드를 열었으면 보드를, 아니면 기존 화면을 그린다. 사이드바를 누르면 보드를 닫는다. */
export function BoardOrMain(props: VariantProps) {
  const open = useBoardOpen();
  useEffect(() => {
    const sidebar = document.querySelector(".sidebar");
    const close = () => setBoardOpen(false);
    sidebar?.addEventListener("click", close, true);
    return () => sidebar?.removeEventListener("click", close, true);
  }, []);
  return open ? <Board {...props} /> : <>{props.children}</>;
}

const COLUMNS = [
  { key: "running", title: "진행 중", has: (record: DotDelegationRecord) => record.state === "running" },
  { key: "arrived", title: "결과 도착", has: (record: DotDelegationRecord) => record.state === "succeeded" },
  { key: "mine", title: "내 확인 필요", has: (record: DotDelegationRecord) => record.state === "awaiting_human" },
] as const;

export function Board({ stage }: VariantProps) {
  const { delegation, result } = coreAt(stage);
  const subagents = delegation?.dot_room?.subagents ?? [];
  return (
    <section data-testid="dot-board-b" style={{ padding: "24px 32px", overflow: "auto" }}>
      <div style={{ display: "flex", alignItems: "center" }}>
        <h2 style={{ margin: "0 0 4px", fontSize: "var(--text-l)" }}>맡긴 일</h2>
        <button type="button" className="ghost" data-testid="dot-board-close" style={{ marginLeft: "auto" }} onClick={() => setBoardOpen(false)}>닫기</button>
      </div>
      <p className="muted" style={{ margin: "0 0 16px" }}>dot · akra-worker 에 맡긴 일입니다.</p>
      <div style={{ display: "grid", gridTemplateColumns: "repeat(3, 1fr)", gap: 12 }}>
        {COLUMNS.map((column) => {
          const items = delegation && column.has(delegation) ? [delegation] : [];
          return (
            <div key={column.title} style={{ border: "1px solid var(--line)", borderRadius: "var(--radius-m)", padding: 10, minHeight: 90, background: "var(--bg-sunken)" }}>
              <div style={{ fontWeight: 600, marginBottom: 8 }}>{column.title} <span className="muted">{items.length}</span></div>
              {items.map((item) => (
                <div key={item.id} data-testid={`dot-board-job-${column.key}`} style={{ padding: 8, borderRadius: "var(--radius-s)", background: "var(--bg-elevated)", border: "1px solid var(--line-strong)" }}>
                  <div>시험 정리</div>
                  <div className="muted" style={{ fontSize: "var(--text-s)" }}>
                    {sentText(item)}{item.delivery === "not_sent" ? "" : ` · 하위 작업 ${subagents.length}개`}
                  </div>
                </div>
              ))}
            </div>
          );
        })}
      </div>
      {!delegation && <p className="muted" style={{ marginTop: 16 }}>아직 맡긴 일이 없습니다.</p>}
      {delegation && (
        <div data-testid="dot-board-detail" style={{ marginTop: 20 }}>
          <h3 style={{ margin: "0 0 8px", fontSize: "var(--text-m)" }}>시험 정리 · 하위 작업</h3>
          {delegation.state === "awaiting_human" && <p className="warning">보내지 않았습니다. dot 의 계정이 이 Codex 계정과 다릅니다. dot 앱에서 계정을 맞춘 뒤 다시 맡기세요.</p>}
          {delegation.state !== "awaiting_human" && subagents.length === 0 && <p className="muted">dot 이 일을 나누는 중입니다.</p>}
          {subagents.length > 0 && (
            <table style={{ width: "100%", borderCollapse: "collapse", fontSize: "var(--text-s)" }}>
              <thead>
                <tr className="muted" style={{ textAlign: "left" }}><th>하위 작업</th><th>모델 · effort</th><th>상태</th><th>시간</th></tr>
              </thead>
              <tbody>
                {subagents.map((agent) => (
                  <tr key={agent.thread_id} style={{ borderTop: "1px solid var(--line)" }}>
                    <td style={{ padding: "6px 0" }}>{agent.title}</td>
                    <td>{agent.model} · {agent.effort}</td>
                    <td>{agent.state === "completed" ? "끝남" : "진행 중"}</td>
                    <td>{agent.started_at ? clock(agent.started_at) : "-"} – {agent.ended_at ? clock(agent.ended_at) : ""}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {result && <p style={{ marginTop: 12 }}>{result}</p>}
          {usageText(delegation) && <p className="muted">{usageText(delegation)}</p>}
        </div>
      )}
    </section>
  );
}
