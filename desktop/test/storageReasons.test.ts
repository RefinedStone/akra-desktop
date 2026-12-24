import { readFileSync } from "node:fs";
import { join } from "node:path";

import { expect, it } from "vitest";

import { REASONS, reasonGroups } from "../src/renderer/storage/storageReasons";

const repository = join(__dirname, "../..");
const analysis = "crates/outbound/src/adapter/outbound/storage_analysis/worktree";
const PRODUCERS = [`${analysis}.rs`, `${analysis}/stat.rs`, `${analysis}/tracked.rs`, "src/composition/repository_kernel/storage.rs"];

const reason = (code: string) => ({ code, detail: "", observed_at: "2026-11-23T00:00:00Z" });

it("분석기가 내는 이유를 모두 분류한다", () => {
  const codes = PRODUCERS.flatMap((path) => {
    const source = readFileSync(join(repository, path), "utf8").split(/#\[cfg\(test\)\]\r?\nmod tests \{/)[0]!;
    const found = [...source.matchAll(/(?:evidence\(\s*|code: )"([a-z_]+)"/g)].map((match) => match[1]!);
    expect(found.length, path).toBeGreaterThan(0);
    return found;
  });
  expect(Object.keys(REASONS).sort()).toEqual([...new Set(codes)].sort());
  for (const code of codes) if (code.endsWith("_unknown")) expect(REASONS[code]!.kind, code).toBe("unknown");
});

it("볼 점, 확인하지 못한 점, 사실로 나누고, 모르는 이유는 볼 점으로 센다", () => {
  const groups = reasonGroups(["branch", "index_unknown", "future_reason", "local_commits"].map(reason));
  expect(groups.map(({ kind, reasons }) => [kind, reasons.map(({ code }) => code)])).toEqual([
    ["check", ["future_reason", "local_commits"]],
    ["unknown", ["index_unknown"]],
    ["fact", ["branch"]],
  ]);
  expect(reasonGroups([])).toEqual([]);
});
