import { t } from "../../shared/i18n";
import type { IssueBindingPauseState } from "./protocol";
import { bindingPauseControlAction, bindingPauseControlLabel, isBindingPauseQuiet } from "./issueBindingPause";

export function IssueBindingPauseControl({ state, connected, busy, onChange }: {
  state: IssueBindingPauseState | null | undefined;
  connected: boolean;
  busy: boolean;
  onChange?: (paused: boolean) => Promise<void>;
}) {
  const current = state?.status === "ready" ? state : null;
  const pending = current?.pending;
  const label = bindingPauseControlLabel(state);
  const action = bindingPauseControlAction(state, connected, busy, onChange != null);
  const toggle = () => { if (current && onChange) void onChange(!current.paused); };
  if (isBindingPauseQuiet(state)) return (
    <button type="button" className="issues-action-button" aria-label={action.label} title={t("kernel.pauseHint")}
      disabled={action.disabled} onClick={toggle} data-testid="issues-binding-pause-toggle">{t("kernel.pause")}</button>
  );
  return <section className="issues-pause" aria-label={t("kernel.pauseSection")} data-testid="issues-binding-pause">
    <strong role="status">{label}</strong>
    <p>{pending?.paused ? t("kernel.pausePending")
      : pending ? t("kernel.resumePending")
        : current?.paused ? t("kernel.pausedHint")
          : t("kernel.pauseUnknown")}</p>
    <button type="button" className="issues-action-button" disabled={action.disabled} onClick={toggle} data-testid="issues-binding-pause-toggle">{action.label}</button>
  </section>;
}
