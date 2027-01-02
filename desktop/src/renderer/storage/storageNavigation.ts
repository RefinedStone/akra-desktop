import { t } from "../../shared/i18n";
import type { StorageNode, StoragePage, StorageSnapshot } from "./storageTypes";

export type StorageQuery = <T>(action: string, input: unknown) => Promise<T>;
/** 폴더 하나와, 맨 위에서 그 폴더까지의 길이다. 파일에는 `children` 이 없다. */
export interface StorageFolder { chain: StorageNode[]; children: StoragePage | null; }
const matches = (value: { snapshot_id: string; revision: number }, basis: StorageSnapshot) => value.snapshot_id === basis.id && value.revision === basis.revision;

/** 파일의 상세를 폴더의 합계에 섞지 않는다. */
export async function readStorageFolder(call: StorageQuery, basis: StorageSnapshot, nodeId: string, current: () => boolean): Promise<StorageFolder | null> {
  const result = await call<{ snapshot_id: string; node_id: string; ancestors: StorageNode[] }>("ancestors", { snapshot_id: basis.id, node_id: nodeId });
  if (!current()) return null;
  const chain = result.ancestors, node = chain.at(-1);
  if (result.snapshot_id !== basis.id || result.node_id !== nodeId || !node || chain[0]!.id !== basis.root_node_id
    || node.id !== nodeId || new Set(chain.map(each => each.id)).size !== chain.length
    || chain.some((each, index) => !matches(each, basis) || index > 0 && each.parent_id !== chain[index - 1]!.id)) {
    throw new Error(t("storage.pathMismatch"));
  }
  if (node.kind === "file") return { chain, children: null };
  const children = await readStorageChildren(call, basis, node.id, null);
  return current() ? { chain, children } : null;
}

export async function readStorageChildren(call: StorageQuery, basis: StorageSnapshot, nodeId: string, cursor: string | null): Promise<StoragePage> {
  const page = await call<StoragePage>("list_children", { snapshot_id: basis.id, node_id: nodeId, limit: 100, cursor, sort: "allocated_desc" });
  if (!matches(page, basis) || page.items.some(node => !matches(node, basis) || node.parent_id !== nodeId)) throw new Error(t("storage.changedMeanwhile"));
  return page;
}

/** 폴더 안의 파일을 합친 항목이다. 열 폴더나 파일이 아니다. */
export const isTotal = ({ kind }: Pick<StorageNode, "kind">): boolean => kind === "direct_files" || kind === "shared_files";

/** 목록에 다음 쪽을 붙인다. 같은 항목은 한 번만 둔다. */
export function appendPage(shown: StoragePage, next: StoragePage): StoragePage {
  return { ...next, items: [...shown.items, ...next.items.filter(item => !shown.items.some(old => old.id === item.id))] };
}
