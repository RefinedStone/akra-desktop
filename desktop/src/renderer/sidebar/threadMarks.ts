import { useMemo } from "react";
import { useDesktopStore } from "../session/desktopStore";
import type { ThreadMarkSource } from "./threadStatus";

/** 상태 계산에 쓰는 저장소 값이다. 대화 내용이 바뀔 때는 새 객체를 만들지 않는다. */
export function useThreadMarks(): ThreadMarkSource {
  const activeThreadIds = useDesktopStore((state) => state.activeThreadIds);
  const unreadThreadIds = useDesktopStore((state) => state.unreadThreadIds);
  const pendingApprovals = useDesktopStore((state) => state.pendingApprovals);
  const askThreadIds = useDesktopStore((state) => state.askThreadIds);
  const questionIds = useDesktopStore((state) => state.questionIds);
  return useMemo(() => ({ activeThreadIds, unreadThreadIds, pendingApprovals, askThreadIds, questionIds }), [activeThreadIds, unreadThreadIds, pendingApprovals, askThreadIds, questionIds]);
}
