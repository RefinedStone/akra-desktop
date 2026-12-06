// 모델이 대화에 그리는 선언형 view 이다 (plan 36 §5.7, `ui_present`). MCP 서버가 받을 때와 대화가 그릴 때 같은 검사를 쓴다.
// HTML, 스크립트, 원격 이미지는 없다: 글은 Markdown 으로만 그리고 이미지는 그리지 않는다. 동작은 `reply` 와 `open` 뿐이다.
//
//   {"title"?: "…", "parts": [
//     {"type":"text","markdown":"…"},
//     {"type":"table","columns":["…"],"rows":[["…"]]},
//     {"type":"list","items":["…"],"ordered"?:true},
//     {"type":"fields","items":[{"label":"…","value":"…"}]},
//     {"type":"actions","items":[{"type":"reply","id":"approve","label":"승인"},{"type":"open","label":"변경 보기","target":"akra:panel/review"}]}
//   ]}
//
// `reply` 를 누르면 답 메시지 {"akra_answer":{"view_id":…,"values":{"action":"<id>"}}} 가 나간다 (`agentAnswer.ts`).
import { parseAkraReference } from "./akraReference";
import { isAgentAnswerId } from "./agentAnswer";

export type ViewAction =
  | { readonly type: "reply"; readonly id: string; readonly label: string }
  | { readonly type: "open"; readonly label: string; readonly target: string };

export type ViewPart =
  | { readonly type: "text"; readonly markdown: string }
  | { readonly type: "table"; readonly columns: readonly string[]; readonly rows: readonly (readonly string[])[] }
  | { readonly type: "list"; readonly items: readonly string[]; readonly ordered?: boolean }
  | { readonly type: "fields"; readonly items: readonly { readonly label: string; readonly value: string }[] }
  | { readonly type: "actions"; readonly items: readonly ViewAction[] };

export interface AgentView {
  readonly title?: string;
  readonly parts: readonly ViewPart[];
}

const MAX_PARTS = 32;
const MAX_ROWS = 200;
const MAX_COLUMNS = 12;
const MAX_ITEMS = 200;
const MAX_ACTIONS = 8;

const record = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === "object" && !Array.isArray(value);

/** 정확히 이 열쇠들만 있다. 모르는 열쇠(예: html, src)가 있으면 틀린 view 이다. */
function only(value: Record<string, unknown>, required: readonly string[], optional: readonly string[] = []): boolean {
  const keys = Object.keys(value);
  return required.every((key) => Object.hasOwn(value, key)) && keys.every((key) => required.includes(key) || optional.includes(key));
}

const text = (value: unknown, max: number): value is string => typeof value === "string" && value.length > 0 && value.length <= max;
const cell = (value: unknown): value is string => typeof value === "string" && value.length <= 1_000;
const list = (value: unknown, max: number): value is unknown[] => Array.isArray(value) && value.length > 0 && value.length <= max;

function validAction(value: unknown): value is ViewAction {
  if (!record(value) || !text(value.label, 80)) return false;
  if (value.type === "reply") return only(value, ["type", "id", "label"]) && isAgentAnswerId(value.id);
  if (value.type === "open") return only(value, ["type", "label", "target"]) && typeof value.target === "string" && parseAkraReference(value.target) !== null;
  return false;
}

function validPart(value: unknown): value is ViewPart {
  if (!record(value)) return false;
  switch (value.type) {
    case "text":
      return only(value, ["type", "markdown"]) && text(value.markdown, 8_000);
    case "table":
      return only(value, ["type", "columns", "rows"]) && list(value.columns, MAX_COLUMNS) && value.columns.every(cell)
        && Array.isArray(value.rows) && value.rows.length <= MAX_ROWS
        && value.rows.every((row) => Array.isArray(row) && row.length === (value.columns as unknown[]).length && row.every(cell));
    case "list":
      return only(value, ["type", "items"], ["ordered"]) && list(value.items, MAX_ITEMS) && value.items.every((item) => text(item, 1_000))
        && (value.ordered === undefined || typeof value.ordered === "boolean");
    case "fields":
      return only(value, ["type", "items"]) && list(value.items, 50)
        && value.items.every((item) => record(item) && only(item, ["label", "value"]) && text(item.label, 200) && cell(item.value));
    case "actions":
      return only(value, ["type", "items"]) && list(value.items, MAX_ACTIONS) && value.items.every(validAction);
    default:
      return false;
  }
}

/** 그릴 수 있는 view 만 준다. 틀린 view 는 null 이다: 대화는 그 도구 호출을 보통의 단계 줄로 보인다. */
export function parseAgentView(value: unknown): AgentView | null {
  if (!record(value) || !only(value, ["parts"], ["title"])) return null;
  if (value.title !== undefined && !text(value.title, 200)) return null;
  if (!list(value.parts, MAX_PARTS) || !value.parts.every(validPart)) return null;
  const view = value as unknown as AgentView;
  // 답은 `values.action` 의 id 로만 구분된다. view 전체에서 같은 id 가 두 번 나오면 모델이 어느 버튼인지 모른다.
  const ids = view.parts.flatMap((part) => (part.type === "actions" ? part.items.flatMap((item) => (item.type === "reply" ? [item.id] : [])) : []));
  return new Set(ids).size === ids.length ? view : null;
}
