// `origin` 의 브랜치는 마지막으로 가져온 때의 모습이다. 그때가 언제인지 말하고, 누르면 새로 가져온다. 기존 폴더에서 시작할 때에는
// 가져온 커밋을 그 폴더의 브랜치에 받기까지 한다.
import { useEffect, useRef, useState } from "react";
import { create } from "zustand";

import { turnInWorktree } from "../session/turnInWorktree";
import { toast } from "../session/uiStore";
import { isJustNow, relativeAge } from "../sidebar/threadStatus";

/** 폴더마다 하나이다. 다른 화면에 갔다가 돌아와도 남는다. */
const useFetches = create<Readonly<Record<string, { readonly running: boolean; readonly error: string | null; /** 가져오기는 끝났다. */ readonly fetched?: boolean } | undefined>>>(() => ({}));
export const isFetching = (cwd: string) => useFetches.getState()[cwd]?.running === true;

async function fetchRemote(cwd: string, receive: boolean): Promise<void> {
  useFetches.setState({ [cwd]: { running: true, error: null } });
  const text = (cause: unknown) => cause instanceof Error ? cause.message : String(cause);
  const result = await window.akra.gitFetch(cwd).catch((cause: unknown) => ({ ok: false as const, message: text(cause) }));
  const error = !result.ok ? `가져오지 못했습니다. ${result.message}` : receive ? await receiveFetched(cwd).catch(text) : null;
  useFetches.setState({ [cwd]: { running: false, error, fetched: result.ok } });
}

/** 가져온 커밋을 지금 브랜치에 받는다. 받지 못한 까닭을 준다. 병합 커밋을 만들지 않는다. */
async function receiveFetched(cwd: string): Promise<string | null> {
  const summary = await window.akra.gitBranchSummary(cwd, false, true);
  if (!summary.ok) return summary.message;
  const { branch, headOid, remoteAhead: ahead } = summary;
  if (!summary.remoteBranch || summary.pushesElsewhere) return "가져오기만 했습니다. 이 브랜치가 최신인지 원격과 비교할 수 없습니다.";
  if (!ahead) { toast(`${branch} 브랜치는 이미 최신입니다.`); return null; }
  if (ahead.kind !== "commits" || !branch || !headOid) return "가져오기만 했습니다. 변경 패널에서 확인하세요.";
  if (ahead.dropped > 0) return `가져오기만 했습니다. ${branch} 에서 버린 커밋이 원격에 남아 있습니다. 변경 패널에서 확인하세요.`;
  if (summary.hasUnpushedCommits !== false) return `가져오기만 했습니다. ${branch} 에 이 PC 에만 있는 커밋이 있습니다. 변경 패널에서 합치세요.`;
  if (await turnInWorktree(cwd, [{ path: summary.root ?? cwd }])) return "가져오기만 했습니다. 이 폴더에서 턴이 돌고 있습니다. 턴이 끝난 뒤에 받으세요.";
  const received = await window.akra.gitFastForward(cwd, { branch, headOid, tip: ahead.tip });
  if (!received.ok) return received.message;
  toast(`${branch} 브랜치에 새 커밋 ${ahead.count}개를 받았습니다.`);
  return null;
}

export function RemoteFetch({ cwd, receive = false, onFetched }: { cwd: string; /** 가져온 뒤에 지금 브랜치에 받는다. */ receive?: boolean; onFetched(): void }) {
  const { running, error, fetched } = useFetches((fetches) => fetches[cwd]) ?? { running: false, error: null };
  /** 읽기 전과 `origin` 이 없는 저장소에서는 null 이다. */
  const [fetchedAt, setFetchedAt] = useState<number | "unknown" | null>(null);
  const ran = useRef(false);
  useEffect(() => {
    if (running) {
      ran.current = true;
      if (fetchedAt !== null) return;
    } else if (ran.current) {
      ran.current = false;
      // 실패한 fetch 는 git 의 기록을 비운다. 이미 보인 때는 그대로 맞다.
      if (!fetched) return;
      onFetched();
    }
    void window.akra.gitFetchedAt(cwd).then(setFetchedAt, () => setFetchedAt(null));
  }, [cwd, running]);

  if (fetchedAt === null) return null;
  const now = Date.now();
  return (
    <div className="remote-fetch" data-testid="remote-fetch">
      <span className="muted">{fetchedAt === "unknown" ? "origin 을 언제 가져왔는지 모릅니다."
        : `origin 의 브랜치는 ${relativeAge(fetchedAt, now)}${isJustNow(fetchedAt, now) ? "" : " 전에"} 가져온 상태입니다.`}</span>
      <button type="button" className="button" disabled={running} onClick={() => void fetchRemote(cwd, receive)}>{running ? "가져오는 중…" : receive ? "최신 커밋 받기" : "지금 가져오기"}</button>
      {error && <span className="error" role="alert">{error}</span>}
    </div>
  );
}
