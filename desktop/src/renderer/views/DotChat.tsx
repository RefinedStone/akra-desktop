// dot 과의 대화 화면이다 (D-19). 비서와 나누는 대화처럼 보인다: 머리줄에 이름과 지금 상태, 날짜로 나눈 말풍선,
// dot 이 답을 만드는 동안의 표시, 내 글의 "읽음". 본 창의 옆 칸(`DotDock`)과 dot 창(`DotWindow`)이 함께 쓴다.
//
// 읽기: 메시지 방을 Gateway 의 `akra/dots/messages` 로 읽는다. 화면을 열 때, "새로 고침"을 누를 때, dot 이 답을
// 끝냈을 때(`replies` 가 늘 때) 읽는다. dot 이 일하는 동안에는 짧은 간격으로 읽는다: 답보다 먼저 온 중간 메시지를
// 바로 보인다. 실시간 통로가 끊겨 있을 때는, 보낸 뒤 답이 올 때까지 짧은 간격으로 읽는다.
// 쓰기: 기본은 읽기 전용이다. 사용자가 이 dot 에 보내기를 한 번 허락하면 입력창이 나타나고 `akra/dots/send` 로
// 보낸다 ("세션 한 번 허용").
import { AKRA_WORK_METHODS, type ThrowsResult } from "../../shared/akraWork";
import { t } from "../../shared/i18n";
import { askConfirm } from "../design/askConfirm";
import { type KeyboardEvent, useEffect, useLayoutEffect, useReducer, useRef, useState } from "react";

import { isNewLineKey, isSendKey } from "../conversation/composerKeys";
import { Markdown } from "../conversation/Markdown";
import { useCompositionCommit } from "../conversation/useCompositionCommit";
import { Icon } from "../design/icons";
import type { DotLive, DotMessage, DotSummary } from "../session/desktopStore";
import { useSettings } from "../session/settingsStore";
import { dotDraftKey, setDotSend, setDraft, useUiStore } from "../session/uiStore";
import type { GatewayRequest } from "../work/notionHub";
import { akraMessageIds, allowDotSending, dayLabel, dotStatusLine, nextDotReplyWait, isDotSendingAllowed, isSentDraft, lastReadMessageId, markDotSendingAllowed, messageClock, REPLY_POLL_MS, REPLY_WAIT_LIMIT_MS, ROOM_MESSAGE_LIMIT, sendFailure, tooLong } from "./dotSend";
import { useZoomFactor, zoomStyle } from "./useZoom";

const DOTS_MESSAGES_METHOD = "akra/dots/messages";
const DOTS_SEND_METHOD = "akra/dots/send";
/** 답이 끝났다는 알림 뒤에 한 번 더 읽기까지의 시간이다. 메시지가 알림보다 조금 늦게 방에 들어올 때를 덮는다. */
const SETTLE_REFRESH_MS = 1_500;
/** 맨 아래에서 이만큼 안에 있으면 새 글을 따라간다. */
const BOTTOM_THRESHOLD_PX = 64;

type ChatState = { phase: "loading" } | { phase: "loaded"; messages: DotMessage[]; dotReadAt: string | null; /** 그 뒤의 읽기가 실패한 이유이다. */ problem?: string } | { phase: "failed"; message: string };

export interface DotChatProps {
  dot: DotSummary;
  /** 방의 실시간 상태이다. 아직 받지 못했으면 없다. */
  live: DotLive | undefined;
  /** 대화를 다시 읽어야 하는 횟수이다 (`dotRefreshes`): 답이 끝났거나 실시간 통로가 다시 붙었다. 늘면 읽는다. */
  replies: number;
  request: GatewayRequest;
  /** 창 안에서 대화가 보인다. 최대화한 다른 패널에 가려져 있으면 false이다. */
  visible?: boolean;
  /** 이 방의 실시간 상태를 청한다. */
  watchRoom(roomId: string): void;
  /** 사용자가 이 대화의 새 메시지를 봤다. */
  onSeen(): void;
  /** 이 대화를 작은 창으로 옮긴다. 옆 칸에만 있다. */
  onPopOut?(): void;
  /** 이 대화를 본 창의 옆 칸으로 옮긴다. dot 창에만 있다. */
  onDock?(): void;
  /** 옆 칸을 닫는다. 옆 칸에만 있다. dot 창은 창의 닫기 단추를 쓴다. */
  onClose?(): void;
}

