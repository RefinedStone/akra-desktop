import { expect, it } from "vitest";
import { cleanupCommand, joinPath, shortPaths } from "../src/renderer/storage/storagePaths";
import type { StorageCleanupItem } from "../src/renderer/storage/storageTypes";

const item = (path: string, kind: string | null, main_checkout: string | null = null) =>
  ({ path, main_checkout, repository: null, node: { name: path.split(/[/\\]/).at(-1), classification: kind ? [{ kind, evidence: "" }] : [] } }) as unknown as StorageCleanupItem;

it("joins the names with the separator of the drive", () => {
  expect(joinPath("C:\\", ["dev", "target"])).toBe("C:\\dev\\target");
  expect(joinPath("/", ["Users", "minji"])).toBe("/Users/minji");
  expect(joinPath("/Volumes/작업", ["a\\b"])).toBe("/Volumes/작업/a\\b");
  expect(joinPath("/", [])).toBe("/");
});

it("shows as much of the path as it takes to tell folders with the same name apart", () => {
  expect(shortPaths(["/a/shop/target", "/a/web/target"], 2)).toEqual(["shop/target", "web/target"]);
  expect(shortPaths(["/one/app/target", "/two/app/target", "/x/lib/target"], 2)).toEqual(["/one/app/target", "/two/app/target", "lib/target"]);
  expect(shortPaths(["/app/target", "/two/app/target"], 2)).toEqual(["/app/target", "/two/app/target"]);
  expect(shortPaths(["C:\\dev\\coupon"], 1)).toEqual(["coupon"]);
});

it("gives the official command with the paths in quotes", () => {
  expect(cleanupCommand(item("/a/내 일/shop/target", "candidate_target"))).toBe('cargo clean --manifest-path "/a/내 일/shop/Cargo.toml" --target-dir "/a/내 일/shop/target"');
  expect(cleanupCommand(item("C:\\dev\\coupon", null, "C:/dev/shop"))).toBe('git -C "C:/dev/shop" worktree remove "C:\\dev\\coupon"');
  expect(cleanupCommand(item("/a/web/node_modules", "candidate_node_modules"))).toBeNull();
});

it("gives no command when a shell would change the path", () => {
  for (const name of ['a"b', "a$HOME", "a`b", "a\\b", "a%PATH%", "a!b", "a\nb", "a“b", "a\uFFFDb"]) {
    expect(cleanupCommand(item(`/work/${name}/target`, "candidate_target")), name).toBeNull();
    expect(cleanupCommand(item("/work/coupon", null, `/work/${name}`)), name).toBeNull();
  }
});
