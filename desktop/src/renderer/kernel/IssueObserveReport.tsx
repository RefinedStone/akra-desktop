import { t } from "../../shared/i18n";
import { ISSUE_MODE_LABEL } from "./IssueTriageView";
import type { IssueTriageObserveReportState } from "./protocol";

const COUNTS = [
  ["total", t("kernel.allTracked")],
  ["blocked", t("kernel.progressBlocked")],
  ["deferred", t("kernel.onHold")],
  ["needs_info", t("kernel.needsInfo")],
  ["unknown", t("common.unknown")],
  ["untriaged", t("kernel.notTriaged")],
  ["stale", t("kernel.triageStale")],
  ["observation_only", t("kernel.observeOnly")],
] as const;

/** 전체 binding 보고를 그대로 표시한다. 현재 페이지 항목으로 합산하지 않는다. */
export function IssueObserveReport({ report }: { report: IssueTriageObserveReportState | null | undefined }) {
  return (
    <section className="issues-report" aria-label={t("kernel.observeReport")} data-testid="issues-report">
      <h2>{t("kernel.observeReport")}</h2>
      <p className="issues-section-description" data-testid="issues-report-scope">{t("kernel.reportScope")}</p>
      {!report ? <p className="issues-inline-notice muted" role="status">{t("kernel.reportUnreadable")}</p> : (
        <>
          {report.binding_id && <p className="issues-report-binding"><span>{t("kernel.connection")}</span><code data-testid="issues-report-binding">{report.binding_id}</code></p>}
          <p className="issues-report-assumption">{report.assumed_mode ? t("kernel.assumedMode", { mode: ISSUE_MODE_LABEL[report.assumed_mode] }) : t("kernel.assumedModeUnknown")}</p>
          {report.policy_blocked && <p className="issues-inline-notice warning" role="status" data-testid="issues-report-policy-blocked">{t("kernel.policyNeedsCheck")}</p>}
          <dl className="issues-report-primary">
            <div><dt>{t("kernel.autoStart")}</dt><dd data-testid="issues-report-automatic-start">{report.automatic_start}</dd></div>
            <div><dt>{t("kernel.humanApproval")}</dt><dd data-testid="issues-report-human-approval">{report.human_approval}</dd></div>
            <div><dt>{t("kernel.excluded")}</dt><dd data-testid="issues-report-excluded">{report.excluded}</dd></div>
          </dl>
          <dl className="issues-report-counts">
            {COUNTS.map(([key, label]) => <div key={key}><dt>{label}</dt><dd data-testid={`issues-report-${key}`}>{report[key]}</dd></div>)}
          </dl>
        </>
      )}
    </section>
  );
}
