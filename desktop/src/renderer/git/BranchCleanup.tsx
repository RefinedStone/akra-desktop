// 이 PC 에 남은 합쳐진 브랜치를 골라서 지우는 창이다. 지워도 되는지는 main 이 정한다 (`gitBranchCleanup.ts`).
import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import type { MergedBranchesResult } from "../../shared/bridge";
import { t } from "../../shared/i18n";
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
    setFailure(null);
    window.akra.gitDeleteBranches(cwd, branches.filter(({ name }) => chosen.has(name))).then((result) => {
      onDeleted();
      if (!result.ok) return setFailure(result.message);
      toast([t("git.deletedBranches", { count: result.deleted }), result.kept && t("git.keptBranches", { count: result.kept })].filter(Boolean).join(" "));
      close();
    }, (error: unknown) => setFailure(text(error))).finally(() => setDeleting(false));
  };
  // 패널 안에 그리면 패널의 단추 모양이 이 창의 단추를 덮는다.
  return createPortal(
    <Overlay close={close}>
      <div className="dialog branch-cleanup" role="dialog" aria-modal="true" aria-label={t("git.cleanupTitle")} onClick={(event) => event.stopPropagation()} data-testid="branch-cleanup">
        <header>
          <strong>{t("git.cleanupTitle")}</strong>
          <button type="button" className="icon-button" title={t("common.close")} onClick={close}><Icon name="close" /></button>
        </header>
        {failure !== null && <p className="error" role="alert">{failure}</p>}
        {failure === null && !found && <p className="muted" role="status">{t("git.cleanupReading")}</p>}
        {found && branches.length === 0 && <p className="muted">{t("git.cleanupNone")}</p>}
        {branches.length > 0 && <>
          <p className="muted">{found!.base ? t("git.cleanupHintBase", { base: found!.base }) : t("git.cleanupHintPr")}</p>
          <ul>
            {branches.map(({ name, committedAt, number }) => (
              <li key={name}>
                <label>
                  <input type="checkbox" checked={chosen.has(name)} disabled={deleting} onChange={() => toggle(name)} />
                  <span className="branch-cleanup-name" title={name}>{name}</span>
                  <span className="muted">{number !== null ? `PR #${number}` : t("git.inBranch", { branch: found!.base! })}</span>
                  <span className="branch-cleanup-age muted">{relativeAge(committedAt, Date.now())}</span>
                </label>
              </li>
            ))}
          </ul>
        </>}
        {!!found?.different && <p className="muted">{t("git.cleanupSkipped", { count: found.different })}</p>}
        {branches.length > 0 && <footer>
          <button type="button" className="button" disabled={deleting} onClick={() => setChosen(new Set(all ? [] : branches.map(({ name }) => name)))}>{all ? t("git.selectNone") : t("git.selectAll")}</button>
          <button type="button" className="button primary" disabled={deleting || chosen.size === 0} onClick={remove}>{deleting ? t("git.deleting") : t("git.deleteCount", { count: chosen.size })}</button>
        </footer>}
      </div>
    </Overlay>,
    document.body,
  );
}
