// 워커 상태판의 계산이다 (#2378). 커널의 roster 상태를 화면의 상태 여섯 가지로 줄인다. 순수 함수이다.
import { t } from "../../shared/i18n";
import type { ParallelMergeState, ParallelPrValidationPhase, ParallelPrValidationState } from "../../shared/kernel-protocol/generated";
import type { ParallelAgentState } from "./protocol";

export type WorkerStatus = "waiting" | "running" | "blocked" | "done" | "failed" | "unknown";

export const WORKER_STATUS_LABEL: Record<WorkerStatus, string> = {
  waiting: t("kernel.workerWaiting"),
  running: t("common.runningNow"),
  blocked: t("kernel.workerBlocked"),
  done: t("common.done"),
  failed: t("common.failed"),
  unknown: t("kernel.notConfirmed"),
};

/** 워커의 현재 단계이다. */
export const WORKER_STEP: Record<ParallelAgentState, string> = {
  starting: t("kernel.stepStarting"),
  running: t("kernel.stepRunning"),
  reported_complete: t("kernel.stepReported"),
  ledger_refreshing: t("kernel.stepLedger"),
  commit_ready: t("kernel.stepCommit"),
  merge_queued: t("kernel.stepQueued"),
  pushing: "push",
  pr_pending: t("kernel.stepPr"),
  merge_pending: t("kernel.stepMerge"),
  integrating: t("kernel.stepIntegrate"),
  cleanup_pending: t("kernel.stepCleanup"),
  official_refresh_recovery_needed: t("kernel.needsRecovery"),
  failed: t("common.failed"),
  unknown: t("kernel.stepUnknown"),
};

/** 병합 큐에 있는 항목의 단계이다. */
export const MERGE_STEP: Record<ParallelMergeState, string> = {
  idle: t("kernel.mergeIdle"), queued: t("kernel.workerWaiting"), pushing: t("kernel.mergePushing"), pr_pending: t("kernel.stepPr"), merge_pending: t("kernel.stepMerge"),
  integrating: t("kernel.mergeIntegrating"), cleaning: t("kernel.mergeCleaning"), done: t("common.done"), blocked: t("common.blocked"), failed: t("common.failed"),
};

export const PR_VALIDATION_STATE: Record<ParallelPrValidationState, string> = {
  pending: t("kernel.workerWaiting"), blocking: t("kernel.prBlocking"), remediation: t("kernel.prFixing"), terminal: t("kernel.finished"), blocked: t("common.blocked"), failed: t("common.failed"),
};

export const PR_VALIDATION_PHASE: Record<ParallelPrValidationPhase, string> = {
  registered: t("kernel.registered"), pre_merge_observation: t("kernel.phaseBeforeMerge"), remediation_queued: t("kernel.phaseFixQueued"), remediation_running: t("kernel.prFixing"),
  post_merge_observation: t("kernel.phaseAfterMerge"), settled: t("kernel.phaseSettled"), blocked: t("common.blocked"), failed: t("common.failed"),
};

const STATUS: Record<ParallelAgentState, WorkerStatus> = {
  starting: "waiting",
  running: "running",
  reported_complete: "running",
  ledger_refreshing: "running",
  commit_ready: "running",
  merge_queued: "waiting",
  pushing: "running",
  pr_pending: "waiting",
  merge_pending: "waiting",
  integrating: "running",
  // branch 가 기준 branch 에 통합된 뒤의 상태이다. 이 상태만 완료로 본다.
  cleanup_pending: "done",
  official_refresh_recovery_needed: "blocked",
  failed: "failed",
  unknown: "unknown",
};

/** 표에 없는 상태(더 새로운 커널)는 완료로 보지 않는다. */
export function workerStatus(state: ParallelAgentState): WorkerStatus {
  return STATUS[state] ?? "unknown";
}
