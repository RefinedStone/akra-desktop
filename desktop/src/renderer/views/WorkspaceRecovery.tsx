import { useEffect, useState } from "react";
import { samePath } from "../git/gitGraph";
import { useDesktopStore } from "../session/desktopStore";
import type { GatewayRequest } from "../work/notionHub";
import { readWorkspaceInventory, workspaceRecoveryReason, type WorkspaceInventoryPage } from "../session/workspaceInventory";

const STATE_LABEL = { preparing: "준비 중", prepared: "준비됨", preserved: "보존됨" } as const;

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
      failure => { if (current) setError(failure instanceof Error ? failure.message : "격리 공간 목록을 읽지 못했습니다."); },
    );
    return () => { current = false; };
  }, [cwd, request, opened, after, revision, connection]);
  return <section className="workspace-recovery" data-testid="workspace-recovery">
    <button type="button" className="button" aria-expanded={opened} onClick={() => setOpened(value => !value)}>격리 공간 복구 목록</button>
    {opened && <>
      <p className="muted">저장된 준비 기록입니다. 대화 소유권과 원격 보관 상태가 확인되지 않은 공간은 그대로 보존합니다.</p>
      <button type="button" className="button" onClick={() => { setAfter(null); setRevision(value => value + 1); }}>목록 새로 고침</button>
      {error && <p role="alert">{error}</p>}
      {!error && !page && <p role="status">격리 공간 확인 중…</p>}
      {page && <>
        {page.items.length === 0 && <p role="status">저장된 격리 공간이 없습니다.</p>}
        {page.items.map(item => ({ ...item, threads: folders.find(folder => samePath(folder.cwd, item.record.workspaceDir))?.threads ?? [] })).map(item => <article key={item.record.requestId} className="recovery-entry" data-testid="workspace-recovery-entry">
          <strong style={{ overflowWrap: "anywhere" }}>{item.threads[0]?.title ?? item.record.branch}</strong>
          <span className="muted" style={{ overflowWrap: "anywhere" }}>{item.record.workspaceDir}</span>
          <span className="muted" title={item.currentHead ?? undefined}>{STATE_LABEL[item.record.state]} · {item.currentHead ? `현재 커밋 ${item.currentHead.slice(0, 7)}` : "현재 커밋을 확인할 수 없음"} · 자동으로 지우지 않습니다</span>
          {item.record.reason && <p>{workspaceRecoveryReason(item.record.reason)}</p>}
          <ul>{item.reasons.map(reason => <li key={reason}>{workspaceRecoveryReason(reason)}</li>)}</ul>
          {item.threads[0] && <button type="button" className="button" onClick={() => onOpenThread(item.threads[0]!.id)}>대화 열기</button>}
        </article>)}
        {page.nextAfter && <button type="button" className="button" onClick={() => setAfter(page.nextAfter)}>다음 공간</button>}
      </>}
    </>}
  </section>;
}
