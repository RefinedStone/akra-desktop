import { useMemo } from "react";
import { useDesktopStore } from "../session/desktopStore";
import type { ThreadMarkSource } from "./threadStatus";

/** 상태 계산에 쓰는 저장소 값이다. 대화 내용이 바뀔 때는 새 객체를 만들지 않는다. */
export function useThreadMarks(useStore = useDesktopStore): ThreadMarkSource {
  const activeThreadIds = useStore((state) => state.activeThreadIds);
  const elsewhereThreadIds = useStore((state) => state.elsewhereThreadIds);
  const unreadThreadIds = useStore((state) => state.unreadThreadIds);
  const pendingApprovals = useStore((state) => state.pendingApprovals);
  const askThreadIds = useStore((state) => state.askThreadIds);
  const questionIds = useStore((state) => state.questionIds);
  const terminals = useStore((state) => state.terminals);
  return useMemo(() => ({ activeThreadIds, elsewhereThreadIds, unreadThreadIds, pendingApprovals, askThreadIds, questionIds, terminals }), [activeThreadIds, elsewhereThreadIds, unreadThreadIds, pendingApprovals, askThreadIds, questionIds, terminals]);
}
