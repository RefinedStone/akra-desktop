// 대화 밖의 화면이다 (R10): 새 스레드(홈), 현황판, 검색과 명령, 단축키 목록, 알림.
import { t } from "../../shared/i18n";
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
        // 누르면 사라지는 단추가 쓰던 자리의 포커스를 가져가지 않게 한다.
        <div key={item.id} className="toast" onMouseDown={(event) => { if ((event.target as Element).closest("button")) event.preventDefault(); }}>
          <span>{item.text}</span>
          {item.action && <button type="button" className="button" data-testid="toast-action" onClick={() => { dismissToast(item.id); item.action!.run(); }}>{item.action.label}</button>}
          <button type="button" className="icon-button" title={t("views.closeNotice")} onClick={() => dismissToast(item.id)}><Icon name="close" size={12} /></button>
        </div>
      ))}
    </div>
  );
}


export { CommandPalette, commandHandlers, ShortcutsDialog, useShortcuts } from "./CommandViews";
