import { kernelTextOf, locale, t } from "../../shared/i18n";
import { recoveryText, timelineText } from "./kernelText";
import { Icon } from "../design/icons";
import type { ReadyIssueDetail } from "./issueInteractions";

interface IssueExecutionTrackingProps {
  execution: ReadyIssueDetail["execution"];
  feedback: ReadyIssueDetail["feedback"];
  timeline: ReadyIssueDetail["timeline"];
  onOpenUrl(url: string): void;
}

const EXTERNAL_STATE_LABEL = {
  open: t("kernel.externalOpen"),
  closed: t("kernel.externalClosed"),
  unknown: t("kernel.externalUnknown"),
} as const;

const EXECUTION_UNAVAILABLE_LABEL = {
  read_failed: t("kernel.executionUnreadable"),
  work_id_mismatch: t("kernel.executionMismatch"),
} as const;

function timelineTime(value: string): string {
  const time = new Date(value);
  return Number.isNaN(time.valueOf()) ? t("kernel.timeUnknown")
    : new Intl.DateTimeFormat(locale(), { dateStyle: "medium", timeStyle: "short" }).format(time);
}

/** 저장된 서버 표시값을 그린다. 상태·재시도·복구 행동을 횟수나 이벤트에서 추정하지 않는다. 기록은 서버의 순서를 뒤집어 새 것을 위에 둔다. */
export function IssueExecutionTracking({ execution, feedback, timeline, onOpenUrl }: IssueExecutionTrackingProps) {
  const current = execution?.status === "ready" ? execution : null;
  const recovery = current && recoveryText(current);
  const integration = feedback?.integration;
  return (
    <section className="issues-execution" aria-label={t("kernel.tracking")} data-testid="issue-execution">
      {current ? (
        <>
          <p className="issues-execution-state" data-testid="issue-execution-state" data-state={current.state}>{kernelTextOf(`issueRun.${current.state}`, current.state_label)}</p>
          <dl className="issues-execution-counts">
            <div>
              <dt>{t("kernel.runAttempts")}</dt>
              <dd data-testid="issue-execution-attempts">
                {current.execution_attempt_limit === null
                  ? t("kernel.attemptsNoLimit", { count: current.execution_attempts })
                  : current.execution_attempts + " / " + current.execution_attempt_limit}
              </dd>
            </div>
            <div><dt>{t("kernel.verifyAttempts")}</dt><dd data-testid="issue-verification-attempts">{t("kernel.times", { count: current.verification_attempts })}</dd></div>
            {feedback && <div><dt>{t("kernel.publishAttempts")}</dt><dd data-testid="issue-publication-attempts">{t("kernel.times", { count: feedback.publication_attempts })}</dd></div>}
          </dl>
          {current.review_pull_request_url && (
            <button type="button" className="issues-file-open issues-execution-link" onClick={() => onOpenUrl(current.review_pull_request_url!)} data-testid="issue-execution-pr">
              <Icon name="popOut" size={14} />{t("kernel.openPr")}
            </button>
          )}
          {current.recovery && (
            <div className="issues-execution-recovery" data-testid="issue-execution-recovery" data-reason={current.recovery.reason}>
              <p data-testid="issue-execution-recovery-summary">{recovery!.summary}</p>
              <p data-testid="issue-execution-next">{recovery!.next}</p>
              {current.recovery.requires_human && <span className="muted">{t("kernel.needsPerson")}</span>}
            </div>
          )}
        </>
      ) : execution?.status === "unavailable" ? (
        <p className="issues-inline-notice error" data-testid="issue-execution-unavailable">{EXECUTION_UNAVAILABLE_LABEL[execution.reason]}</p>
      ) : (
        <p className="issues-section-description" data-testid="issue-execution-empty">{t("kernel.noRuns")}</p>
      )}
      {feedback && (
        <div className="issues-execution-outcome" data-testid="issue-execution-outcome">
          {!current && <p data-testid="issue-publication-attempts">{t("kernel.publishAttemptsCount", { count: feedback.publication_attempts })}</p>}
          {integration && (
            <div className="issues-execution-integration">
              <p data-testid="issue-integration-state">{t("kernel.integrated")}</p>
              {integration.pull_request_url && integration.pull_request_url !== current?.review_pull_request_url && (
                <button type="button" className="issues-file-open issues-execution-link" onClick={() => onOpenUrl(integration.pull_request_url!)} data-testid="issue-integration-pr">
                  <Icon name="popOut" size={14} />{t("kernel.openIntegrationPr")}
                </button>
              )}
            </div>
          )}
          {feedback.external_state && <p data-testid="issue-external-state" data-state={feedback.external_state}>{EXTERNAL_STATE_LABEL[feedback.external_state]}</p>}
          {feedback.reason === "feedback_unconfirmed" && (
            <p className="issues-inline-notice" data-testid="issue-feedback-unconfirmed">{t("kernel.publishUnconfirmed")}</p>
          )}
        </div>
      )}
      <section className="issues-execution-timeline" aria-label={t("kernel.recentRuns")} data-testid="issue-execution-timeline">
        <h4>{t("kernel.recent")}</h4>
        {timeline?.status === "ready" ? (
          <>
            {timeline.entries.length > 0 ? (
              <ol>
                {timeline.entries.toReversed().map((entry) => (
                  <li key={entry.sequence} data-testid="issue-timeline-entry" data-sequence={entry.sequence} data-kind={entry.kind}>
                    <time dateTime={entry.recorded_at} title={entry.recorded_at}>{timelineTime(entry.recorded_at)}</time>
                    <p>{timelineText(entry)}</p>
                  </li>
                ))}
              </ol>
            ) : <p className="issues-section-description">{t("kernel.noRecords")}</p>}
            {timeline.has_older && <p className="issues-section-description" data-testid="issue-timeline-older">{t("kernel.recentLimit")}</p>}
          </>
        ) : timeline?.status === "unavailable" ? (
          <p className="issues-inline-notice error" data-testid="issue-timeline-unavailable">{t("kernel.recentUnreadable")}</p>
        ) : <p className="issues-section-description">{t("kernel.recentUnsupported")}</p>}
      </section>
    </section>
  );
}
