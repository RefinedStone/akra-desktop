import { useEffect, useRef, useState } from "react";

import { terminalOfOpenThread } from "../session/claudeTerminals";
import { CLAUDE_HOST } from "../session/desktopSession";
import { remoteHostStore } from "../session/desktopStore";
import { isTurnInProgress } from "../conversation/transcript";
import { pullRequestDocuments, type ThreadDocumentsState } from "./threadDocuments";

const IDLE: ThreadDocumentsState = { phase: "idle" };

/** 열린 Claude 대화의 PR 이다. 턴이 끝날 때와 "새로 고침" 때 기록을 다시 읽는다: 터미널에서도 대화가 이어진다. */
export function useClaudeDocuments(shown: boolean, refresh: number, read: (threadId: string) => Promise<unknown>): ThreadDocumentsState {
  const store = remoteHostStore(CLAUDE_HOST);
  const threadId = store((state) => state.connection?.phase === "connected" ? state.openThreadId : null);
  const working = store((state) => isTurnInProgress(state.transcript) || (terminalOfOpenThread(state) ?? "open") !== "open");
  const [state, setState] = useState<ThreadDocumentsState>(IDLE);
  const readAt = useRef(refresh);
  useEffect(() => {
    if (!shown || !threadId) return;
    // 아직 읽지 못한 대화와 "새로 고침"은 턴이 도는 동안에도 읽는다.
    if (working && state.phase === "loaded" && state.threadId === threadId && readAt.current === refresh) return;
    let current = true;
    setState((previous) => previous.phase === "loaded" && previous.threadId === threadId ? previous : { phase: "loading", threadId });
    read(threadId).then(
      (thread) => {
        if (!current) return;
        readAt.current = refresh;
        const documents = pullRequestDocuments(thread);
        setState(documents ? { phase: "loaded", threadId, documents, empty: "Claude Code 가 이 대화에 적은 PR 이 없습니다. 다른 외부 문서는 찾지 않습니다." } : IDLE);
      },
      (error: unknown) => current && setState({ phase: "failed", threadId, message: error instanceof Error ? error.message : String(error) }),
    );
    return () => { current = false; };
  }, [shown, threadId, working, refresh, read]);
  return state.phase !== "idle" && state.threadId === threadId ? state : IDLE;
}
