// #2913: provisional and AI title candidates. Explicit app-server names are authoritative.
// No name write or durable prompt copy is made by this module.
import { shownUserText } from "../../shared/agentAnswer";
import { t } from "../../shared/i18n";

export const UNTITLED_THREAD = t("common.untitled");
const MAX_GRAPHEMES = 36;
const GRAPHEMES = new Intl.Segmenter(undefined, { granularity: "grapheme" });
// 번역 안 함: 사용자가 쓴 인사말을 찾는다
const GREETING = /^(안녕(?:하세요|하십니까)?|하이|반가워(?:요)?|hello|hi|hey|thanks|thank you|고마워(?:요)?|감사합니다)[\s.!?~]*$/iu;
// This conservative display guard is not a substitute for the shared disclosure policy.
// 번역 안 함: 사용자가 쓴 글에서 비밀을 찾는다
const SENSITIVE = /(?:bearer\s+\S+|-----BEGIN [A-Z ]+PRIVATE KEY-----|(?:api[_ -]?key|token|password|secret|비밀번호|인증키)\s*[:=]|https?:\/\/[^\s/@]+:[^\s/@]+@|\bsk-[A-Za-z0-9_-]{12,})/iu;
const CONTROLS = /[\p{Cc}\p{Cf}]/gu;

/** 파일이나 보던 위치를 붙인 첫 메시지는 JSON 이다 (`fileMessage`). 미리보기는 잘릴 수 있으므로 지시문만 읽는다. */
function writtenInstruction(text: string): string {
  const instruction = /^\{\n {2}"instruction": ("(?:[^"\\]|\\.)*"),\n {2}"(?:quotedContext|viewing)": /u.exec(text)?.[1];
  if (instruction === undefined) return shownUserText(text);
  // 사람이 쓴 비슷한 JSON 에는 잘못된 문자열이 있을 수 있다.
  try { return String(JSON.parse(instruction)); } catch { return text; }
}

