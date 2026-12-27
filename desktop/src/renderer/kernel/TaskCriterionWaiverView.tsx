import { useEffect, useState } from "react";
import { setDraft, useUiStore } from "../session/uiStore";
import type { PlanningEvidenceFreshness } from "./kernelConnection";
import type { PlanningCriterionEvidenceState, PlanningState, TaskEvidenceTaskState } from "./protocol";
import { verificationTarget, verificationTargetKey } from "./taskVerificationActions";
import { waiverBlockReason, waiverReasonValid, type TaskCriterionWaiverActions } from "./taskCriterionWaiver";

export function TaskCriterionWaiverView({ task, entry, snapshot, freshness, waiverRequests, onWaiveCriterion }: {
  task: TaskEvidenceTaskState;
  entry: PlanningCriterionEvidenceState;
  snapshot: NonNullable<PlanningState["task_evidence"]>;
  freshness: PlanningEvidenceFreshness;
} & TaskCriterionWaiverActions) {
  const target = verificationTarget(task, entry.criterion.id);
  const draftKey = "waiver:" + verificationTargetKey(target);
  const reason = useUiStore((state) => state.drafts[draftKey]) ?? "";
  const [notice, setNotice] = useState<string | null>(null);
  const waived = entry.state === "waived" && freshness === "current" && !task.unavailable;
  // 응답을 받지 못한 면제도 끝난 것을 알면 사유의 원문을 남기지 않는다.
  useEffect(() => { if (waived && reason) setDraft(draftKey, ""); }, [waived, reason, draftKey]);
  // 지금 기준이 이미 면제되었으면 더 할 일이 없다. 면제의 기록은 위의 줄에 있다.
  if (!onWaiveCriterion || waived) return null;
  const request = waiverRequests?.[verificationTargetKey(target)];
  const blocked = waiverBlockReason(snapshot, freshness, target);
  const confirming = request?.status === "confirming";
  const unknown = request?.status === "unknown";
  const disabled = blocked !== null || confirming || request?.status === "accepted";
  const tooLong = reason.trim() !== "" && !waiverReasonValid(reason);
  return (
    <details className="task-evidence-record" data-testid="task-criterion-waiver">
      <summary>이 기준 면제하기</summary>
      <p className="muted">확인하지 않고 넘어갑니다. 작업자의 보고와 Akra 의 확인 결과는 그대로 남습니다.</p>
      <label>면제 사유
        <textarea data-testid="task-waiver-reason" value={reason} disabled={disabled || unknown} rows={3}
          onChange={(event) => { setDraft(draftKey, event.target.value); setNotice(null); }} />
      </label>
      <p className={tooLong ? "warning" : "muted"}>{tooLong ? "사유가 너무 깁니다. 최대 4,096바이트입니다." : "저장한 뒤에는 이 화면에서 사유의 원문을 볼 수 없습니다."}</p>
      <button type="button" className="button" data-testid="task-waiver-confirm" disabled={disabled || (!unknown && !waiverReasonValid(reason))}
        title={blocked ?? undefined} onClick={() => {
          setNotice(null);
          void onWaiveCriterion(target, reason).then((outcome) => {
            if (outcome === "cancelled") setNotice("면제를 취소했습니다. 완료 기준은 바뀌지 않았습니다.");
            if (outcome === "accepted") setDraft(draftKey, "");
          });
        }}>
        {confirming ? "시스템 확인 중…" : unknown ? "같은 면제 요청 확인" : "면제하기…"}
      </button>
      {blocked && <p className="muted">{blocked}</p>}
      {(request || notice) && <p role="status" data-testid="task-waiver-notice"
        className={unknown || request?.status === "rejected" ? "warning" : "muted"}>{notice ?? request?.message}</p>}
    </details>
  );
}
