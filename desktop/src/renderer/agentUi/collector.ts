// 대화 안의 모델이 보는 화면 요소를 모은다 (plan 36 §5.3). 모델은 `data-agent-*` 속성이 있는 요소만 본다.
// 속성은 allowlist.json 에 적힌 소스 파일에만 있을 수 있다 (allowlist.test.ts). 실행 중에는 `data-agent-deny` 아래를
// 모으지 않는다. 그 밖의 화면 글은 내보내지 않는다. 채우기(AU5)와 사건(AU7)도 이 모듈로 요소를 찾는다.

const ELEMENT_SELECTOR = "[data-agent-field],[data-agent-action]";
const SURFACE_SELECTOR = "[data-agent-surface]";
const DENY_SELECTOR = "[data-agent-deny]";
const KEY_SELECTOR = "[data-agent-key]";
/** 값을 내보내지 않는 입력이다. 속성이 있어도 값은 `hidden` 이다. 채우기도 거절한다 (AU5). */
const SECRET_INPUT_TYPES = new Set(["password", "file"]);
/** 이 길이를 넘거나 줄바꿈이 있는 값은 surface 를 지정하지 않은 snapshot 에서 글자 수로만 보인다. */
const INLINE_VALUE_LIMIT = 120;
/**
 * surface snapshot 과 칸 읽기의 글 예산이다. main 의 relay 는 65,536자를 넘는 답을 받지 않는다. 창 한 줄과 잘림 표시를
 * 더해도 그 안에 들도록 낮게 잡는다. 값은 JSON 으로 적은 길이(이스케이프 포함)로 센다.
 */
export const SNAPSHOT_TEXT_BUDGET = 60_000;
/** 잘린 값 하나가 붙이는 표시의 최대 길이이다. */
const CUT_NOTE_RESERVE = 128;

/** `local`: 창 안에서 끝난다. `commit`: 요청을 보내거나 설정을 적용하거나 다른 칸의 값을 버린다 (plan §5.5). */
export type AgentActionClass = "local" | "commit";

export interface AgentElement {
  /** 고정 이름이다: `surface/field`, 반복 행은 `surface/field[key]`. */
  readonly name: string;
  readonly surface: string;
  /** surface 가 지금 편집하는 대상이다 (`data-agent-target`, 예: 작업 ID). 같은 편집기가 다른 대상을 열면 바뀐다. */
  readonly target: string | null;
  readonly kind: "field" | "action";
  /** `text`, `textarea`, `select`, `checkbox`, `radio`, `password`, `file`, `button` 등이다. */
  readonly type: string;
  readonly label: string;
  /** 비밀 입력, checkbox, radio, 버튼은 null 이다. */
  readonly value: string | null;
  readonly checked: boolean | null;
  readonly actionClass: AgentActionClass | null;
  readonly disabled: boolean;
  readonly secret: boolean;
  readonly element: Element;
}

type FormElement = Element & {
  readonly type?: string;
  readonly value?: string;
  readonly checked?: boolean;
  readonly disabled?: boolean;
  readonly placeholder?: string;
  readonly labels?: ArrayLike<Element> | null;
};

const actionClass = (value: string | null): AgentActionClass | null => value === "local" || value === "commit" ? value : null;

function elementType(element: FormElement): string {
  const tag = element.tagName.toLowerCase();
  if (tag === "input") return (element.type || "text").toLowerCase();
  return tag;
}

/** 라벨은 `aria-label`, `<label>`, `placeholder` 순서로 읽는다. 라벨 안의 칸 자신의 글(선택지 등)은 뺀다. */
function labelOf(element: FormElement): string {
  const aria = element.getAttribute("aria-label")?.trim();
  if (aria) return aria;
  const label = element.labels?.[0];
  if (label) {
    const own = label.contains(element) ? element.textContent ?? "" : "";
    const text = (label.textContent ?? "").replace(own, "").replace(/\s+/g, " ").trim();
    if (text) return text;
  }
  return element.placeholder?.trim() ?? "";
}

