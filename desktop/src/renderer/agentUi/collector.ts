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

/** `local`: 창 안에서 끝난다. `commit`: 요청을 보내거나 설정을 적용하거나 다른 칸의 값을 버린다 (plan §5.5). */
export type AgentActionClass = "local" | "commit";

export interface AgentElement {
  /** 고정 이름이다: `surface/field`, 반복 행은 `surface/field[key]`. */
  readonly name: string;
  readonly surface: string;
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

/** 고정 이름으로 요소 하나를 찾는다. `data-agent-deny` 아래와 class 없는 버튼은 찾지 못한다. */
export function findAgentElement(name: string, root?: ParentNode): AgentElement | null {
  return collectAgentElements(root).find((element) => element.name === name) ?? null;
}

function valueText(element: AgentElement, full: boolean): string {
  if (element.secret) return "hidden";
  if (element.checked !== null) return element.checked ? "checked" : "unchecked";
  const value = element.value ?? "";
  if (full || (value.length <= INLINE_VALUE_LIMIT && !value.includes("\n"))) return JSON.stringify(value);
  return `${value.length.toLocaleString("en-US")} chars`;
}

function elementLine(element: AgentElement, full: boolean): string {
  const local = element.name.slice(element.surface.length + 1);
  const head = element.kind === "field"
    ? `  field ${local} [${element.type}] ${valueText(element, full)}`
    : `  action ${local} [${element.actionClass}]`;
  return `${head}${element.disabled ? " disabled" : ""}${element.label ? ` label=${JSON.stringify(element.label)}` : ""}`;
}

/**
 * snapshot 의 요소 트리이다 (plan §5.3 의 모양). `surface` 를 주면 그 surface 만, 긴 값도 전부 보인다. 주지 않으면 긴 값은
 * 글자 수만 보인다. 창 한 줄은 호출하는 쪽이 붙인다.
 */
export function snapshotLines(surface?: unknown, root?: ParentNode): string[] {
  const only = typeof surface === "string" && surface ? surface : null;
  const lines: string[] = [];
  let current: string | null = null;
  for (const element of collectAgentElements(root)) {
    if (only && element.surface !== only) continue;
    if (element.surface !== current) {
      current = element.surface;
      lines.push(`surface ${current}`);
    }
    lines.push(elementLine(element, only !== null));
  }
  return lines;
}
