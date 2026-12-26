// 이 PC 에 남은 합쳐진 브랜치를 골라서 지우는 창이다. 지워도 되는지는 main 이 정한다 (`gitBranchCleanup.ts`).
import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import type { MergedBranchesResult } from "../../shared/bridge";
import { Icon } from "../design/icons";
import { Overlay } from "../design/Overlay";
import { toast } from "../session/uiStore";
import { relativeAge } from "../sidebar/threadStatus";

type Found = Extract<MergedBranchesResult, { ok: true }>;

const text = (error: unknown) => (error instanceof Error ? error.message : String(error));

export function BranchCleanup({ cwd, close, onDeleted }: { cwd: string; close(): void; onDeleted(): void }) {
  const [found, setFound] = useState<Found | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set());
  const [deleting, setDeleting] = useState(false);
  useEffect(() => {
    let current = true;
    window.akra.gitMergedBranches(cwd).then((result) => {
      if (!current) return;
      if (!result.ok) return setFailure(result.message);
      setFound(result);
      // PR 없이 기준 브랜치에 들어간 것은 표시로 남긴 이름일 수 있다. 사람이 고른다.
      setChosen(new Set(result.branches.filter(({ number }) => number !== null).map(({ name }) => name)));
    }, (error: unknown) => { if (current) setFailure(text(error)); });
    return () => { current = false; };
  }, [cwd]);
  const branches = found?.branches ?? [];
  const all = branches.length > 0 && chosen.size === branches.length;
  const toggle = (name: string) => setChosen((before) => {
    const next = new Set(before);
    if (!next.delete(name)) next.add(name);
    return next;
  });
  const remove = () => {
    setDeleting(true);
    window.akra.gitDeleteBranches(cwd, branches.filter(({ name }) => chosen.has(name))).then((result) => {
      if (!result.ok) return setFailure(result.message);
      toast(`브랜치 ${result.deleted}개를 지웠습니다.${result.kept ? ` ${result.kept}개는 그 사이에 바뀌었거나 쓰는 중이어서 남겼습니다.` : ""}`);
      onDeleted();
      close();
    }, (error: unknown) => setFailure(text(error))).finally(() => setDeleting(false));
  };
  // 패널 안에 그리면 패널의 단추 모양이 이 창의 단추를 덮는다.
  return createPortal(
    <Overlay close={close}>
      <div className="dialog branch-cleanup" role="dialog" aria-modal="true" aria-label="합쳐진 브랜치 정리" onClick={(event) => event.stopPropagation()} data-testid="branch-cleanup">
        <header>
          <strong>합쳐진 브랜치 정리</strong>
          <button type="button" className="icon-button" title="닫기" onClick={close}><Icon name="close" /></button>
        </header>
        {failure !== null && <p className="error" role="alert">{failure}</p>}
        {failure === null && !found && <p className="muted" role="status">합쳐진 PR 과 커밋을 확인하는 중… 브랜치가 많으면 10초 넘게 걸립니다.</p>}
        {found && branches.length === 0 && <p className="muted">지워도 되는 브랜치가 없습니다.</p>}
        {branches.length > 0 && <>
          <p className="muted">이 PC 의 브랜치만 지웁니다. 커밋은 모두 합쳐진 PR{found!.base && `이나 ${found!.base} 브랜치`}에 있습니다.</p>
          <ul>
            {branches.map(({ name, committedAt, number }) => (
              <li key={name}>
                <label>
                  <input type="checkbox" checked={chosen.has(name)} disabled={deleting} onChange={() => toggle(name)} />
                  <span className="branch-cleanup-name" title={name}>{name}</span>
                  <span className="muted">{number !== null ? `PR #${number}` : `${found!.base} 에 있음`}</span>
                  <span className="branch-cleanup-age muted">{relativeAge(committedAt, Date.now())}</span>
                </label>
              </li>
            ))}
          </ul>
        </>}
        {!!found?.different && <p className="muted">합쳐진 PR 과 커밋이 다른 브랜치 {found.different}개는 넣지 않았습니다.</p>}
        {branches.length > 0 && <footer>
          <button type="button" className="button" disabled={deleting} onClick={() => setChosen(new Set(all ? [] : branches.map(({ name }) => name)))}>{all ? "모두 빼기" : "모두 고르기"}</button>
          <button type="button" className="button primary" disabled={deleting || chosen.size === 0} onClick={remove}>{deleting ? "지우는 중…" : `${chosen.size}개 지우기`}</button>
        </footer>}
      </div>
    </Overlay>,
    document.body,
  );
}
