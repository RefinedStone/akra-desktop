// 비울지 볼 폴더의 모음이다 (plan 64 시안 A). 지워도 된다는 뜻이 아니다. 누르면 폴더 하나가 열린다.
import { useState } from "react";
import { t } from "../../shared/i18n";
import { formatBytes } from "./storageNumbers";
import { shortPaths } from "./storagePaths";
import { branchOf, concerns } from "./StorageProtection";
import type { StorageCleanup, StorageCleanupItem, StorageNode } from "./storageTypes";

const FIRST = 8;
const GUESS: Readonly<Record<string, string>> = { candidate_target: t("storage.guessCargo"), candidate_node_modules: t("storage.guessNpm"), candidate_library: t("storage.guessUnity") };
export const guessOf = ({ classification }: StorageNode): string | null => GUESS[classification[0]?.kind ?? ""] ?? null;

function Group({ title, total, items, count, least, about, onOpen }: {
  title: string; total: string; items: StorageCleanupItem[]; count: number; least: number; about(item: StorageCleanupItem): string; onOpen(node: StorageNode): void;
}) {
  const [all, setAll] = useState(false);
  const names = shortPaths(items.map(({ path }) => path), least), shown = all ? items : items.slice(0, FIRST);
  return <section aria-label={title}>
    <h3>{title} <span>{total}</span></h3>
    <ul>{shown.map((item, index) => {
      const checks = item.repository ? concerns(item.node, item.repository).mine : [];
      return <li key={item.node.id}><button type="button" className="storage-item" title={item.path} onClick={() => onOpen(item.node)} data-node-id={item.node.id}>
        <span className="storage-line"><strong className="storage-grow storage-ellipsis">{names[index]}</strong><span className="storage-size">{formatBytes(item.node.known_allocated_bytes)}</span></span>
        <span className="storage-about"><span className="storage-ellipsis">{about(item)}</span>
          {checks.length > 0 && <span className="storage-warn storage-ellipsis">{checks.length > 1 ? t("storage.andMore", { first: checks[0]!, number: checks.length - 1 }) : checks[0]}</span>}</span>
      </button></li>;
    })}</ul>
    {!all && items.length > FIRST && <button type="button" className="storage-more" onClick={() => setAll(true)}>{t("storage.showAll", { count: items.length })}</button>}
    {all && count > items.length && <p className="storage-note muted">{t("storage.onlyLargest", { number: items.length, total: count })}</p>}
  </section>;
}

export function StorageCleanupList({ cleanup: { rebuildable, worktrees, large }, onOpen }: { cleanup: StorageCleanup; onOpen(node: StorageNode): void }) {
  const size = ({ total_bytes, provisional }: StorageCleanup["large"]) => provisional ? t("storage.atLeast", { size: formatBytes(total_bytes) }) : formatBytes(total_bytes);
  return <>
    {rebuildable.total_count === 0 ? <p className="storage-note muted">{t("storage.noRebuildable")}</p>
      : <Group title={t("storage.rebuildable")} total={t("storage.groupTotal", { count: rebuildable.total_count, size: size(rebuildable) })} items={rebuildable.items} count={rebuildable.total_count}
        least={2} about={({ node }) => guessOf(node) ?? ""} onOpen={onOpen} />}
    {worktrees.total_count > 0 && <Group title={t("storage.worktrees")} total={t("storage.worktreeTotal", { count: worktrees.total_count, size: size(worktrees) })} items={worktrees.items} count={worktrees.total_count}
      least={1} about={({ repository }) => repository && branchOf(repository) || ""} onOpen={onOpen} />}
    {large.total_count > 0 && <Group title={t("storage.otherLarge")} total={t("storage.groupCountOnly", { count: large.total_count })} items={large.items} count={large.total_count}
      least={1} about={({ path }) => path} onOpen={onOpen} />}
  </>;
}
