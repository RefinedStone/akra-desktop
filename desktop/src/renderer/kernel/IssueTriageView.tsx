import { t } from "../../shared/i18n";
import { triageReasonText } from "./kernelText";
import type { IssueTriageModeState, IssueTriageState } from "./protocol";

export const ISSUE_MODE_LABEL: Record<IssueTriageModeState, string> = {
  off: t("kernel.modeOff"),
  observe: t("kernel.modeObserve"),
  propose: t("kernel.modePropose"),
  gated: t("kernel.modeGated"),
  auto: t("kernel.modeAuto"),
};

const ELIGIBILITY_LABEL = { eligible: t("kernel.eligible"), ineligible: t("kernel.excluded"), unknown: t("common.unknown") } as const;
const READINESS_LABEL = { ready: t("common.ready"), needs_info: t("kernel.needsInfo"), unknown: t("common.unknown") } as const;
const RISK_LABEL = { low: t("kernel.low"), normal: t("common.normal"), high: t("kernel.high") } as const;
const GATE_LABEL = { start: t("kernel.start"), spec: t("kernel.gateSpec"), plan: t("kernel.gatePlan"), delivery: t("kernel.gateDelivery"), merge: t("kernel.gateMerge"), close: t("kernel.gateClose") } as const;
const ACTION_LABEL = { human: t("kernel.humanApproval"), timeout_default: t("kernel.timeoutDefault"), timeout_arbiter: t("kernel.timeoutArbiter"), auto: t("kernel.modeAuto") } as const;

/** 분류의 이름과 이유의 글만 고른다. 판정, 이유, 다음 행동과 관문 순서는 서버의 조회 결과다. */
export function IssueTriageView({ triage }: { triage: IssueTriageState | null | undefined }) {
  if (!triage) return (
    <section className="issues-detail-section" aria-label={t("kernel.triage")}>
      <p className="muted" data-testid="issues-triage-empty">{t("kernel.noTriage")}</p>
    </section>
  );
  return (
    <section className="issues-detail-section" aria-label={t("kernel.triage")} data-testid="issues-triage">
      {triage.stale && <p className="issues-inline-notice warning" role="status" data-testid="issues-triage-stale">{t("kernel.triageOutdated")}</p>}
      <dl className="issues-facts">
        <div><dt>{t("kernel.eligibility")}</dt><dd data-testid="issues-triage-eligibility">{ELIGIBILITY_LABEL[triage.eligibility]}</dd></div>
        <div><dt>{t("kernel.readiness")}</dt><dd data-testid="issues-triage-readiness">{READINESS_LABEL[triage.readiness]}</dd></div>
        <div><dt>{t("kernel.risk")}</dt><dd data-testid="issues-triage-risk">{RISK_LABEL[triage.risk_class]}</dd></div>
        <div><dt>{t("kernel.mode")}</dt><dd data-testid="issues-triage-mode">{ISSUE_MODE_LABEL[triage.effective_mode]}</dd></div>
      </dl>
      <h4>{t("kernel.reasonsNext")}</h4>
      {triage.reasons.length === 0 ? <p className="muted">{t("kernel.noReasons")}</p> : (
        <ol className="issues-reasons">
          {triage.reasons.map((reason, index) => {
            const { summary, next } = triageReasonText(reason);
            return (
              <li key={index} data-testid="issues-triage-reason" data-reason={reason.code}>
                <p data-testid="issues-triage-summary">{summary}</p>
                <p className="issues-next-summary" data-testid="issues-triage-next">{next}</p>
              </li>
            );
          })}
        </ol>
      )}
      <h4>{t("kernel.gates")}</h4>
      {triage.gates.length === 0 ? <p className="muted">{t("kernel.noGates")}</p> : (
        <ul className="issues-gates">
          {triage.gates.map((gate, index) => (
            <li key={index} data-testid="issues-triage-gate" data-gate={gate.gate} data-enabled={gate.enabled}>
              <strong>{GATE_LABEL[gate.gate]}</strong>
              <span>{ACTION_LABEL[gate.action]}</span>
              <span className="issues-gate-state">{gate.enabled ? t("kernel.active") : t("kernel.inactive")}</span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
