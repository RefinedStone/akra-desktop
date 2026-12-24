// 시안 B · 한 페이지에 접은 섹션: 모든 섹션을 한 줄로 접고, 필요한 것만 펼친다. 비교에만 쓴다.
import { useState } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { detailOf, Rows, useParts, useViewing } from "./shared";

export function IssuePanelB({ stage, children }: VariantProps) {
  const [open, setOpen] = useState(false);
  const detail = detailOf(stage);
  const parts = useParts(detail);
  useViewing(open ? detail.item : null);
  if (stage === "settings") return <>{children}</>;
  if (!open) return (
    <section className="issues-panel">
      <details className="issues-line" style={{ display: "block", paddingTop: 12 }}><summary>수집과 자율 수준 · 수집 켜짐 · 제안</summary></details>
      <div className="issues-scroll"><Rows stage={stage} onOpen={() => setOpen(true)} /></div>
    </section>
  );
  const deciding = (detail.open_decisions ?? []).length > 0;
  const section = (label: string, content: React.ReactNode, shown = false) => <details open={shown} style={{ borderTop: "1px solid var(--line)", padding: "10px 0" }}><summary><strong>{label}</strong></summary><div style={{ paddingTop: 10 }}>{content}</div></details>;
  return (
    <section className="issues-panel">
      <div className="issues-detail-toolbar"><button type="button" className="issues-back" onClick={() => setOpen(false)}>목록</button><span className="issues-number">#{detail.item.presentation.number}</span><span className="issues-status">{detail.item.presentation.status.label}</span></div>
      <div className="issues-scroll"><div className="issues-detail-body" style={{ display: "block" }}>
        <h2>{detail.item.presentation.title}</h2>
        <p className="issues-detail-reason">{detail.item.presentation.reason.summary}</p>
        {deciding && section("결정 1", parts.decisions, true)}
        {section("진행", parts.progress, !deciding)}
        {section("작업 제어", parts.control)}
        {section("이슈 내용", parts.content)}
        {section("판정", parts.triage)}
      </div></div>
    </section>
  );
}
