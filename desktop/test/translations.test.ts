// 화면의 글이 번역 표에서 오는지 본다 (plan 60 §4.4). 빠진 key 와 틀린 값 이름은 tsc 가 막는다.
import { readdirSync, readFileSync } from "node:fs";
import { join, posix } from "node:path";

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { parseSync } from "vite";
import { afterEach, describe, expect, it } from "vitest";

import { T } from "../src/renderer/design/T";
import { type Entry, fill, languageOf, locale, setLanguage, t } from "../src/shared/i18n";
import { en } from "../src/shared/i18n/en";
import { ko } from "../src/shared/i18n/ko";

/** 글을 표로 옮긴 폴더와 파일이다. 옮길 때마다 더한다. */
const MOVED = [
  "confirmation", "main", "renderer/App.tsx", "renderer/agentUi", "renderer/akra", "renderer/browser", "renderer/conversation", "renderer/design", "renderer/extensions", "renderer/git", "renderer/kernel", "renderer/rpc", "renderer/savedViews", "renderer/session", "renderer/sidebar", "renderer/skills", "renderer/storage", "renderer/terminal", "renderer/vaultRestore", "renderer/views", "renderer/work",
  "shared/agentAnswer.ts", "shared/appRequest.ts", "shared/commands.ts", "shared/elicitation.ts", "shared/providerCredentials.ts", "shared/vaultRestore.ts",
];
/** 글을 code 와 영어로 바꾼 커널의 파일이다 (plan 60 L4). */
const MOVED_RUST = [
  "crates/domain/src/domain/issue_automation/execution/detail.rs", "crates/domain/src/domain/issue_automation/timeline.rs",
  "crates/services/src/application/service/issue_automation_policy/inspection.rs", "crates/services/src/application/service/issue_automation_policy/inspection/settings.rs", "crates/services/src/application/service/issue_draft/readiness.rs",
  "crates/services/src/application/service/issue_coordinator.rs", "crates/services/src/application/service/issue_coordinator/closure.rs", "crates/services/src/application/service/issue_coordinator/delivery.rs", "crates/services/src/application/service/issue_coordinator/execution/decisions.rs", "crates/services/src/application/service/issue_coordinator/execution/recovery.rs",
  "crates/domain/src/domain/host_text.rs", "crates/outbound/src/adapter/outbound/provider_http/jira_draft.rs", "crates/outbound/src/adapter/outbound/chatgpt_shim/host.rs", "crates/outbound/src/adapter/outbound/chatgpt_shim/tools.rs", "crates/outbound/src/adapter/outbound/chatgpt_shim/wire.rs",
  "crates/outbound/src/adapter/outbound/claude_cli/host/settings.rs", "crates/outbound/src/adapter/outbound/claude_cli/host/wire.rs",
  "crates/domain/src/domain/issue_automation/confirmation.rs", "crates/domain/src/domain/storage_analysis/text.rs",
  "crates/outbound/src/adapter/outbound/storage_analysis/index.rs", "crates/outbound/src/adapter/outbound/storage_analysis/worktree/stat.rs", "crates/outbound/src/adapter/outbound/storage_analysis/worktree/tracked.rs",
  "crates/services/src/application/service/storage_sharing/mod.rs", "crates/services/src/application/service/storage_sharing/projection.rs", "src/composition/repository_kernel/storage.rs",
  "crates/services/src/application/service/issue_autonomy.rs", "crates/services/src/application/service/issue_binding_pause.rs", "crates/services/src/application/service/issue_collection.rs", "crates/services/src/application/service/issue_comment_command/request.rs", "crates/services/src/application/service/issue_decision.rs", "crates/services/src/application/service/issue_decision/criteria.rs",
  "crates/services/src/application/service/issue_interactions.rs", "crates/services/src/application/service/issue_timeline.rs",
  "src/kernel_protocol/issue_automation/presentation.rs", "src/kernel_protocol/issue_automation/timeline.rs", "src/kernel_protocol/issue_automation/triage.rs", "src/kernel_protocol/issue_interaction.rs",
];
const SRC = join(import.meta.dirname, "../src");
const HANGUL = /[가-힣]/;
const NOT_TRANSLATED = /번역 안 함: \S/;

