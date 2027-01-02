import { readFileSync } from "node:fs";
import { join } from "node:path";

import { afterEach, expect, it } from "vitest";

import { REASONS, reasonGroups, STORAGE_ERRORS, storageErrorText } from "../src/renderer/storage/storageReasons";
import { evidenceText, issueText, nodeName, sharedFieldText } from "../src/renderer/storage/storageTypes";
import { setLanguage } from "../src/shared/i18n";
import { storage as english } from "../src/shared/i18n/en/storage";
import { storage as korean } from "../src/shared/i18n/ko/storage";

const repository = join(__dirname, "../..");
const analysis = "crates/outbound/src/adapter/outbound/storage_analysis/worktree";
const PRODUCERS = [`${analysis}.rs`, `${analysis}/stat.rs`, `${analysis}/tracked.rs`, "src/composition/repository_kernel/storage.rs"];

const reason = (code: string) => ({ code, detail: "", observed_at: "2026-11-23T00:00:00Z" });

afterEach(() => setLanguage("ko"));

it("커널이 보내는 근거와 공유 내용의 글이 표에 모두 있고 영어가 같다", () => {
  const source = readFileSync(join(repository, "crates/domain/src/domain/storage_analysis/text.rs"), "utf8");
  const snake = (name: string) => name.replace(/(?<!^)(?=[A-Z])/g, "_").toLowerCase();
  const sent = [...source.matchAll(/pub enum Storage(\w+) \{([^]*?)\n {4}\}/g)].flatMap(([, name, body]) =>
    [...body!.matchAll(/(\w+) =>\s*(?:\{\s*)?"([^"]*)"/g)].map(([, code, text]) => [`${name === "SharedField" ? "storageShared" : "storageEvidence"}.${snake(code!)}`, text]));
  const shown = Object.entries(english).filter(([key]) => /^storage(Shared|Evidence)\./.test(key)).map(([key, text]) => [key, String(text).replace(/\{[a-e]\}/g, "{}")]);
  expect(sent.length).toBe(24);
  expect(shown).toEqual(sent);
  expect(Object.keys(korean).sort()).toEqual(Object.keys(english).sort());
});

it("근거, 공유 내용, 합계의 이름을 화면의 말로 보인다", () => {
  const slot = { detail: "sent", text: { code: "runtime_slot", values: ["running"] } };
  expect(evidenceText(slot)).toBe("Akra 슬롯 상태: running. 이 관찰만으로 해제 여부를 판정하지 않습니다.");
  expect(evidenceText({ detail: "옛 근거" })).toBe("옛 근거");
  expect(evidenceText({ detail: "sent", text: { code: "from_a_newer_gateway", values: [] } })).toBe("sent");
  expect(nodeName({ kind: "direct_files", name: "Files in this folder" })).toBe("직속 파일");
  expect(nodeName({ kind: "file", name: "Files in this folder" })).toBe("Files in this folder");
  expect(sharedFieldText("sent", undefined)).toBe("sent");
  setLanguage("en");
  expect(evidenceText(slot)).toBe("State of the Akra slot: running. This alone does not show whether the slot is released.");
  expect(nodeName({ kind: "direct_files", name: "직속 파일" })).toBe("Files in this folder");
  expect(sharedFieldText("sent", "no_contents")).toBe("Not included: the contents of files and absolute paths");
});

it("분석기가 내는 이유를 모두 분류한다", () => {
  const codes = PRODUCERS.flatMap((path) => {
    const source = readFileSync(join(repository, path), "utf8").split(/#\[cfg\(test\)\]\r?\nmod tests \{/)[0]!;
    const found = [...source.matchAll(/(?:evidence\(\s*|coded\(\s*|code: )"([a-z_]+)"/g)].map((match) => match[1]!);
    expect(found.length, path).toBeGreaterThan(0);
    return found;
  });
  expect(Object.keys(REASONS).sort()).toEqual([...new Set(codes)].sort());
  for (const code of codes) if (code.endsWith("_unknown")) expect(REASONS[code]!.kind, code).toBe("unknown");
});

it("Gateway 가 내는 오류 코드의 뜻을 보인다", () => {
  const sources = ["mod.rs", "cleanup.rs", "index.rs", "live.rs", "native.rs", "scanner.rs"].map((name) => `crates/outbound/src/adapter/outbound/storage_analysis/${name}`)
    .concat("crates/services/src/application/service/storage_sharing/mod.rs").map((path) => readFileSync(join(repository, path), "utf8")).join("\n");
  for (const code of Object.keys(STORAGE_ERRORS)) expect(sources, code).toContain(`"${code}"`);
  expect(storageErrorText(new Error("storage_priority_queue_full"))).toBe("먼저 볼 폴더가 많이 밀려 있습니다. 잠시 뒤에 다시 하세요. (storage_priority_queue_full)");
  expect(storageErrorText(new Error("storage_response_too_large: use a smaller page"))).toBe("use a smaller page (storage_response_too_large)");
  expect(storageErrorText(new Error("storage_new_code"))).toBe("storage_new_code");
  expect(storageErrorText(new Error("이전 분석 결과입니다."))).toBe("이전 분석 결과입니다.");
});

it("분석기가 내는 문제의 글이 표에 모두 있다", () => {
  const sources = ["mod.rs", "index.rs", "macos.rs", "native.rs", "scanner.rs"].map((name) => readFileSync(join(repository, `crates/outbound/src/adapter/outbound/storage_analysis/${name}`), "utf8")).join("\n");
  const codes = Object.keys(korean).filter((key) => key.startsWith("storageIssue.")).map((key) => key.slice("storageIssue.".length));
  expect(codes.length).toBeGreaterThan(0);
  for (const code of codes) expect(sources, code).toContain(`"${code}"`);
  expect(issueText({ code: "access_denied", message: "sent" })).toBe("읽을 권한이 없습니다");
  expect(issueText({ code: "from_a_newer_gateway", message: "sent" })).toBe("sent");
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
