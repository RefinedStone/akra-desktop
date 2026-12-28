// 본 창의 옆 칸에 둔 ChatGPT 개인 대화이다 (plan 25). 읽기 전용이다: 사람과 ChatGPT 가 나눈 글을 보여 준다. dot
// 옆 칸(`DotDock`)과 같은 자리를 쓰지만, 보내기·실시간·중간 메시지가 없다. 서비스가 기록 조회를 제한하면(공식 앱도
// 같은 제한을 쓴다) 재시도 안내를 보인다. 접속은 본 창의 원격 세션을 쓴다.
import { useEffect, useState } from "react";

import { t } from "../../shared/i18n";
import { Markdown } from "../conversation/Markdown";
import { Icon } from "../design/icons";
import { useResizableWidth } from "../design/useResizableWidth";
import { staleNotice } from "../session/chatsProblem";
import { remoteHostStore } from "../session/desktopStore";
import { closeChat } from "../session/uiStore";
import { useZoomFactor, zoomStyle } from "./useZoom";

const MIN_DOCK_WIDTH = 320;
const MAX_DOCK_WIDTH = 640;

export function ChatDock({ host, chatId, readChat }: { readonly host: string; readonly chatId: string; readonly readChat: (id: string) => Promise<void> }) {
  const useStore = remoteHostStore(host);
  const summary = useStore((state) => state.chats.find((candidate) => candidate.id === chatId) ?? null);
  const storedConversation = useStore((state) => state.chatConversation?.id === chatId ? state.chatConversation : null);
  const [width, handle] = useResizableWidth("chat", 420, MIN_DOCK_WIDTH, MAX_DOCK_WIDTH);
  const zoom = useZoomFactor("chat");
  const [loading, setLoading] = useState(true);
  const [hasRead, setHasRead] = useState(false);
  const [refresh, setRefresh] = useState(0);
  const available = summary !== null;

  useEffect(() => {
    if (!available) {
      closeChat();
      return;
    }
    let current = true;
    void readChat(chatId).then(() => {
      if (!current) return;
      setHasRead(true);
      setLoading(false);
    });
    return () => {
      current = false;
    };
  }, [available, chatId, readChat, refresh]);

  if (summary === null) return null;
  const conversation = hasRead ? storedConversation : null;
  const title = conversation?.title ?? summary.title;
  const messages = conversation?.messages ?? [];
  const stale = conversation === null ? null : staleNotice(conversation);

  return (
    <aside className="dot-dock" style={{ width }} aria-label={t("views.chatgptChat", { title })} data-testid="chat-dock">
      <div className="resize-handle" {...handle} />
      <div className="dot-chat" style={zoomStyle(zoom)} data-zoom-scope="chat" data-testid="chat-view">
        <header className="dot-header" data-testid="chat-banner">
          <div className="dot-identity">
            <span className="dot-name">{title}</span>
            <span className="dot-status dot-status-idle" data-testid="chat-source">
              <span className="dot-status-mark" />
              {t("views.chatgptReadOnly")}
            </span>
          </div>
          <span className="bar-spacer" />
          {/* 읽는 중에는 또 보내지 않는다: 겹친 요청이 조회 제한을 부른다. */}
          <button type="button" className="icon-button" title={t("common.refresh")} aria-label={t("common.refresh")} onClick={() => { setLoading(true); setRefresh((count) => count + 1); }} disabled={loading} data-testid="chat-refresh">
            <Icon name="refresh" />
          </button>
          <button type="button" className="icon-button" title={t("common.close")} aria-label={t("common.close")} onClick={closeChat} data-testid="chat-close">
            <Icon name="close" />
          </button>
        </header>
        {stale !== null && <p className="empty-row error" data-testid="chat-stale">{stale}</p>}
        <div className="conversation-wrap">
          <section className="conversation dot-messages" data-testid="chat-messages" aria-busy={loading}>
            <div className="column">
              {conversation === null && loading && <p className="empty-row">{t("views.chatLoading")}</p>}
              {conversation !== null && messages.length === 0 && <p className="empty-row">{t("views.chatEmpty")}</p>}
              {messages.map((message) => {
                const fromAssistant = message.role === "assistant";
                return (
                  <article key={message.id} className={`dot-row ${fromAssistant ? "dot-row-agent" : "dot-row-me"}`} data-testid="chat-message" data-role={message.role}>
                    <div className="dot-bubble-column">
                      <div className={fromAssistant ? "dot-bubble dot-bubble-agent" : "dot-bubble dot-bubble-me"}>
                        {fromAssistant ? <Markdown text={message.text} /> : <p>{message.text}</p>}
                      </div>
                    </div>
                  </article>
                );
              })}
            </div>
          </section>
        </div>
      </div>
    </aside>
  );
}