const sources = readdirSync(SRC, { recursive: true, encoding: "utf8" }).map((path) => path.replaceAll("\\", "/"))
  .filter((path) => /\.tsx?$/.test(path) && !/\.test\.|\.d\.ts$|\/generated\/|^shared\/i18n\//.test(path));
const read = (path: string) => readFileSync(join(SRC, path), "utf8");

/** 코드의 글과 그 자리이다. 주석은 글이 아니다. */
function writtenTexts(path: string, text: string): { written: string; start: number }[] {
  const { program, errors } = parseSync(path, text);
  if (errors.length > 0) throw new Error(`${path}: ${errors[0]!.message}`);
  const found: { written: string; start: number }[] = [];
  const visit = (node: unknown): void => {
    if (Array.isArray(node)) return node.forEach(visit);
    if (typeof node !== "object" || node === null) return;
    const { type, value, raw, start } = node as { type?: string; value?: unknown; raw?: string; start?: number };
    const written = type === "Literal" ? raw : type === "JSXText" ? String(value) : type === "TemplateElement" ? (value as { raw: string }).raw : undefined;
    if (written) found.push({ written, start: start! });
    Object.values(node).forEach(visit);
  };
  visit(program);
  return found;
}

/** 한글이 있는 줄이다. 그 줄이나 바로 앞 줄에 까닭을 적은 글은 뺀다. */
function hangulLines(path: string, text: string): string[] {
  const lines = text.split("\n");
  const found = writtenTexts(path, text).filter(({ written }) => HANGUL.test(written))
    .map(({ start }) => text.slice(0, start + text.slice(start).search(HANGUL)).split("\n").length);
  return [...new Set(found)].filter((line) => !NOT_TRANSLATED.test(`${lines[line - 2] ?? ""}\n${lines[line - 1]}`)).map((line) => `${path}:${line}`);
}

/** 어느 파일도 쓰지 않는 key 이다. `issueStatus.${code}` 처럼 고르는 key 는 앞부분만 본다. 그 code 의 목록은 tsc 가 표와 맞춘다. */
function unusedKeys(keys: readonly string[], files: readonly { path: string; text: string }[]): string[] {
  const written = files.flatMap(({ path, text }) => writtenTexts(path, text).map((each) => each.written));
  const used = new Set(written.map((each) => each.slice(1, -1)));
  const chosen = new Set(written.filter((each) => /^\w+\.$/.test(each)));
  return keys.filter((key) => !used.has(key) && !chosen.has(key.slice(0, key.indexOf(".") + 1)));
}

/** 문장의 `{값}` 이름과 줄의 수이다. */
const shape = (entry: Entry) => (typeof entry === "string" ? [entry] : [entry.one, entry.other])
  .map((text) => [...new Set([...text.matchAll(/\{(\w+)\}/g)].map(([, name]) => name))].sort().join() + text.split("\n").length);

afterEach(() => setLanguage("ko"));

describe("translations", () => {
  it("keeps Korean text out of the moved folders", () => {
    const moved = sources.filter((path) => MOVED.some((folder) => path === folder || path.startsWith(`${folder}/`)));
    expect(moved.length).toBeGreaterThan(0);
    expect(moved.flatMap((path) => hangulLines(path, read(path)))).toEqual([]);
  });

  it("keeps Korean text out of the moved kernel files, because the kernel sends a code and English", () => {
    const korean = MOVED_RUST.flatMap((path) => readFileSync(join(SRC, "../..", path), "utf8").split("#[cfg(test)]")[0]!.split("\n")
      .flatMap((line, index) => HANGUL.test(line.replace(/\/\/.*/, "")) ? [`${path}:${index + 1}`] : []));
    expect(korean).toEqual([]);
  });

  it("finds Korean in strings, templates and JSX, but not in comments or marked lines", () => {
    const text = ["// 주석", "const a = '글';", "const b = `${a}", "글`;", "// 번역 안 함: 프롬프트", "const c = '글';", "const d = <p>", "  글 {a}</p>;"].join("\n");
    expect(hangulLines("sample.tsx", text)).toEqual(["sample.tsx:2", "sample.tsx:4", "sample.tsx:8"]);
  });

  it("uses every key, and the same values and line breaks in both languages", () => {
    const keys = Object.keys(ko) as (keyof typeof ko)[];
    expect(unusedKeys(keys, sources.map((path) => ({ path, text: read(path) })))).toEqual([]);
    expect(keys.filter((key) => shape(en[key]).some((each) => each !== shape(ko[key])[0]))).toEqual([]);
  });

  it("calls a conversation by one word on the screen", () => {
    // 옛 낱말을 찾는 말, GitHub 의 리뷰 스레드, 프로토콜의 method 이름이다.
    const kept = ["commands.newThreadWords", "main.commentsPartly", "main.threadsPartly", "session.forkUnsupported"];
    const named = (Object.keys(ko) as (keyof typeof ko)[]).filter((key) => /스레드|(?<!\{)\bthreads?\b/i.test(JSON.stringify([ko[key], en[key]])));
    expect(named.sort()).toEqual(kept);
  });

  it("keeps the tables out of the preloads, because every web page of the browser panel loads one", () => {
    const loaded = new Set<string>();
    const follow = (path: string): void => {
      if (loaded.has(path)) return;
      loaded.add(path);
      if (!sources.includes(path)) return;
      for (const node of parseSync(path, read(path)).program.body) {
        const from = node.type === "ImportDeclaration" ? node.importKind !== "type" && node.source.value
          : (node.type === "ExportNamedDeclaration" || node.type === "ExportAllDeclaration") && node.exportKind !== "type" && node.source?.value;
        if (!from || !from.startsWith(".")) continue;
        const target = posix.join(posix.dirname(path), from);
        // `shared/i18n` 의 파일은 `sources` 에 없다. 그 이름 그대로 남아 아래에서 걸린다.
        follow([`${target}.ts`, `${target}.tsx`, `${target}/index.ts`, `${target}/index.tsx`].find((each) => sources.includes(each)) ?? target);
      }
    };
    sources.filter((path) => path.startsWith("preload/")).forEach(follow);
    expect([...loaded]).toContain("shared/zoom.ts");
    expect([...loaded].filter((path) => path.startsWith("shared/i18n"))).toEqual([]);
  });

  it("does not count a key in a comment as used", () => {
    expect(unusedKeys(["a.used", "a.old"], [{ path: "sample.ts", text: '// t("a.old")\nt("a.used");' }])).toEqual(["a.old"]);
    expect(unusedKeys(["a.on", "b.old"], [{ path: "sample.ts", text: "kernelTextOf(`a.${code}`, label);" }])).toEqual(["b.old"]);
  });

  it("follows the language of the screen, and Korean is the default", () => {
    expect([languageOf("en"), languageOf("fr"), languageOf(undefined)]).toEqual(["en", "ko", "ko"]);
    expect([t("savedViews.savedAt", { time: "10:20" }), locale()]).toEqual(["10:20 저장", "ko-KR"]);
    setLanguage("en");
    expect([t("savedViews.savedAt", { time: "10:20" }), locale()]).toEqual(["Saved 10:20", "en-US"]);
  });

  it("picks the singular or the plural and groups the digits of the count", () => {
    const files: Entry = { one: "{count} file in #{number}", other: "{count} files in #{number}" };
    const shown = (count: number) => fill<number>(files, { count, number: 4330 }).join("");
    setLanguage("en");
    expect([shown(1), shown(0), shown(1234)]).toEqual(["1 file in #4330", "0 files in #4330", "1,234 files in #4330"]);
  });

  it("puts an element where each language needs it", () => {
    const html = () => renderToStaticMarkup(createElement(T<"savedViews.savedAt">, { k: "savedViews.savedAt", values: { time: createElement("b", null, "10:20") } }));
    expect(html()).toBe("<b>10:20</b> 저장");
    setLanguage("en");
    expect(html()).toBe("Saved <b>10:20</b>");
  });

  it("rejects a wrong key, a missing value and a wrong value name", () => {
    // tsc 가 이 파일을 검사한다. 오류가 없어지면 `@ts-expect-error` 가 `npm run check` 를 실패하게 한다.
    const wrong = () => [
      // @ts-expect-error -- 없는 key
      t("savedViews.none"),
      // @ts-expect-error -- 빠진 값
      t("savedViews.savedAt"),
      // @ts-expect-error -- 틀린 값 이름
      t("savedViews.savedAt", { when: "10:20" }),
    ];
    expect(wrong).toBeTypeOf("function");
  });
});
