// 실행하기 전의 계획 하나이다. 패널에는 계획이 하나만 있다. 저장소는 "실행"을 눌러야 바뀐다. Gateway 는 계획 뒤에 저장소가 바뀌었으면
// 실행하지 않고 새 계획을 준다.
import { useCallback, useRef, useState } from "react";

import type { GatewayRequest } from "../work/notionHub";
import { executePlan, fetchPlan, type GitOperation, type GitOperationPlan, movedAway } from "./gitOperations";
import type { GitOperationLog } from "./useGitOperationLog";

/** 계획을 물은 자리이다. 계획과 그 결과는 누른 단추 옆에 보인다. */
export type PlanPlace = "branch" | "commit" | "picks";

type PlanState =
  | { phase: "idle" }
  | { phase: "planning"; title: string }
  | { phase: "planned"; title: string; plan: GitOperationPlan; stale: boolean; running: boolean }
  | { phase: "failed"; message: string };

export interface GitPlan {
  place: PlanPlace;
  state: PlanState;
  running: boolean;
  /** `title` 은 사람이 누른 일의 이름이다. */
  ask(place: PlanPlace, operation: GitOperation, title: string): void;
  run(): void;
  /** 계획을 닫는다. 실행 중에는 닫지 않는다: 저장소는 이미 바뀌고 있다. */
  cancel(): void;
}

/** `seen` 은 화면이 보인 HEAD 의 자리이다. 계획이 다른 자리의 것이면 `onMoved` 를 부르고 계획을 보이지 않는다. */
export function useGitPlan(request: GatewayRequest, cwd: string | null, seen: { commit: string | null; branch: string | null } | null, log: GitOperationLog, onMoved: () => void, onDone: () => void): GitPlan {
  const [place, setPlace] = useState<PlanPlace>("branch");
  const [state, setState] = useState<PlanState>({ phase: "idle" });
  const latest = useRef(state);
  const show = useCallback((next: PlanState) => { latest.current = next; setState(next); }, []);
  // 계획을 읽는 사이에 다른 작업을 고르면 앞의 답을 버린다.
  const asked = useRef(0);
  const failed = (error: unknown) => show({ phase: "failed", message: error instanceof Error ? error.message : String(error) });

  const ask = (from: PlanPlace, operation: GitOperation, title: string) => {
    if (!cwd || (latest.current.phase === "planned" && latest.current.running)) return;
    const current = ++asked.current;
    log.dismiss();
    setPlace(from);
    show({ phase: "planning", title });
    const at = seen;
    fetchPlan(request, cwd, operation).then(
      (plan) => {
        if (current !== asked.current) return;
        const moved = at && movedAway(at, plan);
        if (moved) { show({ phase: "failed", message: moved }); onMoved(); } else show({ phase: "planned", title, plan, stale: false, running: false });
      },
      (error: unknown) => { if (current === asked.current) failed(error); },
    );
  };
  const run = () => {
    const planned = latest.current;
    if (!cwd || planned.phase !== "planned" || planned.running) return;
    show({ ...planned, stale: false, running: true });
    executePlan(request, cwd, planned.plan).then((outcome) => {
      // 저장소가 계획과 다르다. 고치지 않았다. 새 계획을 보이고 다시 정하게 한다.
      if (outcome.status === "stale") {
        const moved = planned.plan.before && movedAway({ commit: planned.plan.before.commit, branch: planned.plan.branch }, outcome.plan);
        if (!moved) return show({ ...planned, plan: outcome.plan, stale: true, running: false });
        onMoved();
        return show({ phase: "failed", message: moved });
      }
      show({ phase: "idle" });
      log.finished(outcome);
      if (outcome.status === "done" || outcome.status === "paused") onDone();
    }).catch(failed);
  };
  const cancel = useCallback(() => {
    if (latest.current.phase === "idle" || (latest.current.phase === "planned" && latest.current.running)) return;
    asked.current += 1;
    show({ phase: "idle" });
  }, [show]);
  return { place, state, running: state.phase === "planned" && state.running, ask, run, cancel };
}
