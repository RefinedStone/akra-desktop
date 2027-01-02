import { t } from "../../shared/i18n";
import { autonomyReasonText } from "./kernelText";
import { T } from "../design/T";
import { ISSUE_AUTONOMY_LABEL, type IssueAutonomyLevel, type IssueAutonomyView } from "./issueInteractions";

export function IssueAutonomyControl({ autonomy, busy, connected, onChange }: {
  autonomy: IssueAutonomyView | undefined;
  busy: boolean;
  connected: boolean;
  onChange(level: IssueAutonomyLevel): Promise<void>;
}) {
  if (!autonomy || autonomy.status !== "ready") {
    const message = autonomy?.status === "policy_blocked"
      ? t("kernel.autonomyBlocked")
      : autonomy?.status === "unavailable" ? t("kernel.autonomyUnknown") : t("kernel.autonomyChecking");
    return <p className="issues-autonomy-unavailable muted" role="status" data-testid="issues-autonomy-unavailable">{message}</p>;
  }
  const value = autonomy.requested_level ?? autonomy.effective_level;
  const offered = autonomy.choices.some((choice) => choice.level === value);
  const disabled = !connected || busy || autonomy.pending;
  return (
    <section className="issues-autonomy" aria-label={t("kernel.issueAutonomy")} data-testid="issues-autonomy">
      <label className="issues-mode-label">
        <span>{t("kernel.autonomy")}</span>
        <select value={value} disabled={disabled} aria-label={t("kernel.issueAutonomy")} data-testid="issues-autonomy-level" onChange={(event) => {
          const choice = autonomy.choices.find((item) => item.level === event.target.value);
          if (choice?.enabled) void onChange(choice.level);
        }}>
          {!offered && <option value={value} disabled>{t("kernel.fromPolicy", { level: ISSUE_AUTONOMY_LABEL[value] ?? value })}</option>}
          {autonomy.choices.map((choice) => <option key={choice.level} value={choice.level} disabled={!choice.enabled}>{ISSUE_AUTONOMY_LABEL[choice.level]}{choice.enabled ? "" : ` · ${t("kernel.cannotChoose")}`}</option>)}
        </select>
      </label>
      <p className="issues-autonomy-summary" data-testid="issues-autonomy-effective">
        <T k="kernel.autonomyNow" values={{ level: <strong>{ISSUE_AUTONOMY_LABEL[autonomy.effective_level] ?? autonomy.effective_level}</strong> }} />
        <span>{t("kernel.autonomyCap", { level: ISSUE_AUTONOMY_LABEL[autonomy.cap] ?? autonomy.cap })}</span>
      </p>
      {autonomy.requested_level == null && <p className="issues-autonomy-help">{t("kernel.autonomyPolicy")}</p>}
      {autonomy.pending && <p className="issues-autonomy-help" role="status">{t("kernel.autonomyApplying")}</p>}
      {(autonomy.requested_level === "auto" || autonomy.effective_level === "auto") && <p className="issues-autonomy-help" data-testid="issues-autonomy-auto-help">{t("kernel.autonomyHint")}</p>}
      {autonomy.choices.filter((choice) => !choice.enabled && choice.reason).map((choice) => <p key={choice.level} className="issues-autonomy-help" data-testid="issues-autonomy-reason">{ISSUE_AUTONOMY_LABEL[choice.level]}: {autonomyReasonText(choice)}</p>)}
      <p className="issues-autonomy-help">{t("kernel.autonomySeparate")}</p>
    </section>
  );
}
