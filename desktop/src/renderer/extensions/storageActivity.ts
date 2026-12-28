// 패널이 닫혀 있어도 저장 공간 분석의 끝을 안다. 큰 디스크의 분석은 수십 분이 걸린다.
import { useEffect, useRef } from "react";

import { type ExtensionJob, scanJobs, STORAGE_EXTENSION } from "../storage/storageTypes";
import type { RepositoryExtensions } from "./repositoryExtensions";

/** 분석하는 동안 변경 알림은 1초에 몇 번씩 온다. 조용해진 뒤에 한 번 읽는다. */
const QUIET_MS = 1000;

/** 처음 읽은 상태는 이 창이 열리기 전의 일이므로 알리지 않는다. */
export function useStorageEnded(extensions: RepositoryExtensions, onEnded: (job: ExtensionJob) => void): void {
  const seen = useRef<{ kernel: string | null; scan: string } | null>(null);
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
        const newest = scanJobs(jobs)[0], scan = newest ? `${newest.id} ${newest.state}` : "";
        const ended = newest?.state === "completed" || newest?.state === "failed";
        const changed = !first && seen.current?.scan !== scan;
        seen.current = { kernel, scan };
        if (newest && ended && changed) notify.current(newest);
      }).catch(() => undefined);
    }, first ? 0 : QUIET_MS);
    return () => { active = false; clearTimeout(timer); };
  }, [listed, invoke, kernel, epoch]);
}