export function DotAvatar({ name, size = 28 }: { name: string; size?: number }) {
  return (
    <span className="dot-avatar" style={{ width: size, height: size, fontSize: Math.round(size * 0.46) }} aria-hidden="true">
      {(name.trim()[0] ?? "?").toUpperCase()}
    </span>
  );
}

/** 대화를 열거나 보내기를 허용하면 바로 쓸 수 있게 한다. */
const focusInput = (input: HTMLTextAreaElement | null) => input?.focus();

export function DotChat({ dot, live, replies, request, visible = true, watchRoom, onSeen, onPopOut, onDock, onClose }: DotChatProps) {
  // `onDock` 은 dot 창에만 있다. 옆 칸과 창은 배율을 따로 둔다.
  const zoomScope = onDock ? "dot-window" : "dot";
  const zoom = useZoomFactor(zoomScope);
  const [state, setState] = useState<ChatState>({ phase: "loading" });
  const [refresh, setRefresh] = useState(0);
  // 허락은 dot 의 id 로만 읽는다. 확인을 기다리는 사이 dot 이 바뀌어도 답은 물은 dot 에만 적용된다.
  const canSend = isDotSendingAllowed(dot.id);
  const [, showPermission] = useReducer((count: number) => count + 1, 0);
  // 쓰던 글은 dot 마다 화면 밖에 둔다. 다른 dot 이나 작업 대화를 보고 돌아와도 남는다. 보내면 지운다.
  const draftKey = dotDraftKey(dot.id);
  const draft = useUiStore((ui) => ui.drafts[draftKey] ?? "");
  // 전송의 상태도 dot 마다 화면 밖에 둔다. 답을 기다리는 사이 다른 화면을 보고 와도 다시 보낼 수 없고, 그 결과를 본다.
  const lastSend = useUiStore((ui) => ui.dotSends[dot.id]);
  const sending = lastSend?.phase === "sending";
  const sendError = lastSend?.phase === "failed" ? lastSend.message : null;
  const sentAt = lastSend?.phase === "sent" ? lastSend.at : null;
  /** 보낸 뒤 답을 기다리기 시작한 시각이다. null 이면 기다리지 않는다. 실시간 통로가 없을 때만 쓴다. */
  const [waitingSince, setWaitingSince] = useState<number | null>(null);
  const previousLive = useRef<Pick<DotLive, "connected" | "working"> | undefined>(undefined);
  const scroller = useRef<HTMLElement | null>(null);
  /** 맨 아래를 보고 있다. 위의 글을 읽는 동안에는 새 글이 와도 그 자리에 둔다. */
  const follow = useRef(true);
  const [atBottom, setAtBottom] = useState(true);
  const roomId = dot.messagingRoomId;
  // 읽기를 시작한 뒤 다른 패널이 대화를 가릴 수 있다. 완료 시점의 가시성을 확인한다.
  const visibleNow = useRef(visible);
  visibleNow.current = visible;
  const liveConnected = live?.connected === true;
  const working = liveConnected && live.working;

  useEffect(() => {
    setWaitingSince(null);
    previousLive.current = undefined;
    setState({ phase: "loading" });
    // 다른 창(본 창이나 dot 창)에서 이미 허락했으면 다시 묻지 않는다. 허락은 main 이 앱을 켠 동안 가진다.
    let current = true;
    window.akra.dots.isSendAllowed(dot.id).then(
      (allowed) => {
        if (!allowed) return;
        markDotSendingAllowed(dot.id);
        if (current) showPermission();
      },
      () => undefined,
    );
    return () => {
      current = false;
    };
  }, [dot.id]);
  // 다시 붙으면 목록을 새로 읽어 `dot` 이 새 객체가 된다. 그 접속에서도 이 방을 보게 다시 청한다.
  useEffect(() => {
    if (dot.messagingRoomId !== null) watchRoom(dot.messagingRoomId);
  }, [dot, watchRoom]);
  const allowSending = async () => {
    const allowed = await allowDotSending(dot.id, (message) => askConfirm(message, t("common.allow")));
    if (allowed) window.akra.dots.allowSend(dot.id);
    showPermission();
  };

  // 보낸 글이 접수됐다. 다른 화면을 보고 온 사이에 접수됐어도 읽고 답을 기다린다.
  useEffect(() => {
    if (sentAt === null || Date.now() - sentAt > REPLY_WAIT_LIMIT_MS) return;
    setRefresh((count) => count + 1);
    setWaitingSince(sentAt);
  }, [sentAt]);

  // 접수됐는지 모르는 글이 있다. 방을 다시 읽어 보인다.
  useEffect(() => {
    if (sendError !== null) setRefresh((count) => count + 1);
  }, [sendError]);

  // 중간 메시지는 완료 근거가 아니다. 연결된 상태의 working → idle 만 대기를 끝낸다.
  // 작업 도중 live 통로가 끊기면 그때부터 제한 시간 동안 GET을 계속한다.
  useEffect(() => {
    const next = { connected: liveConnected, working: live?.working === true };
    const before = previousLive.current;
    previousLive.current = next;
    setWaitingSince((waiting) => nextDotReplyWait(waiting, before, next, Date.now()));
  }, [roomId, liveConnected, live?.working]);

  // dot 이 답을 끝냈다. 바로 읽고, 조금 뒤에 한 번 더 읽는다.
  useEffect(() => {
    if (replies === 0) return;
    setRefresh((count) => count + 1);
    const timer = window.setTimeout(() => setRefresh((count) => count + 1), SETTLE_REFRESH_MS);
    return () => window.clearTimeout(timer);
  }, [replies]);

  // dot 이 일하는 동안에는 짧은 간격으로 다시 읽는다. 서비스는 새 메시지를 알리지 않는다. dot 은 답보다 먼저 중간
  // 메시지("확인해볼게요")를 방에 넣는다: 답이 끝날 때만 읽으면 그 메시지가 답과 함께 나타난다. 숨겨진 창은 읽지
  // 않는다: 답이 끝날 때의 읽기가 모두 가져온다.
  useEffect(() => {
    if (!working) return;
    const timer = window.setInterval(() => {
      if (!document.hidden && visibleNow.current) setRefresh((count) => count + 1);
    }, REPLY_POLL_MS);
    return () => window.clearInterval(timer);
  }, [working]);

  // 실시간 통로가 없으면 완료를 판별할 수 없으므로 제한 시간까지 읽는다.
  useEffect(() => {
    if (waitingSince === null || liveConnected) return;
    const timer = window.setInterval(() => {
      if (Date.now() - waitingSince > REPLY_WAIT_LIMIT_MS) {
        setWaitingSince(null);
      } else {
        setRefresh((count) => count + 1);
      }
    }, REPLY_POLL_MS);
    return () => window.clearInterval(timer);
  }, [waitingSince, liveConnected]);

  // 읽기는 한 번에 하나만 한다. 읽는 동안 온 요청(폴링, 답 알림)은 진행 중인 읽기를 버리지 않고, 그 읽기가 끝난
  // 뒤에 한 번 더 읽게 한다. 읽기가 간격보다 느려도 답을 잃지 않는다. 방이 바뀌면 진행 중인 읽기의 답은 버린다.
  const reading = useRef<{ roomId: string; again: boolean } | null>(null);
  const seen = useRef(onSeen);
  seen.current = onSeen;
  /** 창이나 대화가 가려진 동안 답을 불러왔다. 실제로 다시 보일 때 읽은 것으로 한다. */
  const loadedWhileHidden = useRef(false);
  useEffect(() => {
    if (roomId === null) return;
    if (reading.current?.roomId === roomId) {
      reading.current.again = true;
      return;
    }
    const read = () => {
      const ticket = { roomId, again: false };
      reading.current = ticket;
      // 이전 성공 뒤에 새 읽기가 시작됐으면 그 결과를 기다린다. 실패한 새 답을 읽음 처리하지 않는다.
      loadedWhileHidden.current = false;
      // 이미 보이는 대화는 다시 읽는 동안 그대로 둔다. 화면이 깜빡이지 않는다.
      setState((previous) => (previous.phase === "loaded" ? previous : { phase: "loading" }));
      // 이 읽기가 아직 유효하면 끝낸다. 밀린 요청이 있으면 다음 읽기를 시작한다. 돌려주는 값은 이 읽기가 가장 새
      // 읽기인지이다: 다음 읽기를 시작했으면 "latest" 가 아니다.
      const done = (): "stale" | "superseded" | "latest" => {
        if (reading.current !== ticket) return "stale";
        reading.current = null;
        if (!ticket.again) return "latest";
        read();
        return "superseded";
      };
      request<{ messages: DotMessage[]; dotReadAt?: string | null }>(DOTS_MESSAGES_METHOD, { roomId }).then(
        (response) => {
          const outcome = done();
          if (outcome === "stale") return;
          setState({ phase: "loaded", messages: response.messages, dotReadAt: response.dotReadAt ?? null });
          // 다음 읽기가 밀려 있으면 이 응답은 새 답을 담지 않았을 수 있다. 읽은 것으로 하지 않는다. 다음 읽기가
          // 성공하면 그때 한다.
          if (outcome === "superseded") return;
          // 창과 대화가 모두 보일 때만 읽은 것으로 한다. 가려진 동안 불러온 답은 복원할 때 처리한다.
          if (document.hidden || !visibleNow.current) {
            loadedWhileHidden.current = true;
          } else {
            seen.current();
          }
        },
        (error: unknown) => {
          // 다음 읽기가 시작됐으면 그 결과를 기다린다. 이 실패로 화면을 바꾸지 않는다.
          if (done() !== "latest") return;
          const message = error instanceof Error ? error.message : String(error);
          // 읽던 대화는 남긴다.
          setState((previous) => (previous.phase === "loaded" ? { ...previous, problem: message } : { phase: "failed", message }));
        },
      );
    };
    read();
  }, [roomId, refresh, request]);
  // Akra 가 보낸 글을 장부에서 안다. 방을 읽을 때마다 묻는다: 장부는 보낸 글을 방보다 늦게 알 수 있다. 읽지 못하거나
  // 던지기를 모르는 Gateway 이면 표시만 없다.
  const [sentByAkra, setSentByAkra] = useState<ReadonlySet<string>>(new Set());
  const roomMessages = state.phase === "loaded" ? state.messages : undefined;
  useEffect(() => {
    if (roomMessages === undefined) return;
    // 늦게 온 앞의 답이 새 표시를 지우지 않는다.
    let current = true;
    request<ThrowsResult>(AKRA_WORK_METHODS.throws, {}).then((result) => current && setSentByAkra(akraMessageIds(result)), () => undefined);
    return () => {
      current = false;
    };
  }, [roomMessages, request]);
  // 방이 바뀌거나 화면을 떠나면 진행 중인 읽기의 답을 쓰지 않는다.
  useEffect(
    () => () => {
      reading.current = null;
      loadedWhileHidden.current = false;
    },
    [roomId],
  );
  // 숨겨졌던 창이나 대화가 다시 보이면, 가려진 동안 화면에 불러온 답만 읽은 것으로 한다. 아직 읽는 중이거나 읽기에
  // 실패했으면 화면에 답이 없으므로 표시를 지우지 않는다. 읽는 중이던 것은 끝날 때 위에서 처리한다.
  useEffect(() => {
    const onVisible = () => {
      if (document.hidden || !visibleNow.current || reading.current !== null || !loadedWhileHidden.current) return;
      loadedWhileHidden.current = false;
      seen.current();
    };
    onVisible();
    document.addEventListener("visibilitychange", onVisible);
    return () => document.removeEventListener("visibilitychange", onVisible);
  }, [visible]);

  // 맨 아래를 보고 있었으면, 글이 늘거나 입력창이 커져서 대화 영역이 줄어도 맨 아래를 보인다.
  useEffect(() => {
    const view = scroller.current!;
    const observer = new ResizeObserver(() => { if (follow.current) view.scrollTop = view.scrollHeight; });
    observer.observe(view);
    observer.observe(view.firstElementChild!);
    return () => observer.disconnect();
  }, []);
  // 방은 최근 글만 준다. 앞의 글이 빠진 만큼 새 글이 오면 크기가 그대로여서 위의 관찰이 알지 못한다.
  const newestMessageId = state.phase === "loaded" ? state.messages.at(-1)?.id : undefined;
  useLayoutEffect(() => {
    if (follow.current) scroller.current!.scrollTop = scroller.current!.scrollHeight;
  }, [newestMessageId]);
  const toBottom = () => {
    follow.current = true;
    setAtBottom(true);
    scroller.current!.scrollTop = scroller.current!.scrollHeight;
  };

  const over = tooLong(draft);
  const send = () => {
    const text = draft.trim();
    // 저장소의 지금 값도 본다. 그려진 값은 한 박자 늦을 수 있다.
    if (roomId === null || text.length === 0 || over !== null || useUiStore.getState().dotSends[dot.id]?.phase === "sending") return;
    const dotId = dot.id;
    toBottom();
    setDotSend(dotId, { phase: "sending" });
    request<{ sent: boolean }>(DOTS_SEND_METHOD, { roomId, text }).then(
      () => {
        // 보낸 글이 아직 초안으로 남아 있을 때만 지운다. 답을 기다리는 사이 다른 화면을 보고 와서 쓴 새 글은 남긴다.
        if (isSentDraft(useUiStore.getState().drafts[draftKey], text)) setDraft(draftKey, "");
        setDotSend(dotId, { phase: "sent", at: Date.now() });
      },
      (error: unknown) => {
        // 실패하면 글을 입력창에 남긴다.
        setDotSend(dotId, { phase: "failed", message: error instanceof Error ? error.message : String(error) });
      },
    );
  };
  const ime = useCompositionCommit();
  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    const { sendKey } = useSettings.getState();
    if (ime.isCommitKey(event, isNewLineKey(event, sendKey))) return;
    if (isSendKey(event, sendKey)) {
      event.preventDefault();
      send();
    }
  };

  const messages = state.phase === "loaded" ? state.messages : [];
  const problem = state.phase === "loaded" ? state.problem : undefined;
  const readId = state.phase === "loaded" ? lastReadMessageId(messages, state.dotReadAt) : null;
  const status = dotStatusLine(dot, live);
  return (
    <div className="dot-chat" style={zoomStyle(zoom)} data-zoom-scope={zoomScope} data-testid="dot-view">
      <header className="dot-header" data-testid="dot-banner">
        <DotAvatar name={dot.displayName} size={36} />
        <div className="dot-identity">
          <span className="dot-name">{dot.displayName}</span>
          <span className={`dot-status dot-status-${status.tone}`} data-testid="dot-status">
            <span className="dot-status-mark" />
            {status.text}
          </span>
        </div>
        <span className="bar-spacer" />
        {/* 실시간으로 받는 동안에는 새로 고침이 필요 없다. 통로가 끊겼거나 대화를 읽지 못했을 때만 보인다. */}
        {roomId !== null && (!liveConnected || state.phase === "failed" || problem !== undefined) && (
          <button type="button" className="icon-button" title={t("common.refresh")} aria-label={t("common.refresh")} onClick={() => setRefresh((count) => count + 1)} data-testid="dot-refresh">
            <Icon name="refresh" />
          </button>
        )}
        {/* 전송 답을 기다리는 동안에는 옮기지 않는다. 옮긴 곳은 "전송 중"을 모르므로 같은 글을 다시 보낼 수 있다. */}
        {onPopOut && (
          <button type="button" className="icon-button" title={t("views.dotPopOut")} aria-label={t("views.dotPopOut")} onClick={onPopOut} disabled={sending} data-testid="dot-pop-out">
            <Icon name="popOut" />
          </button>
        )}
        {onDock && (
          <button type="button" className="icon-button" title={t("views.dotDockBack")} aria-label={t("views.dotDockBack")} onClick={onDock} disabled={sending} data-testid="dot-dock-back">
            <Icon name="panel" />
          </button>
        )}
        {onClose && (
          <button type="button" className="icon-button" title={t("common.close")} aria-label={t("common.close")} onClick={onClose} data-testid="dot-close">
            <Icon name="close" />
          </button>
        )}
      </header>
      <div className="conversation-wrap">
        <section className="conversation dot-messages" data-testid="dot-chat" ref={scroller} onScroll={({ currentTarget: view }) => {
          follow.current = view.scrollHeight - view.scrollTop - view.clientHeight < BOTTOM_THRESHOLD_PX;
          setAtBottom(follow.current);
        }}>
          <div className="column">
            {roomId === null && <p className="empty-row">{t("views.dotNoRoom")}</p>}
            {roomId !== null && state.phase === "loading" && <p className="empty-row">{t("views.chatLoading")}</p>}
            {roomId !== null && state.phase === "failed" && <p className="empty-row error">{t("views.dotReadFailed", { reason: state.message })}</p>}
            {roomId !== null && state.phase === "loaded" && messages.length === 0 && <p className="empty-row">{t("views.dotEmpty")}</p>}
            {messages.length >= ROOM_MESSAGE_LIMIT && <p className="empty-row" data-testid="dot-recent-only">{t("views.dotRecent", { count: ROOM_MESSAGE_LIMIT })}</p>}
            {messages.map((message, index) => {
              const previous = messages[index - 1];
              const newDay = previous === undefined || dayLabel(previous.createdAt) !== dayLabel(message.createdAt);
              // 같은 사람이 이어서 보낸 글은 한 묶음으로 붙인다.
              const grouped = !newDay && previous?.fromDot === message.fromDot;
              return (
                <div key={message.id}>
                  {newDay && (
                    <div className="dot-day" data-testid="dot-day">
                      <span>{dayLabel(message.createdAt)}</span>
                    </div>
                  )}
                  <article className={`dot-row ${message.fromDot ? "dot-row-agent" : "dot-row-me"}${grouped ? " dot-row-grouped" : ""}`} data-testid="dot-message" data-from-dot={message.fromDot}>
                    {message.fromDot && (grouped ? <span className="dot-avatar-gap" /> : <DotAvatar name={message.author || dot.displayName} />)}
                    <div className="dot-bubble-column">
                      <div className={message.fromDot ? "dot-bubble dot-bubble-agent" : "dot-bubble dot-bubble-me"}>{message.fromDot ? <Markdown text={message.text} /> : <p>{message.text}</p>}</div>
                      <span className="dot-meta">
                        {messageClock(message.createdAt)}
                        {sentByAkra.has(message.id) && <span data-testid="dot-sent-by-akra"> · {t("views.dotSentByAkra")}</span>}
                        {message.id === readId && <span data-testid="dot-read"> · {t("common.read")}</span>}
                      </span>
                    </div>
                  </article>
                </div>
              );
            })}
            {working && (
              <article className="dot-row dot-row-agent" data-testid="dot-typing">
                <DotAvatar name={dot.displayName} />
                <div className="dot-bubble dot-bubble-agent dot-typing" role="status" aria-label={t("views.dotTyping", { name: dot.displayName })}>
                  <span className="dot-typing-marks" aria-hidden="true">
                    <i />
                    <i />
                    <i />
                  </span>
                  {live.activityLabel && <span className="dot-typing-label">{live.activityLabel}</span>}
                </div>
              </article>
            )}
            {problem !== undefined && <p className="empty-row error" role="status" data-testid="dot-read-problem">{t("views.dotRefreshFailed", { reason: problem })}</p>}
          </div>
        </section>
        {!atBottom && (
          <button type="button" className="jump-bottom" title={t("common.toBottom")} aria-label={t("common.toBottom")} onClick={toBottom}>
            <Icon name="chevronDown" />
          </button>
        )}
      </div>
      {roomId !== null && !canSend && (
        <div className="dot-consent" data-testid="dot-consent">
          <span>{t("views.dotReadOnly", { name: dot.displayName })}</span>
          <button type="button" className="chip-button selected" onClick={allowSending} data-testid="dot-allow-send">
            {t("views.dotAllow")}
          </button>
        </div>
      )}
      {roomId !== null && canSend && (
        <div className="composer-area">
          <div className="column">
            {sendError && <p className="error" role="alert">{sendFailure(sendError)}</p>}
            {over && <p className="error" role="alert" data-testid="dot-too-long">{over}</p>}
            {waitingSince !== null && !liveConnected && (
              <p className="muted" data-testid="dot-waiting">
                {t("views.dotWaiting")}
              </p>
            )}
            <div className="composer">
              <textarea
                ref={focusInput}
                value={draft}
                rows={1}
                onChange={(event) => setDraft(draftKey, event.target.value)}
                {...ime.props}
                onKeyDown={onKeyDown}
                placeholder={t("views.dotPlaceholder", { name: dot.displayName })}
                aria-label={t("views.dotPlaceholder", { name: dot.displayName })}
                readOnly={sending}
                data-testid="dot-composer-input"
              />
              <div className="composer-bar">
                <span className="bar-spacer" />
                <button type="button" className="round-button send" title={t("common.send")} aria-label={t("common.send")} onClick={send} disabled={sending || draft.trim().length === 0 || over !== null} data-testid="dot-composer-send">
                  <Icon name="arrowUp" />
                </button>
              </div>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
