// 대화 밖의 화면이다 (R10): 새 스레드(홈), 현황판, 검색과 명령, 단축키 목록, 알림.
import { Icon } from "../design/icons";
import { dismissToast, useUiStore } from "../session/uiStore";

export { Fleet } from "./Fleet";
export { Home } from "./Home";

/** 확대 값을 바꾼 직후에 배율을 잠깐 보인다 (plan 26 Z2). */
export function ZoomNotice() {
  const text = useUiStore((state) => state.zoomNotice);
  if (text === null) return null;
  return (
    <div className="zoom-notice" role="status" data-testid="zoom-notice">
      {text}
    </div>
  );
}

export function Toasts() {
  const toasts = useUiStore((state) => state.toasts);
  return (
    <div className="toasts" aria-live="polite">
      {toasts.map((item) => (
        <div key={item.id} className="toast">
          <span>{item.text}</span>
          {item.undo && <button type="button" className="button" data-testid="toast-undo" onClick={() => { dismissToast(item.id); item.undo!(); }}>되돌리기</button>}
          <button type="button" className="icon-button" title="알림 닫기" onClick={() => dismissToast(item.id)}><Icon name="close" size={12} /></button>
        </div>
      ))}
    </div>
  );
}


export { CommandPalette, commandHandlers, ShortcutsDialog, useShortcuts } from "./CommandViews";
