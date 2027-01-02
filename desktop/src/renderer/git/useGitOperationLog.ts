// 저장소의 작업 기록과 마지막 결과이다. 끝난 작업을 되돌리고, 멈춘 작업을 이어 가거나 중단하고, 끝난 옮기기를 원격에 반영한다.
import { useCallback, useEffect, useRef, useState } from "react";

import { t } from "../../shared/i18n";
import type { GatewayRequest } from "../work/notionHub";
import { fetchOperations, type GitOperationOutcome, type GitOperationRecord, noticeFrom, type OperationNotice, outcomeFrom, undoOperation } from "./gitOperations";
import { protectionError } from "./protection";

const errorText = (error: unknown): string => error instanceof Error ? error.message : String(error);

export type ResolveAction = "continue" | "skip" | "abort";

export interface GitOperationLog {
  records: GitOperationRecord[];
  notice: OperationNotice | null;
  /** 실행한 작업을 고치는 요청이 도는 중이다. */
  working: boolean;
  /** 실행의 결과를 받는다: 알림을 쓰고, 기록을 다시 읽고, 그래프를 다시 읽게 한다. */
  finished(outcome: GitOperationOutcome, undo?: boolean): void;
  undo(opId: string): void;
  resolve(opId: string, action: ResolveAction): void;
  publish(opId: string): void;
  dismiss(): void;
}

/** 폴더가 바뀌면 다시 읽는다. `onChanged` 는 저장소가 바뀌었을 때 부른다. */
export function useGitOperationLog(request: GatewayRequest, cwd: string | null, onChanged: () => void): GitOperationLog {
  const [records, setRecords] = useState<GitOperationRecord[]>([]);
  const [notice, setNotice] = useState<OperationNotice | null>(null);
  const [working, setWorking] = useState(false);
  // 늦게 온 답이 다른 폴더의 화면을 덮지 않게 한다.
  const shownCwd = useRef(cwd);
  shownCwd.current = cwd;

  const reload = useCallback(() => {
    if (!cwd) return;
    // 기록을 읽지 못해도 그래프는 쓸 수 있다. 옛 Gateway 에는 이 메서드가 없다.
    fetchOperations(request, cwd).then((loaded) => shownCwd.current === cwd && setRecords(loaded), () => undefined);
  }, [request, cwd]);

  useEffect(() => {
    setRecords([]);
    setNotice(null);
    reload();
  }, [reload]);

  const finished = useCallback((outcome: GitOperationOutcome, undo = false) => {
    setNotice(noticeFrom(outcome, undo));
    reload();
    if (outcome.status === "done" || outcome.status === "paused" || outcome.status === "failed") onChanged();
  }, [reload, onChanged]);

  /** 요청 하나를 하고, 실패하면 `failure` 로 쓴 글을 알린다. */
  const work = (action: () => Promise<void>, failure: (error: unknown) => string) => {
    setWorking(true);
    action()
      .catch((error: unknown) => { if (shownCwd.current === cwd) setNotice({ text: failure(error), failed: true, record: null }); })
      .finally(() => setWorking(false));
  };
  return {
    records, notice, working, finished,
    dismiss: useCallback(() => setNotice(null), []),
    undo: (opId) => work(async () => {
      const outcome = await undoOperation(request, cwd!, opId);
      if (shownCwd.current === cwd) finished(outcome, true);
    }, (error) => t("git.undoFailed", { reason: errorText(error) })),
    resolve: (opId, action) => work(async () => {
      const outcome = outcomeFrom(await request("akra/git/resolvePick", { cwd, opId, action }));
      if (shownCwd.current === cwd) finished(outcome);
    }, (error) => t(action === "abort" ? "git.abortFailed" : "git.continueFailed", { reason: errorText(error) })),
    publish: (opId) => work(async () => {
      await window.akra.gitOperator(cwd!, "group-publish", opId);
      setNotice({ text: t("git.publishedToo"), failed: false, record: null });
    }, (error) => `${t("git.publishUnknown")} ${protectionError(error)}`),
  };
}
