// 화면의 글을 언어에 맞게 고른다 (plan 60). 한국어 표가 key 의 목록이고, 영어 표에 key 가 빠지면 tsc 가 실패한다.
import { en } from "./en";
import { ko } from "./ko";

export type Language = "ko" | "en";
/** 영어처럼 단수와 복수가 다르면 `{count}` 로 고른다. */
export type Entry = string | { readonly one: string; readonly other: string };
export type Key = keyof typeof ko;

type Names<S extends string> = S extends `${string}{${infer Name}}${infer Rest}` ? Name | Names<Rest> : never;
/** 문장의 `{값}` 이름마다 값 하나를 요구한다. `{값}` 이 없으면 인자가 없다. */
export type Values<K extends Key, V> = [Names<(typeof ko)[K]>] extends [never] ? [] : [values: Record<Names<(typeof ko)[K]>, V>];

const TABLES: Record<Language, Readonly<Record<Key, Entry>>> = { ko, en };

// renderer 의 언어는 main 이 창의 주소에 적는다. 모듈의 상수도 `t` 를 쓰므로 이 모듈을 읽을 때 정한다.
let current: Language = languageOf(new URLSearchParams((globalThis as { location?: { search: string } }).location?.search).get("language"));

/** 아는 언어가 아니면 한국어이다. */
export function languageOf(value: string | null | undefined): Language {
  return value === "en" ? "en" : "ko";
}

export const language = (): Language => current;

/** main 이 제품 코드를 읽기 전에 한 번 부른다. */
export function setLanguage(next: Language): void {
  current = next;
}

/** `toLocaleString` 과 `Intl` 에 준다. 시스템의 언어가 아니라 화면의 언어를 따른다. */
export const locale = (): string => (current === "ko" ? "ko-KR" : "en-US");

export const entryOf = (key: Key): Entry => TABLES[current][key];

/** 문장을 글과 값으로 나눈다. 수인 `count` 는 자릿수를 나누어 적고, 다른 값은 그대로 둔다 (예: PR 번호). */
export function fill<V>(entry: Entry, values: Readonly<Record<string, V>>): (string | V)[] {
  const text = typeof entry === "string" ? entry
    : new Intl.PluralRules(locale()).select(Number(values.count)) === "one" ? entry.one : entry.other;
  return text.split(/\{(\w+)\}/).map((part, index) => {
    if (index % 2 === 0) return part;
    const value = values[part]!;
    return part === "count" && typeof value === "number" ? value.toLocaleString(locale()) : value;
  });
}

/** 화면의 글이다. 예: `t("savedViews.savedAt", { time })`. */
export function t<K extends Key>(key: K, ...[values]: Values<K, string | number>): string {
  return fill<string | number>(entryOf(key), values ?? {}).join("");
}

/** 커널이 `code` 로 보낸 글이다 (plan 60 §4.3). 이 앱이 모르는 `code` 이면 커널이 함께 보낸 영어 글을 보인다. */
export function kernelTextOf(key: Key, sent: string, values: Readonly<Record<string, string>> = {}): string {
  return Object.hasOwn(ko, key) ? fill(entryOf(key), values).join("") : sent;
}

/**
 * 커널에 글이 따로 없는 code 는 일반 글과 함께 온다. 그 일반 글이면 `general` 로 옮긴다.
 * 이 앱이 모르는 새 code 의 구체적인 글이면 받은 글을 그대로 보인다.
 */
export function kernelReasonOf(key: Key, general: Key, sent: string): string {
  return kernelTextOf(!Object.hasOwn(ko, key) && sent === en[general] ? general : key, sent);
}
