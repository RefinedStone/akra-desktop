import { useEffect, useState } from "react";
import { t } from "../../shared/i18n";
import { samePath } from "../git/gitGraph";
import { useDesktopStore } from "../session/desktopStore";
import type { GatewayRequest } from "../work/notionHub";
import { readWorkspaceInventory, workspaceRecoveryReason, type WorkspaceInventoryPage } from "../session/workspaceInventory";

const STATE_LABEL = { preparing: t("views.spacePreparingState"), prepared: t("common.ready"), preserved: t("views.spacePreserved") } as const;

export function WorkspaceRecovery({ cwd, request, onOpenThread }: { readonly cwd: string; readonly request: GatewayRequest; onOpenThread(threadId: string): void }) {
  const folders = useDesktopStore(state => state.folders);
  const connection = useDesktopStore(state => state.connection);
  const [opened, setOpened] = useState(false);
  const [revision, setRevision] = useState(0);
  const [after, setAfter] = useState<string | null>(null);
  const [page, setPage] = useState<WorkspaceInventoryPage | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    setPage(null);
    setError(null);
    if (!opened) return;
    let current = true;
    void readWorkspaceInventory(request, { cwd, after }).then(
      result => { if (current) setPage(result); },
      failure => { if (current) setError(failure instanceof Error ? failure.message : t("views.spacesFailed")); },
    );
    return () => { current = false; };
  }, [cwd, request, opened, after, revision, connection]);
  return <section className="workspace-recovery" data-testid="workspace-recovery">
    <button type="button" className="button" aria-expanded={opened} onClick={() => setOpened(value => !value)}>{t("views.spaces")}</button>
    {opened && <>
      <p className="muted">{t("views.spacesHint")}</p>
      <button type="button" className="button" onClick={() => { setAfter(null); setRevision(value => value + 1); }}>{t("views.spacesRefresh")}</button>
      {error && <p role="alert">{error}</p>}
      {!error && !page && <p role="status">{t("views.spacesChecking")}</p>}
      {page && <>
        {page.items.length === 0 && <p role="status">{t("views.spacesEmpty")}</p>}
        {page.items.map(item => ({ ...item, threads: folders.find(folder => samePath(folder.cwd, item.record.workspaceDir))?.threads ?? [] })).map(item => <article key={item.record.requestId} className="recovery-entry" data-testid="workspace-recovery-entry">
          <strong style={{ overflowWrap: "anywhere" }}>{item.threads[0]?.title ?? item.record.branch}</strong>
          <span className="muted" style={{ overflowWrap: "anywhere" }}>{item.record.workspaceDir}</span>
          <span className="muted" title={item.currentHead ?? undefined}>{t("views.spaceLine", { state: STATE_LABEL[item.record.state], commit: item.currentHead ? t("views.spaceCommit", { commit: item.currentHead.slice(0, 7) }) : t("views.spaceCommitUnknown") })}</span>
          {item.record.reason && <p>{workspaceRecoveryReason(item.record.reason)}</p>}
          <ul>{item.reasons.map(reason => <li key={reason}>{workspaceRecoveryReason(reason)}</li>)}</ul>
          {item.threads[0] && <button type="button" className="button" onClick={() => onOpenThread(item.threads[0]!.id)}>{t("common.openConversation")}</button>}
        </article>)}
        {page.nextAfter && <button type="button" className="button" onClick={() => setAfter(page.nextAfter)}>{t("views.spacesNext")}</button>}
      </>}
    </>}
  </section>;
}
