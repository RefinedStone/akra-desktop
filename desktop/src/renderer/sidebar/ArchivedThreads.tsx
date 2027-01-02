// 사이드바 맨 아래의 "보관한 스레드" 이다. 펼칠 때 읽는다. 보관 알림을 닫은 뒤에도 여기서 되돌리고, 여기서만 지운다.
import { useEffect, useRef, useState } from "react";

import { t } from "../../shared/i18n";
import { askConfirm } from "../design/askConfirm";
import { Icon } from "../design/icons";
import { toast, useUiStore } from "../session/uiStore";
import type { ThreadActions } from "./ThreadMenu";
import { useFolderParents } from "./resumeThreads";
import { allThreads, type ListedThread, placeName, relativeAge } from "./threadStatus";

function failure(cause: unknown): string {
  return cause instanceof Error ? cause.message : String(cause);
}

/** `listed` 는 사이드바의 스레드 수이다. 보관하거나 되돌리면 바뀌므로, 그때 첫 쪽부터 다시 읽는다. */
export function ArchivedThreads({ actions, listed, onOpenThread }: { actions: ThreadActions; listed: number; onOpenThread(threadId: string): void }) {
  const [open, setOpen] = useState(false);
  const [threads, setThreads] = useState<readonly ListedThread[] | null>(null);
  const [cursor, setCursor] = useState<string | null>(null);
  const [error, setError] = useState<{ text: string; from: string | null } | null>(null);
  const [busy, setBusy] = useState(false);
  const parents = useFolderParents(threads ?? undefined);
  const reading = useRef(0);

  const read = async (from: string | null) => {
    const current = ++reading.current;
    setBusy(true);
    setError(null);
    try {
      const page = await actions.listArchived(from);
      if (reading.current !== current) return;
      const next = allThreads(page.folders);
      // 서버는 다음 쪽에 같은 스레드를 다시 줄 수 있다.
      setThreads((shown) => from === null || !shown ? next : [...shown, ...next.filter((thread) => shown.every((other) => other.id !== thread.id))]);
      setCursor(page.nextCursor);
    } catch (cause) {
      if (reading.current === current) setError({ text: failure(cause), from });
    } finally {
      if (reading.current === current) setBusy(false);
    }
  };
  const firstPage = useRef(read);
  firstPage.current = read;
  useEffect(() => {
    if (open) void firstPage.current(null);
    return () => { reading.current += 1; };
  }, [open, listed]);

  const restore = async (thread: ListedThread) => {
    const revision = useUiStore.getState().navigationRevision;
    setBusy(true);
    try {
      await actions.unarchive(thread.id);
      setThreads((shown) => shown?.filter((other) => other.id !== thread.id) ?? null);
      // 기다리는 동안 다른 화면으로 옮겼으면 끌고 오지 않는다.
      if (useUiStore.getState().navigationRevision === revision) onOpenThread(thread.id);
      else toast(t("sidebar.unarchived", { title: thread.title }));
    } catch (cause) {
      toast(t("sidebar.unarchiveFailedBecause", { reason: failure(cause) }));
    } finally {
      setBusy(false);
    }
  };

  const remove = async (thread: ListedThread) => {
    if (!await askConfirm(t("sidebar.askDelete", { title: thread.title }), t("sidebar.delete"))) return;
    setBusy(true);
    try {
      await actions.remove(thread.id);
      setThreads((shown) => shown?.filter((other) => other.id !== thread.id) ?? null);
    } catch (cause) {
      toast(t("sidebar.deleteFailedBecause", { reason: failure(cause) }));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="project" data-testid="archived-threads">
      <header className="project-header">
        <button type="button" className="project-name" onClick={() => setOpen(!open)} aria-expanded={open} data-testid="archived-toggle">
          <Icon name={open ? "chevronDown" : "chevronRight"} size={12} />
          <Icon name="stack" size={14} />
          <span>{t("sidebar.archivedThreads")}</span>
        </button>
      </header>
      {open && error && <p className="empty-row error" role="alert">{t("sidebar.archivedReadFailed", { reason: error.text })}{" "}
        <button type="button" className="subtle-button" onClick={() => void read(error.from)}>{t("common.retry")}</button></p>}
      {open && !error && !threads && <p className="empty-row" role="status">{t("common.loading")}</p>}
      {open && threads?.length === 0 && !cursor && <p className="empty-row">{t("sidebar.archivedEmpty")}</p>}
      {open && threads && threads.length > 0 && <ul>
        {threads.map((thread) => (
          <li key={thread.id} className="thread-row archived-row" data-testid="archived-thread">
            <span className="status-mark" aria-hidden="true" />
            <span className="thread-text">
              <span className="thread-title" title={thread.title}>{thread.title}</span>
              <span className="thread-sub" title={thread.cwd}>{placeName(thread.cwd, parents)} · {relativeAge(thread.updatedAt, Date.now())}</span>
            </span>
            <button type="button" className="icon-button" disabled={busy} title={t("sidebar.unarchiveAndOpen")} aria-label={t("sidebar.unarchiveNamed", { title: thread.title })} onClick={() => void restore(thread)}><Icon name="undo" size={14} /></button>
            <button type="button" className="icon-button" disabled={busy} title={t("sidebar.delete")} aria-label={t("sidebar.deleteNamed", { title: thread.title })} onClick={() => void remove(thread)}><Icon name="trash" size={14} /></button>
          </li>
        ))}
      </ul>}
      {open && threads && cursor && !error && <button type="button" className="empty-row subtle-button" disabled={busy} onClick={() => void read(cursor)} data-testid="archived-more">{busy ? t("common.loading") : t("common.showMore")}</button>}
    </section>
  );
}