function readElement(element: FormElement): AgentElement | null {
  if (element.closest(DENY_SELECTOR)) return null;
  const surfaceElement = element.closest(SURFACE_SELECTOR);
  const surface = surfaceElement?.getAttribute("data-agent-surface");
  if (!surfaceElement || !surface) return null;
  const field = element.getAttribute("data-agent-field");
  const action = element.getAttribute("data-agent-action");
  const local = field || action;
  if (!local) return null;
  const kind = field ? "field" : "action";
  const klass = kind === "action" ? actionClass(element.getAttribute("data-agent-class")) : null;
  // 버튼은 class 가 있어야 보인다. 모르는 class 의 버튼은 모델이 다루지 못한다.
  if (kind === "action" && !klass) return null;
  const keyElement = element.closest(KEY_SELECTOR);
  const key = keyElement && surfaceElement.contains(keyElement) ? keyElement.getAttribute("data-agent-key") : null;
  const type = elementType(element);
  const secret = SECRET_INPUT_TYPES.has(type);
  const toggle = type === "checkbox" || type === "radio";
  return {
    name: `${surface}/${local}${key ? `[${key}]` : ""}`,
    surface,
    target: surfaceElement.getAttribute("data-agent-target"),
    kind,
    type,
    label: labelOf(element),
    value: kind === "action" || secret || toggle ? null : element.value ?? "",
    checked: toggle ? element.checked === true : null,
    actionClass: klass,
    // `:disabled` 는 상위 `<fieldset disabled>` 에서 받은 상태도 포함한다. 요소의 `disabled` 속성만으로는 모른다.
    disabled: element.matches(":disabled"),
    secret,
    element,
  };
}

/** 허용한 요소를 문서 순서로 모은다. 문서가 없으면(시험, main) 빈 목록이다. */
export function collectAgentElements(root: ParentNode | undefined = globalThis.document): AgentElement[] {
  if (!root) return [];
  return Array.from(root.querySelectorAll(ELEMENT_SELECTOR), (element) => readElement(element as FormElement))
    .filter((element): element is AgentElement => element !== null);
}

/**
 * 요소를 감싼 surface 이름들이다(가까운 것부터). 누르기(AU6)가 사용자의 입력이 준비된 surface 안에서 일어났는지 이것으로
 * 안다. 바깥 surface 의 준비는 안쪽 surface 의 칸도 묶는다: 입력창(composer)의 보내기는 그 안의 첨부 카드(attachments)
 * 글도 보낸다 (plan 36 AU10).
 */
export function surfacesOf(element: Element | null): string[] {
  const names: string[] = [];
  for (let at = element?.closest(SURFACE_SELECTOR) ?? null; at; at = at.parentElement?.closest(SURFACE_SELECTOR) ?? null) {
    const name = at.getAttribute("data-agent-surface");
    if (name) names.push(name);
  }
  return names;
}

/** 고정 이름으로 요소 하나를 찾는다. `data-agent-deny` 아래와 class 없는 버튼은 찾지 못한다. */
export function findAgentElement(name: string, root?: ParentNode): AgentElement | null {
  return collectAgentElements(root).find((element) => element.name === name) ?? null;
}

/** JSON 으로 적었을 때 `limit` 자 안에 드는 가장 긴 앞부분의 길이이다. 이스케이프도 센다. surrogate 쌍은 자르지 않는다. */
function fittingPrefix(value: string, limit: number): number {
  let low = 0;
  let high = value.length;
  while (low < high) {
    const middle = Math.ceil((low + high) / 2);
    if (JSON.stringify(value.slice(0, middle)).length <= limit) low = middle;
    else high = middle - 1;
  }
  const last = value.charCodeAt(low - 1);
  return low > 0 && last >= 0xd800 && last <= 0xdbff ? low - 1 : low;
}

const shownValue = (element: AgentElement): boolean => element.kind === "field" && !element.secret && element.checked === null;

