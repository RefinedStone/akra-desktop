/** Read in the isolated page world. Only sizes and flags cross into the driver. */
interface PageElement {
  textContent: string | null;
  innerText?: string;
  value?: string;
  querySelector(selector: string): unknown;
  cloneNode(deep: boolean): { textContent: string | null; querySelectorAll(selector: string): Iterable<{ remove(): void }> };
  parentElement?: { closest(selector: string): unknown };
  getBoundingClientRect(): { width: number; height: number };
  compareDocumentPosition(other: PageElement): number;
  contains(other: PageElement): boolean;
}
declare const document: { querySelectorAll(selector: string): Iterable<PageElement> };
declare const location: { href: string };

// Keep this window aligned with PAGE_MAX_AGE_MS in the Gateway.
const PAGE_MAX_AGE_MS = 30_000;

export function isGoalPageReadFresh(startedAt: number): boolean {
  const age = Date.now() - startedAt;
  return age >= 0 && age <= PAGE_MAX_AGE_MS;
}

export interface PageSample { roomLimit?: boolean; roomMatch: boolean; draft: boolean | null; length: number }
export function sampleGoalPage({ marker, url }: { marker: string; url: string }): PageSample {
  const visible = (el: PageElement) => {
    const rect = el.getBoundingClientRect();
    return rect.width > 0 && rect.height > 0;
  };
  const matches = (selector: string) => [...document.querySelectorAll(selector)]
    .filter(el => visible(el) && !el.parentElement?.closest(selector));
  const users = matches('[data-message-author-role="user"],[data-chatgpt-search-unit-key$=":user"],[data-user-message-bubble]');
  const last = users.at(-1);
  const marked = users.filter(el => (el.innerText ?? el.textContent ?? "").split(/\r?\n/).some(line => line.trim() === marker)
    || (el.textContent ?? "").trimStart().startsWith(marker + " "));
  if (location.href !== url || !last || marked.length !== 1 || marked[0] !== last) {
    return { roomMatch: false, draft: null, length: 0 };
  }
  const [box] = matches('#prompt-textarea,[data-lexical-editor][contenteditable="true"],div.ProseMirror[contenteditable="true"]');
  // ChatGPT renders a suggestion inside an empty paragraph. Match the Core
  // composer check without modifying the live editor or ignoring other widgets.
  const suggestion = 'p[data-empty-paragraph] > span.ProseMirror-widget[data-cumberbatch][inert][aria-hidden="true"][contenteditable="false"]';
  let text = box?.value ?? box?.innerText ?? box?.textContent;
  if (box && box.value === undefined && box.querySelector(suggestion)) {
    const copy = box.cloneNode(true);
    for (const hint of copy.querySelectorAll(suggestion)) hint.remove();
    text = copy.textContent;
  }
  const draft = box ? Boolean(text?.trim()) : null;
  const length = matches('[data-message-author-role="assistant"],[data-chatgpt-search-unit-key$=":assistant"],[data-conversation-role="assistant"]')
    .filter(el => (last.compareDocumentPosition(el) & 4) !== 0 && !last.contains(el))
    .reduce((n, el) => n + (el.innerText ?? el.textContent ?? "").trim().length, 0);
  // Only first-party alerts outside user and assistant content can veto a new send.
  const roomLimit = matches('[role="alert"],[data-testid="conversation-length-limit"]').some(el =>
    !el.parentElement?.closest('[data-message-author-role],[data-chatgpt-search-unit-key],article,pre,code') &&
    !users.some(user => user.contains(el)) &&
    // 번역 안 함: ChatGPT 화면의 글을 읽는다
    /^(?:you(?:'|’)ve reached the maximum length for this conversation|this conversation has reached (?:its|the) maximum length|이 대화(?:의|가) 최대 길이에 도달했(?:습니다|어요))[.! ,]/i
      .test((el.innerText ?? el.textContent ?? "").trim() + " "));
  return { roomMatch: true, draft, length, ...(roomLimit && { roomLimit }) };
}

/** Repeated polls and redraws of an unchanged answer do not advance the clock. */
export class GoalPageActivity {
  private high = 0;
  private progressAt: number | undefined;
  sample: { observedAt: number; progressAt?: number; roomMatch: boolean; draft: boolean | null } | undefined;
  marker: string | undefined;

  record(marker: string, value: PageSample, now: number) {
    if (value.roomMatch && value.length > this.high) {
      this.high = value.length;
      this.progressAt = now;
    }
    if (value.roomMatch) this.marker = marker;
    this.sample = { observedAt: now, roomMatch: value.roomMatch, draft: value.draft, progressAt: this.progressAt };
  }
}
