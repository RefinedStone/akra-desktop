import { locale, t } from "../../shared/i18n";
import { decisionText } from "./kernelText";
import type { IssueDecisionRequestState } from "./protocol";

export interface IssueDecisionDeadlineDisplay {
  readonly dueAt: string;
  readonly asOf: string | null;
  readonly remaining: string;
  readonly afterDeadline: string;
}

/** 서버 조회 시각으로만 표시한다. 클라이언트 시계나 타이머는 결정을 진행하지 않는다. */
export function issueDecisionDeadline(request: IssueDecisionRequestState, asOfUnixMs?: number | null): IssueDecisionDeadlineDisplay | null {
  if (!request.due_at) return null;
  const due = Date.parse(request.due_at);
  if (!Number.isFinite(due)) return null;
  const asOf = typeof asOfUnixMs === "number" && Number.isSafeInteger(asOfUnixMs)
    && asOfUnixMs >= 0 && asOfUnixMs <= 8_640_000_000_000_000 ? asOfUnixMs : null;
  const recommended = request.options.find((option) => option.id === request.recommended);
  const afterDeadline = request.on_timeout === "default" && recommended
    ? t("kernel.deadlineDefault", { choice: decisionText(recommended.label, recommended.label_code) })
    : request.on_timeout === "wait"
      ? t("kernel.deadlineWaits")
      : request.on_timeout === "arbiter"
        ? request.arbiter_wait
          ? t("kernel.deadlinePerson")
          : t("kernel.deadlineArbiter")
        : t("kernel.deadlineUnknown");
  return {
    dueAt: new Date(due).toISOString(),
    asOf: asOf === null ? null : new Date(asOf).toISOString(),
    remaining: asOf === null ? t("kernel.readTimeUnknown") : remainingTime(due - asOf),
    afterDeadline,
  };
}

function remainingTime(milliseconds: number): string {
  if (milliseconds <= 0) return t("kernel.overdue");
  if (milliseconds < 60_000) return t("kernel.underMinute");
  const minutes = Math.ceil(milliseconds / 60_000);
  const days = Math.floor(minutes / (24 * 60));
  const hours = Math.floor((minutes % (24 * 60)) / 60);
  const remainder = minutes % 60;
  const time = [days && t("common.ageDays", { days }), hours && t("common.ageHours", { hours }), remainder && t("common.ageMinutes", { minutes: remainder })].filter(Boolean).join(" ");
  return t("kernel.timeLeft", { time });
}

export function issueDeadlineDateLabel(iso: string): string {
  return new Date(iso).toLocaleString(locale(), { dateStyle: "medium", timeStyle: "short" });
}
