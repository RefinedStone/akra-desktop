// 시안 C · 목록 단추: 대화의 오른쪽 위에 "질문 14개" 단추가 늘 있다. 누르면 목록이 열린다.
import { useContext, useState } from "react";

import { QuestionNavContext } from "../../../src/renderer/conversation/questionNav";
import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { QuestionList } from "./List";

export function QuestionC(_: VariantProps) {
  const { questions } = useContext(QuestionNavContext);
  const [open, setOpen] = useState(false);
  return <div style={{ position: "absolute", top: 10, right: 26, zIndex: 4 }}>
    <button type="button" className="button" aria-expanded={open} onClick={() => setOpen(!open)} data-testid="c59" style={{ boxShadow: "var(--shadow)" }}>질문 {questions.length}개<Icon name="chevronDown" size={12} /></button>
    {open && <QuestionList onPick={() => setOpen(false)} style={{ top: 36, right: 0 }} />}
  </div>;
}
