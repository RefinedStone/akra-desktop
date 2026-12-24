// 세 시안이 같이 쓰는 질문 목록이다. 지금 읽는 답의 질문을 표시한다.
import { useContext } from "react";

import { QuestionNavContext } from "../../../src/renderer/conversation/questionNav";

export function QuestionList({ onPick, style }: { onPick(): void; style: React.CSSProperties }) {
  const { questions, behind, goTo } = useContext(QuestionNavContext);
  return <ol className="menu" style={{ position: "absolute", bottom: "auto", left: "auto", width: 420, maxHeight: 380, overflowY: "auto", ...style }}>
    {questions.map(({ turnId, text }, index) => <li key={turnId} ref={turnId === behind ? (row) => row?.scrollIntoView({ block: "nearest" }) : undefined}>
      <button type="button" aria-current={turnId === behind} style={turnId === behind ? { background: "var(--bg-active)" } : undefined}
        onClick={() => { goTo(turnId); onPick(); }}>
        <span className="muted" style={{ width: 20, textAlign: "right" }}>{index + 1}</span>
        <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{text}</span>
      </button>
    </li>)}
  </ol>;
}
