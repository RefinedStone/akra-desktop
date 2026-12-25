// 따로 모양을 정하지 않은 아이템의 표시이다 (P3 §6.3). 메시지, 생각, 도구 호출은 `turnBlocks` 가 묶어서 대화 화면이 그린다.
// 아는 종류는 사람의 말로, 모르는 종류는 오류 없이 종류와 상태만 보여 준다.
import { memo } from "react";

import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { browserDone } from "./turnBlocks";

function statusOf(item: ThreadItem): string | null {
  const status = (item as { status?: unknown }).status;
  return typeof status === "string" ? status : null;
}

function noteOf(item: ThreadItem): string | null {
  switch (item.type) {
    case "contextCompaction": return "문맥을 압축했습니다.";
    case "enteredReviewMode": return "리뷰를 시작했습니다.";
    case "exitedReviewMode": return "리뷰를 마쳤습니다.";
    case "hookPrompt": return "훅이 모델에게 글을 보냈습니다.";
    case "agentMessage": return ["브라우저 작업을 마쳤습니다", browserDone(item.text)].filter(Boolean).join(" · ");
    default: return null;
  }
}

/** 상태 모델은 바뀐 아이템만 새 객체로 만들므로, 같은 객체면 다시 그리지 않는다. */
export const ItemView = memo(function ItemView({ item }: { item: ThreadItem }) {
  if (item.type === "plan") {
    return (
      <div className="item item-plan">
        <span className="tool-label">계획</span>
        <pre>{item.text}</pre>
      </div>
    );
  }
  const note = noteOf(item);
  if (note) return <div className="item item-other muted">{note}</div>;
  const status = statusOf(item);
  return (
    <div className="item item-other muted">
      {item.type}
      {status ? ` · ${status}` : ""}
    </div>
  );
});
