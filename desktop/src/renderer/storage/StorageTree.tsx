import { useEffect, useMemo, useRef, type KeyboardEvent } from "react";
import { t } from "../../shared/i18n";
import type { StorageExplorer } from "./useStorageExplorer";
import type { StorageNode } from "./storageTypes";
import { completenessLabels, nodeName } from "./storageTypes";
import { formatBytes, formatRatio, ratioWidth } from "./storageNumbers";
import { storageTreeRows, storageTreeTabStop } from "./storageNavigation";
import { reasonGroups } from "./storageReasons";

export function StorageTree({ model, focusRequest }: { model: StorageExplorer; focusRequest: number }) {
  const elements = useRef(new Map<string, HTMLDivElement>());
  const appliedFocusRequest = useRef(0);
  const rows = useMemo(() => storageTreeRows(model.snapshot?.root_node_id, model.nodes, model.pages, model.expanded, model.revealedPath),
    [model.nodes, model.pages, model.expanded, model.snapshot, model.revealedPath]);
  const tabStop = storageTreeTabStop(rows, model.nodes, model.selectedId);
  const focus = (id: string) => { model.select(id); elements.current.get(id)?.focus(); };
  useEffect(() => {
    if (!focusRequest || appliedFocusRequest.current === focusRequest || !model.selectedId) return;
    const element = elements.current.get(model.selectedId);
    if (element) { appliedFocusRequest.current = focusRequest; element.focus(); }
  }, [focusRequest, model.selectedId, rows]);
  const keyDown = (event: KeyboardEvent, node: StorageNode, index: number) => {
    if (!["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    if (event.key === "ArrowDown" && rows[index + 1]) focus(rows[index + 1]!.node.id);
    if (event.key === "ArrowUp" && rows[index - 1]) focus(rows[index - 1]!.node.id);
    if (event.key === "Home" && rows[0]) focus(rows[0].node.id);
    if (event.key === "End" && rows.at(-1)) focus(rows.at(-1)!.node.id);
    if (event.key === "ArrowLeft") {
      if (node.kind === "directory" && model.expanded.has(node.id)) model.toggle(node.id);
      else if (node.parent_id && elements.current.has(node.parent_id)) focus(node.parent_id);
    }
    if (event.key === "ArrowRight" && node.kind === "directory") {
      if (!model.expanded.has(node.id)) model.toggle(node.id);
      else if (rows[index + 1]?.depth === rows[index]!.depth + 1) focus(rows[index + 1]!.node.id);
    }
  };
  return <><div className="storage-tree" role="treegrid" aria-label={t("storage.folderTree")} aria-colcount={3}>
    <div role="row" className="storage-tree-header"><span role="columnheader">{t("storage.name")}</span><span role="columnheader">{t("storage.size")}</span><span role="columnheader">{t("storage.versusParent")}</span></div>
    {rows.map(({ node, depth, detailOnly }, index) => {
      const width = ratioWidth(node.ratio), canExpand = node.kind === "directory", groups = reasonGroups(node.protection);
      return <div key={node.id} role="row" aria-level={depth} aria-selected={model.selectedId === node.id}
        aria-expanded={canExpand ? model.expanded.has(node.id) : undefined}
        tabIndex={tabStop === node.id ? 0 : -1} data-node-id={node.id}
        className={model.selectedId === node.id ? "storage-tree-row selected" : "storage-tree-row"}
        ref={element => { if (element) elements.current.set(node.id, element); else elements.current.delete(node.id); }}
        onFocus={() => { if (model.selectedId !== node.id) model.select(node.id); }}
        onClick={() => focus(node.id)} onKeyDown={event => keyDown(event, node, index)}>
        <span role="gridcell" style={{ paddingInlineStart: `${(depth - 1) * 12}px` }}>
          {canExpand && <button type="button" tabIndex={-1} aria-label={`${node.name} ${model.expanded.has(node.id) ? t("common.collapse") : t("storage.expand")}`} onClick={event => { event.stopPropagation(); model.toggle(node.id); }}>{model.expanded.has(node.id) ? "▾" : "▸"}</button>}
          <span title={nodeName(node)}>{nodeName(node)}{detailOnly ? ` · ${t("storage.selectedFile")}` : ""}</span>
          {node.state !== "complete" && <small className="muted">{completenessLabels[node.state]}</small>}
          {groups[0] && groups[0].kind !== "fact" && <small className={groups[0].kind === "check" ? "warning" : "muted"}>
            {groups[0].kind === "check" ? t("storage.toCheck") : t("storage.notChecked")} {groups[0].reasons.length}</small>}
        </span>
        <span role="gridcell" title={t("storage.sizesInBytes", { allocated: node.known_allocated_bytes, logical: node.logical_bytes })}>{formatBytes(node.allocated_bytes ?? node.known_allocated_bytes)}{node.allocated_bytes === null ? ` ${t("storage.plusUnknown")}` : ""}</span>
        <span role="gridcell" className="storage-ratio">{width !== null && <span className="storage-ratio-bar" style={{ width: `${width}%` }} aria-hidden="true" />}<span>{formatRatio(node.ratio)}</span></span>
      </div>;
    })}
  </div>
    {rows.some(row => row.detailOnly) && <p className="muted">{t("storage.detailRowHint")}</p>}
    {[...model.expanded].map(id => {
      const page = model.pages.get(id), parent = model.nodes.get(id);
      return page?.next_cursor && parent ? <button type="button" className="ghost" key={id} onClick={() => void model.loadChildren(id, page.next_cursor)}>{t("storage.moreOf", { name: parent.name })}</button> : null;
    })}
  </>;
}
