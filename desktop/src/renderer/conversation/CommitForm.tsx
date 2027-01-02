// 변경 패널의 커밋 칸이다 (R10). 파일 목록과 push 사이에 있다. 무엇을 커밋하는지 단추가 말한다.
import { useState } from "react";
import { create } from "zustand";

import type { AkraBridge, GitCommitRefusal, GitStatusResult } from "../../shared/bridge";
import { isConflictStatus, stageState } from "../../shared/gitChange";
import { t } from "../../shared/i18n";
import { toast } from "../session/uiStore";
import { noteUnsavedText } from "../session/unsavedEdits";
import { GitFailure } from "./GitFailure";

type Loaded = Extract<GitStatusResult, { ok: true }>;

/** 실패는 그때의 HEAD 의 것이다. 누가 커밋을 끝내면 HEAD 가 바뀌고, 다음 변경에는 그 까닭을 보이지 않는다. */
interface Failure { readonly text: string; readonly headOid: string | null }
interface Draft { readonly message: string; readonly error: Failure | null; readonly running: boolean }
const EMPTY: Draft = { message: "", error: null, running: false };
/** 폴더마다 쓰던 메시지와 하던 일이다. hook 이 도는 동안 패널을 닫았다 열어도 남는다. 앱을 끄면 사라지므로 끄기 전에 묻는다. */
const useDrafts = create<Readonly<Record<string, Draft>>>(() => ({}));
useDrafts.subscribe((all) => noteUnsavedText("commit", Object.values(all).some(({ message }) => message.trim() !== "")));
const change = (cwd: string, next: Partial<Draft>) => useDrafts.setState((all) => ({ [cwd]: { ...EMPTY, ...all[cwd], ...next } }));
/** 커밋하는 동안 스테이지를 바꾸면 hook 뒤에 다른 내용이 들어간다. 그래서 패널의 동작도 함께 막는다. */
export const useCommitRunning = (cwd: string | null): boolean => useDrafts((all) => cwd !== null && all[cwd]?.running === true);

/** 충돌이 남았거나 브랜치가 없으면 터미널에서 먼저 정리해야 한다. */
function canCommitHere({ branch, files }: Loaded): boolean {
  return branch !== null && !files.some((file) => isConflictStatus(file.status));
}

export function CommitForm({ cwd, status, git, busy, onChanged }: {
  cwd: string; /** 목록을 다시 읽는 동안에는 null 이다. */ status: Loaded | null;
  git: Pick<AkraBridge, "gitStageAll" | "gitCommit">; busy: boolean; onChanged(): void;
}) {
  const { message, error, running } = useDrafts((all) => all[cwd]) ?? EMPTY;
  // 다시 읽는 동안에도 칸을 그대로 둔다. 턴이 끝날 때마다 쓰던 자리를 잃으면 안 된다.
  const [shown, setShown] = useState(status);
  if (status && status !== shown) setShown(status);
  if (!shown || shown.files.length === 0 || !canCommitHere(shown)) return null;

  const staged = shown.files.filter((file) => stageState(file).staged).length;
  const open = shown.files.filter((file) => stageState(file).unstaged && !file.directory).length;
  const seen = shown.headOid ?? null;
  const failed = (text: string, headOid: string | null = seen) => change(cwd, { error: { text, headOid } });
  const run = async <T extends { ok: true }>(action: Promise<T | GitCommitRefusal>, done: (result: T) => void) => {
    change(cwd, { running: true, error: null });
    try {
      const result = await action;
      if (result.ok) done(result);
      else failed(result.message, result.headOid);
    } catch (failure) {
      failed(failure instanceof Error ? failure.message : String(failure));
    } finally {
      change(cwd, { running: false });
      onChanged();
    }
  };
  const ready = !busy && status !== null;
  const committable = ready && staged > 0 && message.trim().length > 0;
  const commit = () => committable && void run(git.gitCommit(cwd, message, shown.stagedId ?? ""), ({ shortSha }) => {
    change(cwd, { message: "" });
    toast(t("conversation.committed", { sha: shortSha }));
  });
  return (
    <form className="work-form commit-form" data-testid="commit-form" onSubmit={(event) => { event.preventDefault(); commit(); }}>
      <textarea spellCheck aria-label={t("conversation.commitMessage")} placeholder={t("conversation.commitMessage")} title={t("conversation.commitKey")} value={message} readOnly={busy} data-delivery-action="commit"
        onChange={(event) => change(cwd, { message: event.target.value })}
        onKeyDown={(event) => { if (event.key !== "Enter" || !(event.ctrlKey || event.metaKey) || event.nativeEvent.isComposing) return;
          event.preventDefault(); commit(); }} />
      {error?.headOid === seen && <GitFailure cwd={cwd} action={t("conversation.commit")} text={error.text} />}
      <div className="publish-buttons">
        <button type="submit" className="button primary" disabled={!committable}>{running ? t("conversation.runningAction") : staged > 0 ? t("conversation.commitStaged", { count: staged }) : t("conversation.commit")}</button>
        {(open > 0 || staged > 0) && <button type="button" className="button" disabled={!ready} data-testid="git-stage-all"
          onClick={() => void run<{ ok: true; skipped: string[] }>(git.gitStageAll(cwd, open > 0), ({ skipped }) => { if (skipped.length > 0) toast(t("conversation.notStaged", { folders: skipped.join(", ") })); })}>
          {open > 0 ? t("conversation.stageAll", { count: open }) : t("conversation.unstageAll")}</button>}
      </div>
      {staged === 0 && <p className="muted">{t("conversation.stageFirst")}</p>}
    </form>
  );
}
