import { describe, expect, it } from "vitest";
import { appendPage, readStorageFolder, type StorageQuery } from "../src/renderer/storage/storageNavigation";
import { treemapTiles } from "../src/renderer/storage/storageNumbers";
import type { StorageNode, StoragePage, StorageSnapshot } from "../src/renderer/storage/storageTypes";

const snapshot: StorageSnapshot = { schema_version: 1, id: "snapshot", revision: 1, volume_id: "volume", root_node_id: "root",
  state: "complete", started_at: 1, finished_at: 2, files_scanned: 1, directories_scanned: 2, issues: [] };
const node = (id: string, parent_id: string | null, kind: StorageNode["kind"], amount: string): StorageNode => ({
  snapshot_id: snapshot.id, revision: 1, id, parent_id, kind, name: id, allocated_bytes: amount, known_allocated_bytes: amount, logical_bytes: amount,
  ratio: { numerator_bytes: amount, denominator_bytes: parent_id ? "9" : null, reason: parent_id ? null : "root", provisional: false },
  state: "complete", issues: [], protection: [], classification: [],
});
const root = node("root", null, "directory", "9"), folder = node("folder", "root", "directory", "9");
const bucket = node("bucket", "folder", "direct_files", "9"), file = node("file", "folder", "file", "8");
const page = (items: StorageNode[]): StoragePage => ({ snapshot_id: snapshot.id, revision: 1, items, total_count: items.length, next_cursor: null });
const chain = [root, folder, file];
const answers = (ancestors: StorageNode[], children: StoragePage, requests: string[] = []): StorageQuery => async <T,>(action: string) => {
  requests.push(action);
  return (action === "ancestors" ? { snapshot_id: snapshot.id, node_id: ancestors.at(-1)!.id, ancestors } : children) as T;
};

describe("one folder of the storage result", () => {
  it("reads the place and the contents of a folder, and the parts add up", async () => {
    const shown = (await readStorageFolder(answers([root, folder], page([bucket])), snapshot, "folder", () => true))!;
    expect(shown.chain).toEqual([root, folder]);
    expect(treemapTiles(folder, shown.children!.items).map(tile => [tile.id, tile.amount])).toEqual([["bucket", "9"]]);
  });

  it("does not read the contents of a file", async () => {
    const requests: string[] = [];
    expect(await readStorageFolder(answers(chain, page([]), requests), snapshot, "file", () => true)).toEqual({ chain, children: null });
    expect(requests).toEqual(["ancestors"]);
  });

  it("drops a late place before it reads the contents", async () => {
    const requests: string[] = [];
    expect(await readStorageFolder(answers([root, folder], page([bucket]), requests), snapshot, "folder", () => false)).toBeNull();
    expect(requests).toEqual(["ancestors"]);
  });

  it("rejects a broken place or contents of another observation", async () => {
    await expect(readStorageFolder(answers([root, file], page([])), snapshot, "file", () => true)).rejects.toThrow("경로");
    await expect(readStorageFolder(answers([root, folder], { ...page([]), revision: 2 }), snapshot, "folder", () => true)).rejects.toThrow("바뀌었습니다");
    await expect(readStorageFolder(answers([root, folder], page([root])), snapshot, "folder", () => true)).rejects.toThrow("바뀌었습니다");
  });

  it("adds the next page and keeps one row for the same item", () => {
    const next = { ...page([bucket, file]), next_cursor: "c2" };
    expect(appendPage(page([bucket]), next)).toEqual({ ...next, items: [bucket, file] });
  });
});
