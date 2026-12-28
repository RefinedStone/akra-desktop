import { Component, Suspense, lazy, useMemo, useState, type ReactNode } from "react";
import { t } from "../../shared/i18n";
import { panelLoaders, type RegisteredPanelProps } from "./registry";
import type { RegisteredPanelId } from "./panelDefinitions";

class PanelBoundary extends Component<{ children: ReactNode; retry(): void }, { failed: boolean }> {
  override state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  override render() {
    if (this.state.failed) return <div role="alert" className="empty-row">
      <p>{t("extensions.panelFailed")}</p>
      <button type="button" onClick={this.props.retry}>{t("extensions.reopenPanel")}</button>
    </div>;
    return this.props.children;
  }
}

/** 로딩·실패는 이 화면의 수명에만 속한다. close/disable 뒤 module이 와도 패널을 다시 열지 않는다. */
export function ExtensionPanel({ id, ...props }: RegisteredPanelProps & { id: RegisteredPanelId }) {
  const [attempt, setAttempt] = useState(0);
  const loader = panelLoaders[id];
  const Panel = useMemo(() => lazy(loader), [loader, attempt]);
  // 새 커널의 활성 상태가 확인되기 전에는 대기 중인 글 선택을 소비하지 않는다.
  if (!props.enabled) return <p className="empty-row" role="status">{t("extensions.checkingState")}</p>;
  return <PanelBoundary key={`${id}:${props.scopeKey}:${attempt}`} retry={() => setAttempt(value => value + 1)}>
    <Suspense fallback={<p className="empty-row" role="status">{t("extensions.openingPanel")}</p>}>
      <Panel {...props} />
    </Suspense>
  </PanelBoundary>;
}
