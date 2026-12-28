import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { t } from "../../shared/i18n";
import type { StorageNode } from "./storageTypes";
import { formatBytes, treemapTiles } from "./storageNumbers";
export function StorageTreemap({ parent, nodes, selectedId, onSelect }: { parent: StorageNode; nodes: StorageNode[]; selectedId: string | null; onSelect(node: StorageNode): void }) {
  const result = useMemo(() => { try { return { tiles: treemapTiles(parent, nodes), error: "" }; } catch (error) { return { tiles: [], error: error instanceof Error ? error.message : String(error) }; } }, [parent, nodes]);
  const container = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ width: 0, height: 0 });
  const hasTiles = result.tiles.length > 0;
  useLayoutEffect(() => {
    const element = container.current;
    if (!element) return;
    const update = (width: number, height: number) => setSize(old => old.width === width && old.height === height ? old : { width, height });
    update(element.clientWidth, element.clientHeight);
    const observer = new ResizeObserver(entries => {
      const rect = entries[0]?.contentRect;
      if (rect) update(rect.width, rect.height);
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, [hasTiles]);
  if (result.error) return <p role="status">{result.error}</p>;
  if (!hasTiles) return <p className="muted">{t("storage.treemapEmpty")}</p>;
  return <section aria-label={t("storage.treemapTitle")}>
    <p className="muted">{t("storage.treemapHint", { name: parent.name, size: formatBytes(parent.known_allocated_bytes), provisional: parent.state !== "complete" ? ` · ${t("storage.treemapProvisional")}` : "" })}</p>
    <div className="storage-treemap" ref={container}>
      {result.tiles.map(tile => {
        const node = nodes.find(item => item.id === tile.id);
        const style = { left: `${tile.x}%`, top: `${tile.y}%`, width: `${tile.width}%`, height: `${tile.height}%` };
        const visible = tile.width * size.width / 100 >= 1 && tile.height * size.height / 100 >= 1;
        if (!visible) return <div key={tile.id ?? "remainder"} style={style} className="storage-treemap-tiny" aria-hidden="true" />;
        return node ? <button type="button" key={tile.id} style={style} className={selectedId === tile.id ? "selected" : ""} aria-label={t("storage.tileLabel", { name: tile.name, size: formatBytes(tile.amount) })} title={`${tile.name} · ${formatBytes(tile.amount)}`} onClick={() => onSelect(node)}>{tile.name}<small>{formatBytes(tile.amount)}</small></button>
          : <div key="remainder" style={style} title={t("storage.remainderSize", { size: formatBytes(tile.amount) })}>{t("storage.remainder")}<small>{formatBytes(tile.amount)}</small></div>;
      })}
    </div>
  </section>;
}
