// 목록이나 대화가 화면에 없는 동안 그쪽의 볼 일을 말하는 점이다. 창에 포커스가 있으면 운영체제 알림도 오지 않는다.
import { useRef } from "react";

import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { CLAUDE_HOST } from "../session/desktopSession";
import { remoteHostStore, useDesktopStore } from "../session/desktopStore";
import { useLocalStore } from "../session/localConversation";
import { MOD_KEY, toggleSidebar } from "../session/uiStore";
import { type ResumeThread, useResumeThreads } from "./resumeThreads";
import { StatusMark } from "./Sidebar";
import type { ThreadMark } from "./threadStatus";

const waits = ({ group }: ResumeThread) => group === "mine" || group === "read";
/** 앞의 것이 급하다. 커널의 할 일은 대화의 표시와 따로 온다. */
const urgent = (rows: readonly ResumeThread[]): ThreadMark =>
  (["approval", "question", "failed", "unread"] as const).find((mark) => rows.some((row) => row.mark === mark)) ?? "question";

/** 사이드바를 여닫는 단추이다. 숨긴 동안 볼 일이 생겼거나, 답을 기다리는 대화가 있으면 점이 있다. */
export function SidebarToggle({ shown }: { shown: boolean }) {
  // 패널이 덮은 열린 대화도 화면에 없다.
  const codex = useDesktopStore((state) => state.threadVisible ? state.openThreadId : null);
  const claude = remoteHostStore(CLAUDE_HOST)((state) => state.threadVisible ? state.openThreadId : null);
  const rows = useResumeThreads().filter((row) => waits(row) && row.thread.id !== codex && row.thread.id !== claude);
  const keyOf = ({ thread, mark }: ResumeThread) => `${mark} ${thread.id}`;
  /**
   * 목록에서 이미 본 것이다. 오래 읽지 않은 대화 때문에 점이 늘 있으면 새 일을 알리지 못한다. 숨긴 동안 표시가 바뀐
   * 대화는 뺀다: 다시 일하고 같은 표시로 끝난 것은 새 일이다.
   */
  const seen = useRef<ReadonlySet<string>>(new Set());
  const now = new Set(rows.map(keyOf));
  seen.current = shown ? now : new Set([...seen.current].filter((key) => now.has(key)));
  const waiting = shown ? [] : rows.filter((row) => row.mark === "approval" || row.mark === "question" || !seen.current.has(keyOf(row)));
  const title = t("app.sidebarKey", { key: MOD_KEY });
  return (
    <button type="button" className="icon-button sidebar-toggle" title={waiting.length > 0 ? `${title} · ${t("sidebar.waitingCount", { count: waiting.length, key: MOD_KEY })}` : title}
      onClick={toggleSidebar} aria-expanded={shown} data-testid="sidebar-toggle">
      <Icon name="sidebar" />
      {waiting.length > 0 && <span className={`status-mark status-mark-${urgent(waiting)}`} data-testid="sidebar-waiting" />}
    </button>
  );
}

/** 변경 패널이 열린 대화를 덮은 동안 그 대화에 볼 일이 생겼다는 표시이다. "대화로 돌아가기" 단추 안에 둔다. */
export function CoveredConversationMark() {
  const open = useLocalStore()((state) => state.openThreadId);
  const row = useResumeThreads().find(({ thread }) => thread.id === open);
  return row && waits(row) ? <StatusMark mark={urgent([row])} /> : null;
}
