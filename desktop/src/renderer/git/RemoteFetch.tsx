// `origin` 의 브랜치는 마지막으로 가져온 때의 모습이다. 그때가 언제인지 말하고, 누르면 새로 가져온다. 기존 폴더에서 시작할 때에는
// 가져온 커밋을 그 폴더의 브랜치에 받기까지 한다.
import { useEffect, useRef, useState } from "react";
import { create } from "zustand";

import { t } from "../../shared/i18n";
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
  const error = !result.ok ? t("git.fetchFailed", { reason: result.message }) : receive ? await receiveFetched(cwd).catch(text) : null;
  useFetches.setState({ [cwd]: { running: false, error, fetched: result.ok } });
}

/** 가져온 커밋을 지금 브랜치에 받는다. 받지 못한 까닭을 준다. 병합 커밋을 만들지 않는다. */
async function receiveFetched(cwd: string): Promise<string | null> {
  const summary = await window.akra.gitBranchSummary(cwd, false, true);
  if (!summary.ok) return summary.message;
  const { branch, headOid, remoteAhead: ahead } = summary;
  if (!summary.remoteBranch || summary.pushesElsewhere) return t("git.fetchedNoCompare");
  if (!ahead) { toast(t("git.upToDate", { branch: branch! })); return null; }
  if (ahead.kind !== "commits" || !branch || !headOid) return t("git.fetchedCheck");
  if (ahead.dropped > 0) return t("git.fetchedDropped", { branch });
  if (summary.hasUnpushedCommits !== false) return t("git.fetchedLocal", { branch });
  if (await turnInWorktree(cwd, [{ path: summary.root ?? cwd }])) return t("git.fetchedTurn");
  const received = await window.akra.gitFastForward(cwd, { branch, headOid, tip: ahead.tip });
  if (!received.ok) return received.message;
  toast(t("git.received", { branch, count: ahead.count }));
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
      <span className="muted">{fetchedAt === "unknown" ? t("git.fetchedUnknown")
        : isJustNow(fetchedAt, now) ? t("git.fetchedNow") : t("git.fetchedAgo", { age: relativeAge(fetchedAt, now) })}</span>
      <button type="button" className="button" disabled={running} onClick={() => void fetchRemote(cwd, receive)}>{running ? t("git.fetching") : receive ? t("git.getLatest") : t("git.fetchNow")}</button>
      {error && <span className="error" role="alert">{error}</span>}
    </div>
  );
}
