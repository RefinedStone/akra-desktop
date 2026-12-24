// 시안 C · 목록과 상세 나란히: 이슈를 바꾸어도 목록이 남는다. 비교에만 쓴다.
import { useState } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { detailOf, Rows, useParts, useViewing } from "./shared";

export function IssuePanelC({ stage, children }: VariantProps) {
  const [open, setOpen] = useState(false);
  const [tab, setTab] = useState<"progress" | "content" | "triage">(stage === "progress" ? "progress" : "content");
  const detail = detailOf(stage);
  const parts = useParts(detail);
  useViewing(open ? detail.item : null);
  if (stage === "settings") return <>{children}</>;
  return (
    <section className="issues-panel" style={{ flexDirection: "row" }}>
      <div className="issues-scroll" style={{ flex: "0 0 190px", borderRight: "1px solid var(--line)" }}><Rows stage={stage} onOpen={() => setOpen(true)} /></div>
      {open ? <div style={{ display: "flex", flex: 1, flexDirection: "column", minWidth: 0 }}>
        <div className="issues-scroll"><div className="issues-detail-body" style={{ display: "block" }}>
          <h2>{detail.item.presentation.title}</h2>
          <p className="issues-detail-reason">{detail.item.presentation.reason.summary}</p>
          {parts.decisions}
          <nav className="issues-tabs" style={{ margin: "12px 0" }}>{(["progress", "content", "triage"] as const).map((id) => <button type="button" key={id} aria-pressed={tab === id} onClick={() => setTab(id)}>{{ progress: "진행", content: "이슈 내용", triage: "판정" }[id]}</button>)}</nav>
          {parts[tab]}
        </div></div>
        {parts.control}
      </div> : <div className="issues-empty" style={{ flex: 1 }}><strong>이슈를 고르세요</strong></div>}
    </section>
  );
}