/**
 * 칸 값의 판이다: 길이와 편집 대상·요소 종류·값의 FNV-1a 해시. 값이 바뀌면(같은 길이의 수정 포함) 또는 같은 편집기가 다른 대상을
 * 열면 바뀐다. 나눠 읽기와 채우기(AU5)가 "모델이 읽은 그 값인가"를 이것으로 확인한다.
 */
export function valueRevision(element: AgentElement): string {
  const value = element.checked === null ? element.value ?? "" : element.checked ? "checked" : "unchecked";
  const text = JSON.stringify([element.target, element.kind, element.type, value]);
  let hash = 0x811c9dc5;
  for (let index = 0; index < text.length; index += 1) hash = Math.imul(hash ^ text.charCodeAt(index), 0x01000193) >>> 0;
  return `${(value).length}-${hash.toString(16).padStart(8, "0")}`;
}

/**
 * 주소 값에서 사용자 정보(`user:pass@`), query, fragment 를 뺀다 (plan §5.3 조건 4). query 와 fragment 는 토큰을 실을 수
 * 있다. origin 과 path 만 남기고 뺀 자리를 표시한다.
 */
export function redactUrl(value: string): string {
  const cut = value.search(/[?#]/);
  const base = (cut < 0 ? value : value.slice(0, cut)).replace(/^([a-z][a-z0-9+.-]*:\/\/)?[^/?#]*@/i, "$1");
  return cut < 0 ? base : `${base}${value[cut]}… (${value[cut] === "?" ? "query" : "fragment"} hidden)`;
}

/**
 * 모델에게 내보내는 값이다: snapshot, 칸 읽기, 채우기의 답, 화면 사건. `data-agent-redact="url"` 인 칸은 `redactUrl` 을 거친다.
 * `value` 와 `valueRevision` 은 전체 값이라 되돌리기와 판 확인은 그대로 맞다.
 */
export function exportedValue(element: AgentElement): string | null {
  if (element.value === null) return null;
  return element.element.getAttribute("data-agent-redact") === "url" ? redactUrl(element.value) : element.value;
}

/** snapshot 의 값 글이다. 채우기(AU5)의 stale 답도 같은 모양(잘림 표시 포함)을 쓴다. */
export function valueText(element: AgentElement, full: boolean, cap = Infinity): string {
  if (element.secret) return "hidden";
  if (element.checked !== null) return element.checked ? "checked" : "unchecked";
  const value = exportedValue(element) ?? "";
  if (full || (value.length <= INLINE_VALUE_LIMIT && !value.includes("\n"))) {
    const json = JSON.stringify(value);
    if (json.length <= cap) return json;
    const shown = fittingPrefix(value, cap);
    return `${JSON.stringify(value.slice(0, shown))} cut at ${shown} of ${value.length} chars; read the rest with field, ` +
      `offset=${shown} and revision=${valueRevision(element)}`;
  }
  return `${value.length.toLocaleString("en-US")} chars`;
}

function elementLine(element: AgentElement, full: boolean, cap?: number): string {
  const local = element.name.slice(element.surface.length + 1);
  const head = element.kind === "field"
    ? `  field ${local} [${element.type}] ${valueText(element, full, cap)}`
    : `  action ${local} [${element.actionClass}]`;
  return `${head}${element.disabled ? " disabled" : ""}${element.label ? ` label=${JSON.stringify(element.label)}` : ""}`;
}

function treeLines(elements: readonly AgentElement[], full: boolean, caps?: ReadonlyMap<AgentElement, number>): string[] {
  const lines: string[] = [];
  let current: string | null = null;
  for (const element of elements) {
    if (element.surface !== current) {
      current = element.surface;
      lines.push(`surface ${current}`);
    }
    lines.push(elementLine(element, full, caps?.get(element)));
  }
  return lines;
}

/**
 * 예산을 넘는 surface 에서 값마다 몫을 나눈다. 짧은 값은 다 보이고, 남는 몫을 긴 값들이 똑같이 나눈다. 그래서 긴 값 하나가
 * 다른 칸을 가리지 않는다.
 */
function valueCaps(elements: readonly AgentElement[], fullLength: number, budget: number): Map<AgentElement, number> {
  const lengths = elements.filter(shownValue).map((element) => [element, JSON.stringify(exportedValue(element) ?? "").length] as const);
  // shortcut: 이름과 라벨은 자르지 않는다. 칸이 수천 개인 surface 는 예산을 넘을 수 있고 relay 가 too_large 로 답한다.
  let available = budget - (fullLength - lengths.reduce((sum, [, length]) => sum + length, 0)) - CUT_NOTE_RESERVE * lengths.length;
  let left = lengths.length;
  const caps = new Map<AgentElement, number>();
  for (const [element, length] of [...lengths].sort((a, b) => a[1] - b[1])) {
    const cap = Math.max(2, Math.min(length, Math.floor(available / left)));
    caps.set(element, cap);
    available -= cap;
    left -= 1;
  }
  return caps;
}

const textLength = (lines: readonly string[]): number => lines.reduce((sum, line) => sum + line.length + 1, 0);

/**
 * snapshot 의 요소 트리이다 (plan §5.3 의 모양). `surface` 를 주면 그 surface 만, 긴 값도 보인다. 그 글이 `budget` 을 넘으면
 * 긴 값을 잘라 앞부분과 "cut at" 표시를 보인다. 나머지는 `readFieldValue` 로 읽는다. surface 를 주지 않으면 긴 값은 글자
 * 수만 보인다. 창 한 줄은 호출하는 쪽이 붙인다.
 */
export function snapshotLines(surface?: unknown, root?: ParentNode, budget = SNAPSHOT_TEXT_BUDGET): string[] {
  const only = typeof surface === "string" && surface ? surface : null;
  const elements = collectAgentElements(root).filter((element) => !only || element.surface === only);
  const lines = treeLines(elements, only !== null);
  if (!only || textLength(lines) <= budget) return lines;
  return treeLines(elements, true, valueCaps(elements, textLength(lines), budget));
}

/** `stale`: 주어진 판과 지금 값의 판이 다르다. 모델은 처음(offset 0)부터 다시 읽는다. */
export type FieldValueRead =
  | { readonly status: "done"; readonly lines: readonly string[] }
  | { readonly status: "stale"; readonly revision: string };

/**
 * 한 칸의 값을 `offset` 부터 예산만큼 읽는다. 첫 줄은 범위, 판, 편집 대상, 다음 offset 이고, 둘째 줄은 그 부분의 JSON 글이다.
 * `revision` 을 주면 지금 판과 같을 때만 읽는다. 다르면 `stale` 이다. 그래서 서로 다른 판의 조각이 이어지지 않는다.
 * 값을 내보내지 않는 칸(비밀 입력, checkbox, radio, 버튼)과 모르는 이름은 null 이다.
 */
export function readFieldValue(name: string, offset: number, revision?: string, root?: ParentNode,
  budget = SNAPSHOT_TEXT_BUDGET): FieldValueRead | null {
  const element = findAgentElement(name, root);
  if (!element || !shownValue(element)) return null;
  const current = valueRevision(element);
  if (revision !== undefined && revision !== current) return { status: "stale", revision: current };
  const value = exportedValue(element) ?? "";
  const start = Math.min(Math.max(0, Math.floor(offset)), value.length);
  const end = start + fittingPrefix(value.slice(start), budget - CUT_NOTE_RESERVE);
  const next = end < value.length ? `next offset=${end}` : "end of value";
  const target = element.target === null ? "" : ` target=${JSON.stringify(element.target)}`;
  return { status: "done", lines: [
    `field ${name} chars ${start}..${end} of ${value.length} revision=${current}${target}; ${next}`,
    JSON.stringify(value.slice(start, end)),
  ] };
}
