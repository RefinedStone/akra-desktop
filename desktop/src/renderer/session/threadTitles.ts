// #2913: provisional and AI title candidates. Explicit app-server names are authoritative.
// No name write or durable prompt copy is made by this module.
export const UNTITLED_THREAD = "(제목 없음)";
const MAX_GRAPHEMES = 36;
const GRAPHEMES = new Intl.Segmenter(undefined, { granularity: "grapheme" });
const GREETING = /^(안녕(?:하세요|하십니까)?|하이|반가워(?:요)?|hello|hi|hey|thanks|thank you|고마워(?:요)?|감사합니다)[\s.!?~]*$/iu;
// This conservative display guard is not a substitute for the shared disclosure policy.
const SENSITIVE = /(?:bearer\s+\S+|-----BEGIN [A-Z ]+PRIVATE KEY-----|(?:api[_ -]?key|token|password|secret|비밀번호|인증키)\s*[:=]|https?:\/\/[^\s/@]+:[^\s/@]+@|\bsk-[A-Za-z0-9_-]{12,})/iu;
const CONTROLS = /[\p{Cc}\p{Cf}]/gu;

export function provisionalThreadTitle(text: string): string | null {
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

export function threadDisplayTitle(name: string | null | undefined, preview: string): string {
  return name?.trim() ? name : provisionalThreadTitle(preview) ?? UNTITLED_THREAD;
}

/** A single renderer's non-authoritative fallback for threads it just created. */
export class ProvisionalThreadTitles {
  private readonly eligible = new Set<string>();
  // A delayed/duplicate registration must never revive a thread whose name
  // or lifecycle was already observed in this renderer connection.
  private readonly registeredOrRetired = new Set<string>();
  private readonly attempted = new Set<string>();
  private readonly displayed = new Map<string, string>();
  private readonly pending = new Map<string, symbol>();

  register(threadId: string, name: string | null | undefined, preview: string): void {
    if (this.registeredOrRetired.has(threadId)) return;
    this.registeredOrRetired.add(threadId);
    if (!name?.trim() && !preview.trim() && !this.displayed.has(threadId)) this.eligible.add(threadId);
  }

  accepted(threadId: string, text: string): string | null {
    if (!this.eligible.has(threadId)) return null;
    const title = provisionalThreadTitle(text);
    if (!title) return null;
    this.eligible.delete(threadId);
    this.displayed.set(threadId, title);
    return title;
  }

  beginGeneration(threadId: string): symbol | undefined {
    if (!this.displayed.has(threadId) || this.attempted.has(threadId)) return;
    this.attempted.add(threadId);
    const ticket = Symbol(threadId);
    this.pending.set(threadId, ticket);
    return ticket;
  }

  finishGeneration(threadId: string, ticket: symbol, candidate: unknown): string | null {
    if (this.pending.get(threadId) !== ticket) return null;
    this.pending.delete(threadId);
    if (typeof candidate !== "string" || !candidate.trim() || SENSITIVE.test(candidate)
      || /[\p{Cc}\p{Cf}\u2028\u2029]/u.test(candidate.replaceAll("\u200d", ""))
      || [...GRAPHEMES.segment(candidate.trim())].length > MAX_GRAPHEMES) return null;
    const title = candidate.trim();
    this.displayed.set(threadId, title);
    return title;
  }

  stopGenerating(threadId: string): void {
    this.registeredOrRetired.add(threadId);
    this.attempted.add(threadId);
    this.eligible.delete(threadId);
    this.pending.delete(threadId);
  }

  candidate(threadId: string): string | undefined { return this.displayed.get(threadId); }

  forget(threadId: string): void {
    this.stopGenerating(threadId);
    this.displayed.delete(threadId);
  }

  preview(threadId: string, name: string | null | undefined, providerPreview: string): string {
    if (name?.trim()) {
      this.forget(threadId);
      return providerPreview;
    }
    return this.displayed.get(threadId) ?? providerPreview;
  }

  clear(): void {
    this.eligible.clear();
    this.registeredOrRetired.clear();
    this.attempted.clear();
    this.displayed.clear();
    this.pending.clear();
  }
}
