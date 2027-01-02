import { t } from "../../shared/i18n";
import { nodeName, type StorageNode, type StorageRatio } from "./storageTypes";
export function bytes(value: string): bigint {
  if (!/^(0|[1-9][0-9]*)$/.test(value)) throw new Error(t("storage.sizeFormat"));
  return BigInt(value);
}
export function formatBytes(value: string | null): string {
  if (value === null) return t("common.unknown");
  const amount = bytes(value);
  const units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
  let divisor = 1n, index = 0;
  while (amount >= divisor * 1024n && index < units.length - 1) { divisor *= 1024n; index++; }
  if (!index) return `${amount} B`;
  const tenths = (amount * 10n + divisor / 2n) / divisor;
  return `${tenths / 10n}.${tenths % 10n} ${units[index]}`;
}
function ratioTenths(ratio: StorageRatio): bigint | null {
  if (ratio.numerator_bytes === null || ratio.denominator_bytes === null) return null;
  const denominator = bytes(ratio.denominator_bytes);
  return denominator === 0n ? null : (bytes(ratio.numerator_bytes) * 1000n + denominator / 2n) / denominator;
}
export function formatRatio(ratio: StorageRatio): string {
  const tenths = ratioTenths(ratio);
  if (tenths === null) return ratio.reason === "root" ? t("storage.topFolder") : ratio.reason === "zero_denominator" ? t("storage.parentZero") : t("storage.ratioUnknown");
  return `${tenths / 10n}.${tenths % 10n}%${ratio.provisional ? ` · ${t("storage.provisional")}` : ""}`;
}
export function ratioWidth(ratio: StorageRatio): number | null {
  const tenths = ratioTenths(ratio);
  return tenths === null ? null : Number(tenths > 1000n ? 1000n : tenths) / 10;
}
export interface TreemapTile { id: string | null; name: string; amount: string; x: number; y: number; width: number; height: number; }
/** 화면 좌표 직전에만 비율을 제한된 실수로 바꾼다. 페이지의 합으로 분모를 바꾸지 않는다. */
export function treemapTiles(parent: StorageNode, children: readonly StorageNode[]): TreemapTile[] {
  const total = bytes(parent.known_allocated_bytes);
  if (total === 0n || parent.state === "pending") return [];
  const weighted = children.map(node => ({ id: node.id as string | null, name: nodeName(node), amount: bytes(node.known_allocated_bytes) })).filter(node => node.amount > 0n);
  const shown = weighted.reduce((sum, node) => sum + node.amount, 0n);
  if (shown > total) throw new Error(t("storage.childMismatch"));
  if (shown < total) weighted.push({ id: null, name: t("storage.remainder"), amount: total - shown });
  const output: TreemapTile[] = [];
  function layout(nodes: typeof weighted, x: number, y: number, width: number, height: number) {
    if (!nodes.length) return;
    if (nodes.length === 1) { const node = nodes[0]!; output.push({ id: node.id, name: node.name, amount: node.amount.toString(), x, y, width, height }); return; }
    const sum = nodes.reduce((value, node) => value + node.amount, 0n);
    let first = nodes[0]!.amount, split = 1;
    while (split < nodes.length - 1 && first * 2n < sum) first += nodes[split++]!.amount;
    const share = Number(first * 1_000_000n / sum) / 1_000_000;
    if (width >= height) {
      layout(nodes.slice(0, split), x, y, width * share, height);
      layout(nodes.slice(split), x + width * share, y, width * (1 - share), height);
    } else {
      layout(nodes.slice(0, split), x, y, width, height * share);
      layout(nodes.slice(split), x, y + height * share, width, height * (1 - share));
    }
  }
  layout(weighted, 0, 0, 100, 100);
  return output;
}
