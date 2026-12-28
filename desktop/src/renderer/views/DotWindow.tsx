// dot 하나와의 대화만 보이는 작은 창이다 (D-19). 본 창과 따로 띄워 두고 비서에게 말 걸듯 쓴다. 이 창은 자기
// Gateway 접속을 하나 연다: 그 호스트의 원격 접속이다. `local` 에는 붙지 않는다. 작업 대화와 다른 패널은 없다.
// 머리줄의 단추로 대화를 본 창의 옆 칸으로 되돌린다. 이 창이 열려 있는 동안 답의 알림은 이 창이 낸다.
import { useCallback, useEffect, useRef } from "react";

import { t } from "../../shared/i18n";
import { GATEWAY_OFFLINE } from "../rpc/jsonRpcClient";
import { DesktopSession, remoteHostBridge } from "../session/desktopSession";
import { desktopSessionStore, remoteHostStore } from "../session/desktopStore";
import { dotDraftKey, followOtherWindows, setDraft, useUiStore } from "../session/uiStore";
import type { GatewayRequest } from "../work/notionHub";
import { DotChat } from "./DotChat";
import { notePressed, scrollConversationByKey, selectTextByKey } from "./pageKeys";
import { notifyDotReply } from "./notify";
import { useAppSettings } from "./useAppSettings";
import { useZoom } from "./useZoom";
import { ZoomNotice } from "./Views";
import type { ZoomScope } from "../../shared/zoom";

/** dot 창에서 단축키가 바꾸는 영역이다. */
const dotWindowScope = (): ZoomScope => "dot-window";

export function DotWindow({ host, dotId, clientVersion }: { host: string; dotId: string; clientVersion: string }) {
  const useStore = remoteHostStore(host);
  const session = useRef<DesktopSession | null>(null);
  useZoom(dotWindowScope);
  useAppSettings();
  useEffect(() => {
    const created = new DesktopSession(remoteHostBridge(window.akra.remote, host, "dot-window"), desktopSessionStore(useStore), clientVersion, undefined, true);
    session.current = created;
    created.start();
    return () => {
      created.stop();
      session.current = null;
      window.akra.remote.close(host);
    };
  }, [host, clientVersion, useStore]);
  // 옆 칸에서 쓰던 글을 이어받는다. main 이 한 번만 준다: 창을 다시 읽어도 옛 글이 돌아오지 않는다.
  useEffect(() => {
    window.akra.dots.takeDraft(host, dotId).then(
      (draft) => {
        // 그 사이 이 창에서 쓰기 시작했으면 그 글을 남긴다.
        if (draft && !useUiStore.getState().drafts[dotDraftKey(dotId)]) setDraft(dotDraftKey(dotId), draft);
      },
      () => undefined,
    );
  }, [host, dotId]);
  // 이 창은 본 창과 같은 밝기를 쓴다.
  const theme = useUiStore((state) => state.theme);
  useEffect(() => {
    document.documentElement.dataset.theme = theme;
  }, [theme]);
  useEffect(followOtherWindows, []);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => { scrollConversationByKey(event); selectTextByKey(event); };
    window.addEventListener("keydown", onKey);
    window.addEventListener("pointerdown", notePressed, true);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("pointerdown", notePressed, true);
    };
  }, []);

  const dot = useStore((state) => state.dots.find((candidate) => candidate.id === dotId) ?? null);
  const phase = useStore((state) => state.connection?.phase ?? "connecting");
  const problem = useStore((state) => (state.connection?.phase === "connected" ? state.sessionError : (state.connection?.detail ?? null)));
  const room = dot?.messagingRoomId ?? null;
  const live = useStore((state) => (room ? state.dotLive[room] : undefined));
  const replies = useStore((state) => (room ? (state.dotRefreshes[room] ?? 0) : 0));
  useEffect(() => {
    document.title = dot ? `${dot.displayName} · Akra` : "Akra";
  }, [dot]);
  // dot 이 답을 끝냈는데 이 창이 가려져 있으면 운영체제 알림을 보인다. 누르면 이 창이 앞으로 온다.
  const answered = useStore((state) => (room ? (state.dotReplies[room] ?? 0) : 0));
  const dotName = useRef("");
  dotName.current = dot?.displayName ?? "";
  useEffect(() => {
    if (answered === 0 || dotName.current === "") return;
    if (document.hidden || !document.hasFocus()) notifyDotReply(dotName.current, () => void window.akra.dots.openWindow(host, dotId));
  }, [answered, host, dotId]);
  const request = useCallback<GatewayRequest>((method, params) => {
    const current = session.current;
    return current ? current.requestGatewayService(method, params) : Promise.reject(new Error(GATEWAY_OFFLINE));
  }, []);
  const watchRoom = useCallback((roomId: string) => void session.current?.watchOpenedDotRoom(roomId), []);

  if (!dot) {
    return (
      <div className="dot-window" data-testid="dot-window">
        <p className={problem ? "empty error" : "empty muted"} data-testid="dot-window-state">
          {problem ?? (phase === "connected" ? t("views.dotFinding") : t("views.gatewayConnecting"))}
        </p>
        <ZoomNotice />
      </div>
    );
  }
  return (
    <div className="dot-window" data-testid="dot-window">
      <DotChat dot={dot} live={live} replies={replies} request={request} watchRoom={watchRoom} onSeen={() => {
          if (!room) return;
          useStore.getState().markDotRoomRead(room);
          // 본 창의 사이드바에 남은 "새 답" 표시도 지우게 한다.
          window.akra.dots.reportSeen(host, dotId);
        }}
        onDock={() => window.akra.dots.dock(host, dotId, useUiStore.getState().drafts[dotDraftKey(dotId)] ?? "")} />
      <ZoomNotice />
    </div>
  );
}
