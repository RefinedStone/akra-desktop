import { kernelTextOf, t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { expectedGateText, issueReadinessDisplay, readinessModesText, readinessReasonText, validationErrorText, type IssueDraftReadiness } from "./issueDraft";

/** 자동화 예상이다. 한 줄로 답하고, 펼치면 관문과 예상 라벨이 있다. */
export function IssueAutomationForecast({ label, ...props }: { label: string } & Parameters<typeof IssueReadinessPanel>[0]) {
  return <details className="issue-create-auto" data-testid="issue-create-auto">
    <summary><Icon name="bolt" size={13} />{label}: {automationLine(props.result, props.pending)}</summary>
    <IssueReadinessPanel {...props} />
  </details>;
}

function automationLine(result: IssueDraftReadiness | undefined, pending: boolean): string {
  const display = issueReadinessDisplay(result, pending);
  if (display.status === "pending") return t("work.checkingNow");
  if (display.status === "unavailable") return t("work.noResult");
  return display.status === "assessed" ? readinessModesText(display.assessment) : kernelTextOf(`readinessBlock.${display.reason}`, display.summary);
}

export function IssueReadinessPanel({
  result, pending, labels, disabled, onLabelsChange, onRefresh,
}: {
  result: IssueDraftReadiness | undefined;
  pending: boolean;
  labels: string;
  disabled: boolean;
  onLabelsChange(value: string): void;
  onRefresh(): void;
}) {
  const display = issueReadinessDisplay(result, pending);
  return (
    <section className="work-section issue-draft-readiness" data-testid="issue-draft-readiness">
      <h3>{t("work.readiness")}</h3>
      <p className="muted">{t("work.readinessHint")}</p>
      <label className="work-form">
        {t("work.expectedLabels")}
        <input value={labels} onChange={(event) => onLabelsChange(event.target.value)}
          disabled={disabled} maxLength={4096} placeholder={t("work.labelsExample")}
          data-testid="issue-draft-expected-labels" />
      </label>
      <button type="button" disabled={disabled || pending} onClick={onRefresh}
        data-testid="issue-draft-readiness-refresh">{t("work.refreshReadiness")}</button>
      {display.status === "pending" ? <p className="muted" role="status" data-testid="issue-draft-readiness-pending">{t("work.checkingDraft")}</p>
        : display.status === "unavailable" ? <p className="muted">{t("work.noReadiness")}</p>
        : display.status === "cannot_assess" ? (
          <div className="issue-draft-warning" role="status" data-testid="issue-draft-readiness-blocked" data-reason={display.reason}>
            <strong>{kernelTextOf(`readinessBlock.${display.reason}`, display.summary)}</strong>
            <p>{kernelTextOf(`readinessBlockNext.${display.reason}`, display.nextSummary)}</p>
          </div>
        ) : (
          <div data-testid="issue-draft-readiness-assessed" data-readiness={display.assessment.readiness}>
            <strong>{kernelTextOf(`readiness.${display.assessment.readiness}`, display.assessment.summary)}</strong>
            <p data-testid="issue-draft-readiness-risk">{t("work.expectedRisk", { risk: kernelTextOf(`policyRisk.${display.assessment.riskClass}`, display.assessment.riskSummary) })}</p>
            <p className="muted">{readinessModesText(display.assessment)}</p>
            {display.assessment.missingSections.length > 0 && (
              <div data-testid="issue-draft-readiness-missing">
                <h4>{t("work.missingSections")}</h4>
                <ul>{display.assessment.missingSections.map((section) => <li key={section}>{section}</li>)}</ul>
              </div>
            )}
            {display.assessment.errors.length > 0 && (
              <ul className="issue-draft-warning" data-testid="issue-draft-readiness-errors">
                {display.assessment.errors.map((error, index) => <li key={index}>{validationErrorText(error)}</li>)}
              </ul>
            )}
            <ul data-testid="issue-draft-readiness-reasons">
              {display.assessment.reasons.map((reason, index) => <li key={index}>{readinessReasonText(reason)}</li>)}
            </ul>
            <h4>{t("work.expectedGates")}</h4>
            <p className="muted">{t("work.gatesHint")}</p>
            <table data-testid="issue-draft-readiness-gates">
              <thead><tr><th>{t("work.gate")}</th><th>{t("work.expectedHandling")}</th></tr></thead>
              <tbody>{display.assessment.expectedGates.map((each, index) => {
                const { gate, action } = expectedGateText(each);
                return <tr key={index}><td>{gate}</td><td>{action}</td></tr>;
              })}</tbody>
            </table>
          </div>
        )}
    </section>
  );
}
