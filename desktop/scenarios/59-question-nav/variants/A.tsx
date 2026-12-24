// 시안 A · 질문 줄: 읽는 답의 질문이 화면 위로 지나가면 대화 위에 한 줄로 남는다. 누르면 그 질문으로 간다. 줄의 끝에서 목록을 연다.
import { useContext, useState } from "react";

import { QuestionNavContext } from "../../../src/renderer/conversation/questionNav";
import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { QuestionList } from "./List";

export function QuestionA(_: VariantProps) {
  const { questions, behind, goTo } = useContext(QuestionNavContext);
  const [open, setOpen] = useState(false);
  const current = questions.find(({ turnId }) => turnId === behind);
  if (!current) return null;
  return <div style={{ position: "absolute", inset: "0 0 auto", zIndex: 4, borderBottom: "1px solid var(--line)", background: "var(--bg)" }}>
    <div className="column" style={{ display: "flex", alignItems: "center", gap: 8, height: 36, position: "relative" }}>
      <button type="button" className="subtle-button" title="이 질문으로 가기" style={{ display: "flex", flex: 1, alignItems: "center", gap: 6, minWidth: 0, textAlign: "left" }} onClick={() => goTo(current.turnId)}>
        <Icon name="arrowUp" size={12} /><span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{current.text}</span>
      </button>
      <button type="button" className="subtle-button" aria-expanded={open} onClick={() => setOpen(!open)} data-testid="c59" style={{ display: "flex", alignItems: "center", gap: 4 }}>질문 {questions.indexOf(current) + 1}/{questions.length}<Icon name="chevronDown" size={12} /></button>
      {open && <QuestionList onPick={() => setOpen(false)} style={{ top: 38, right: 0 }} />}
    </div>
  </div>;
}