export function provisionalThreadTitle(message: string): string | null {
  const text = writtenInstruction(message);
  if (SENSITIVE.test(text)) return null;
  const lines = text.split(/\r\n|[\n\r\u2028\u2029]/u).map(line =>
    line.replace(CONTROLS, (value) => value === "\u200d" ? value : " ").replace(/\s+/gu, " ").trim());
  // Reject credential-shaped text in the same form that would be shown.
  if (SENSITIVE.test(lines.join("\n"))) return null;
  // Skip greeting-only lines after normalization, but never use code fenced content.
  let clean = "";
  for (const candidate of lines) {
    if (!candidate || GREETING.test(candidate)) continue;
    if (/^(?:```|~~~)/u.test(candidate)) return null;
    clean = candidate;
    break;
  }
  if (!clean) return null;
  const parts = [];
  for (const { segment } of GRAPHEMES.segment(clean)) {
    if (parts.length === MAX_GRAPHEMES) return parts.slice(0, MAX_GRAPHEMES - 1).join("") + "…";
    parts.push(segment);
  }
  return parts.join("");
}

/** A model title candidate that is safe to show. Same limits for the first title and a regeneration. */
export function validTitleCandidate(candidate: unknown): string | null {
  if (typeof candidate !== "string" || !candidate.trim() || SENSITIVE.test(candidate)
    || /[\p{Cc}\p{Cf}\u2028\u2029]/u.test(candidate.replaceAll("\u200d", ""))
    || [...GRAPHEMES.segment(candidate.trim())].length > MAX_GRAPHEMES) return null;
  return candidate.trim();
}

export function threadDisplayTitle(name: string | null | undefined, preview: string): string {
  return name?.trim() ? name : provisionalThreadTitle(preview) ?? UNTITLED_THREAD;
}

const MAX_TRACKED_THREADS = 2048;

/** A single renderer's non-authoritative fallback for threads it just created. */
export class ProvisionalThreadTitles {
  private readonly eligible = new Set<string>();
  // Keep a bounded LRU history: renderer connections can observe many threads
  // before reconnecting, so permanent per-thread sets/maps must not grow forever.
  private readonly registeredOrRetired = new Set<string>();
  private readonly attempted = new Set<string>();
  private readonly displayed = new Map<string, string>();
  private readonly pending = new Map<string, symbol>();

  private rememberSet(set: Set<string>, threadId: string): void {
    set.delete(threadId);
    set.add(threadId);
    while (set.size > MAX_TRACKED_THREADS) {
      const oldest = set.values().next().value;
      if (oldest === undefined) break;
      set.delete(oldest);
    }
  }

  private touchSet(set: Set<string>, threadId: string): void {
    if (set.delete(threadId)) set.add(threadId);
  }

  private rememberMap<T>(map: Map<string, T>, threadId: string, value: T): void {
    map.delete(threadId);
    map.set(threadId, value);
    while (map.size > MAX_TRACKED_THREADS) {
      const oldest = map.keys().next().value;
      if (oldest === undefined) break;
      map.delete(oldest);
    }
  }

  private recentValue<T>(map: Map<string, T>, threadId: string): T | undefined {
    const value = map.get(threadId);
    if (value === undefined) return undefined;
    map.delete(threadId);
    map.set(threadId, value);
    return value;
  }

  private touchHistory(threadId: string): void {
    this.touchSet(this.registeredOrRetired, threadId);
    this.touchSet(this.attempted, threadId);
    this.touchSet(this.eligible, threadId);
    this.recentValue(this.displayed, threadId);
    this.recentValue(this.pending, threadId);
  }

  register(threadId: string, name: string | null | undefined, preview: string): void {
    if (this.registeredOrRetired.has(threadId) || this.attempted.has(threadId)) {
      this.rememberSet(this.registeredOrRetired, threadId);
      this.touchHistory(threadId);
      return;
    }
    this.rememberSet(this.registeredOrRetired, threadId);
    if (!name?.trim() && !preview.trim() && !this.displayed.has(threadId)) this.rememberSet(this.eligible, threadId);
  }

  accepted(threadId: string, text: string): string | null {
    if (!this.eligible.has(threadId)) return null;
    const title = provisionalThreadTitle(text);
    if (!title) return null;
    this.eligible.delete(threadId);
    this.rememberMap(this.displayed, threadId, title);
    return title;
  }

  beginGeneration(threadId: string): symbol | undefined {
    if (!this.displayed.has(threadId) || this.attempted.has(threadId)) {
      this.touchHistory(threadId);
      return;
    }
    this.rememberSet(this.attempted, threadId);
    const ticket = Symbol(threadId);
    this.rememberMap(this.pending, threadId, ticket);
    return ticket;
  }

  finishGeneration(threadId: string, ticket: symbol, candidate: unknown): string | null {
    if (this.recentValue(this.pending, threadId) !== ticket) return null;
    this.pending.delete(threadId);
    this.rememberSet(this.attempted, threadId);
    const title = validTitleCandidate(candidate);
    if (title === null) return null;
    this.rememberMap(this.displayed, threadId, title);
    return title;
  }

  stopGenerating(threadId: string): void {
    this.rememberSet(this.registeredOrRetired, threadId);
    this.rememberSet(this.attempted, threadId);
    this.eligible.delete(threadId);
    this.pending.delete(threadId);
  }

  candidate(threadId: string): string | undefined {
    this.touchHistory(threadId);
    return this.recentValue(this.displayed, threadId);
  }

  forget(threadId: string): void {
    this.stopGenerating(threadId);
    this.displayed.delete(threadId);
  }

  preview(threadId: string, name: string | null | undefined, providerPreview: string): string {
    if (name?.trim()) {
      this.forget(threadId);
      return providerPreview;
    }
    this.touchHistory(threadId);
    return this.recentValue(this.displayed, threadId) ?? providerPreview;
  }

  clear(): void {
    this.eligible.clear();
    this.registeredOrRetired.clear();
    this.attempted.clear();
    this.displayed.clear();
    this.pending.clear();
  }
}
