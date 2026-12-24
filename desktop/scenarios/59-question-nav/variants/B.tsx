// 시안 B · 오른쪽 눈금: 질문마다 짧은 눈금이 하나씩 있다. 지금 읽는 답의 눈금이 진하다. 누르면 질문의 글이 펴진다.
import { useContext, useState } from "react";

import { QuestionNavContext } from "../../../src/renderer/conversation/questionNav";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { QuestionList } from "./List";

export function QuestionB(_: VariantProps) {
  const { questions, behind } = useContext(QuestionNavContext);
  const [open, setOpen] = useState(false);
  return <div style={{ position: "absolute", top: "50%", right: 26, zIndex: 4, transform: "translateY(-50%)" }}>
    <button type="button" title="질문 목록" aria-expanded={open} onClick={() => setOpen(!open)} data-testid="c59" style={{ display: "grid", gap: 7, padding: 6 }}>
      {questions.map(({ turnId }) => <span key={turnId} style={{ width: turnId === behind ? 18 : 12, height: 2, justifySelf: "end", background: turnId === behind ? "var(--text)" : "var(--line-strong)" }} />)}
    </button>
    {open && <QuestionList onPick={() => setOpen(false)} style={{ top: 0, right: 34 }} />}
  </div>;
}
