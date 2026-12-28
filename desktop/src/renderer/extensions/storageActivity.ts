// 패널이 닫혀 있어도 저장 공간 분석의 끝을 안다. 큰 디스크의 분석은 수십 분이 걸린다.
import { useEffect, useRef } from "react";

import { type ExtensionJob, scanJobs, STORAGE_EXTENSION } from "../storage/storageTypes";
import type { RepositoryExtensions } from "./repositoryExtensions";

/** 분석하는 동안 변경 알림은 1초에 몇 번씩 온다. 조용해진 뒤에 한 번 읽는다. */
const QUIET_MS = 1000;
/** 다음 분석이 바로 이어지면 수십 분 동안 조용해지지 않는다. 그래도 앞 분석의 끝은 이 안에 읽는다. */
const LONGEST_MS = 5000;

/** 처음 읽은 상태는 이 창이 열리기 전의 일이므로 알리지 않는다. */
export function useStorageEnded(extensions: RepositoryExtensions, onEnded: (job: ExtensionJob) => void): void {
  const seen = useRef<{ kernel: string | null; ended: ReadonlySet<string> } | null>(null);
  const readAt = useRef(0);
  const notify = useRef(onEnded);
  notify.current = onEnded;
  const { kernel, invoke, epoch } = extensions;
  // 정리에 실패한 분석은 확장을 오류로 만든다. 켜진 확장만 보면 바로 그 실패를 놓친다.
  const listed = extensions.items.some(({ id }) => id === STORAGE_EXTENSION);
  useEffect(() => {
    if (!listed) return;
    let active = true;
    const first = seen.current?.kernel !== kernel;
    const timer = setTimeout(() => {
      invoke<{ jobs: ExtensionJob[] }>(STORAGE_EXTENSION, "jobs").then(({ jobs }) => {
        if (!active) return;
        readAt.current = Date.now();
        // 다른 창이 바로 새 분석을 시작했을 수 있다. 가장 새 작업만 보면 앞 분석의 끝을 놓친다.
        const ended = scanJobs(jobs).filter(({ state }) => state === "completed" || state === "failed");
        const known = first ? null : seen.current?.ended;
        seen.current = { kernel, ended: new Set(ended.map(({ id }) => id)) };
        if (known) for (const job of ended.reverse()) if (!known.has(job.id)) notify.current(job);
      }).catch(() => undefined);
    }, first ? 0 : Math.max(0, Math.min(QUIET_MS, readAt.current + LONGEST_MS - Date.now())));
    return () => { active = false; clearTimeout(timer); };
  }, [listed, invoke, kernel, epoch]);
}
