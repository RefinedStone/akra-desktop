import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { findAgentElement, SNAPSHOT_TEXT_BUDGET, valueRevision } from "./collector";
import {
  checkFillMark, fillField, handleCompositionStart, handleCompositionEnd, handleUserInput, isAgentFilling, setArmedCheck, undoFill, useAgentFills, USER_EDITING_MS,
} from "./fill";

// node 환경의 vitest 에는 DOM 이 없다. 채우기가 쓰는 만큼만 흉내 낸 요소이다. `listeners` 는 React 의 onChange 자리이다.
class FakeElement {
  readonly children: FakeElement[] = [];
  parent: FakeElement | null = null;
  labels: FakeElement[] | null = null;
  value = "";
  checked = false;
  disabled = false;
  readOnly = false;
  maxLength = -1;
  multiple = false;
  type = "";
  options: { value: string }[] = [];
  readonly events: { type: string; filling: boolean }[] = [];
  readonly listeners: ((type: string) => void)[] = [];

  constructor(readonly tagName: string, readonly attributes: Record<string, string> = {}) {}

  append(...children: FakeElement[]): this {
    for (const child of children) {
      child.parent = this;
      this.children.push(child);
    }
    return this;
  }

  getAttribute(name: string): string | null {
    return this.attributes[name] ?? null;
  }

  get textContent(): string {
    return "";
  }

  contains(other: FakeElement): boolean {
    for (let node: FakeElement | null = other; node; node = node.parent) if (node === this) return true;
    return false;
  }

  matches(selector: string): boolean {
    if (selector === ":disabled") return this.disabled;
    return selector.split(",").some((part) => this.getAttribute(part.trim().slice(1, -1)) !== null);
  }

  closest(selector: string): FakeElement | null {
    for (let node: FakeElement | null = this; node; node = node.parent) if (node.matches(selector)) return node;
    return null;
  }

  querySelectorAll(selector: string): FakeElement[] {
    return this.children.flatMap((child) => [...(child.matches(selector) ? [child] : []), ...child.querySelectorAll(selector)]);
  }

  dispatchEvent(event: Event): boolean {
    this.events.push({ type: event.type, filling: isAgentFilling() });
    for (const listener of this.listeners) listener(event.type);
    return true;
  }

  click(): void {
    this.checked = this.type === "radio" ? true : !this.checked;
    this.dispatchEvent(new Event("click"));
  }
}

const node = (tag: string, attributes: Record<string, string> = {}, set: Partial<FakeElement> = {}): FakeElement =>
  Object.assign(new FakeElement(tag, attributes), set);

let title: FakeElement;
let detail: FakeElement;
let essential: FakeElement;
let recipe: FakeElement;
let secret: FakeElement;
let locked: FakeElement;
let surface: FakeElement;
let root: ParentNode;
/** onChange 가 본 값이다. React 의 상태 자리이다. */
let state: Record<string, string>;

beforeEach(() => {
  state = {};
  title = node("input", { "data-agent-field": "title" }, { type: "text", value: "처음 제목" });
  detail = node("textarea", { "data-agent-field": "detail" }, { value: "첫 줄" });
  essential = node("input", { "data-agent-field": "essential" }, { type: "checkbox", checked: true });
  recipe = node("select", { "data-agent-field": "recipe" }, { value: "", options: [{ value: "" }, { value: "git_diff_check_v1" }] });
  secret = node("input", { "data-agent-field": "secret" }, { type: "password", value: "hunter2" });
  locked = node("input", { "data-agent-field": "locked" }, { type: "text", disabled: true });
  for (const [name, element] of Object.entries({ title, detail, essential, recipe })) {
    element.listeners.push(() => { state[name] = element.type === "checkbox" ? String(element.checked) : element.value; });
  }
  const row = node("div", { "data-agent-key": "c1" }).append(essential, recipe);
  const denied = node("section", { "data-agent-deny": "" }).append(node("input", { "data-agent-field": "policy" }, { type: "text" }));
  surface = node("dialog", { "data-agent-surface": "task-editor", "data-agent-target": "draft" }).append(title, detail, row, secret, locked, denied);
  root = node("body").append(surface) as unknown as ParentNode;
  useAgentFills.setState({}, true);
  setArmedCheck(() => false);
});

afterEach(() => vi.unstubAllGlobals());

const fill = (args: Record<string, unknown>, now?: number) => fillField(args, root, now);
/** 지금 칸의 판이다 (#3186 과 같은 `valueRevision`). */
const rev = (name: string) => valueRevision(findAgentElement(name, root)!);

describe("ui_fill (plan 36 §5.4)", () => {
  it("fills text through the native setter and an input event that the component sees, and marks the field", () => {
    expect(fill({ field: "task-editor/title", value: "로그인 실패 시 재시도" }))
      .toEqual({ status: "done", text: `field task-editor/title "로그인 실패 시 재시도" revision=${rev("task-editor/title")}` });
    expect(state.title).toBe("로그인 실패 시 재시도");
    expect(title.events).toEqual([{ type: "input", filling: true }]);
    expect(useAgentFills.getState())
      .toEqual({ "task-editor/title": { previous: "처음 제목", filled: "로그인 실패 시 재시도", revision: rev("task-editor/title") } });
    expect(isAgentFilling()).toBe(false);
  });

  it("appends to text in pieces and keeps the value before the first fill for undo", () => {
    // React 는 이산 사건 안에서 표시의 effect(checkFillMark)를 바로 돌린다. 그때 표시를 지우면 안 된다.
    detail.listeners.push(() => checkFillMark("task-editor/detail", root));
    fill({ field: "task-editor/detail", value: "\n둘째 줄", mode: "append" });
    fill({ field: "task-editor/detail", value: "\n셋째 줄", mode: "append" });
    expect(detail.value).toBe("첫 줄\n둘째 줄\n셋째 줄");
    expect(useAgentFills.getState()["task-editor/detail"])
      .toEqual({ previous: "첫 줄", filled: "첫 줄\n둘째 줄\n셋째 줄", revision: rev("task-editor/detail") });
    undoFill("task-editor/detail", root);
    expect(state.detail).toBe("첫 줄");
    expect(useAgentFills.getState()).toEqual({});
  });

  it("clicks a checkbox only when the state differs and changes a select with a change event", () => {
    expect(fill({ field: "task-editor/essential[c1]", value: "checked" }).status).toBe("done");
    expect(essential.events).toEqual([]);
    expect(fill({ field: "task-editor/essential[c1]", value: "unchecked" }).text).toBe(`field task-editor/essential[c1] unchecked revision=${rev("task-editor/essential[c1]")}`);
    expect(state.essential).toBe("false");
    expect(fill({ field: "task-editor/recipe[c1]", value: "git_diff_check_v1" }).status).toBe("done");
    expect(recipe.events).toEqual([{ type: "change", filling: true }]);
    expect(state.recipe).toBe("git_diff_check_v1");
    expect(fill({ field: "task-editor/recipe[c1]", value: "rm -rf" })).toMatchObject({ status: "denied" });
    expect(fill({ field: "task-editor/essential[c1]", value: "yes" })).toMatchObject({ status: "denied" });
    expect(fill({ field: "task-editor/recipe[c1]", value: "x", mode: "append" })).toMatchObject({ status: "denied" });
  });

  it("answers stale with the current value when expected differs, and changes nothing", () => {
    expect(fill({ field: "task-editor/title", value: "새 제목", expected: "옛 제목" }))
      .toEqual({ status: "stale", text: `The field changed (revision now ${rev("task-editor/title")}). Current value: "처음 제목"` });
    expect(title.value).toBe("처음 제목");
    expect(fill({ field: "task-editor/essential[c1]", value: "unchecked", expected: "checked" }).status).toBe("done");
  });

  it("never answers the hidden part of a url field, compares expected with what the model read, and undoes to the full value", () => {
    const address = node("input", { "data-agent-field": "address", "data-agent-redact": "url" },
      { type: "text", value: "https://host.example/p?token=secret#frag" });
    surface.append(address);
    const stale = fill({ field: "task-editor/address", value: "https://other.example/", expected: "https://host.example/old" });
    expect(stale.status).toBe("stale");
    expect(stale.text).toContain("https://host.example/p?… (query hidden)");
    const done = fill({ field: "task-editor/address", value: "https://other.example/q?code=abc", expected: "https://host.example/p?… (query hidden)" });
    expect(done.status).toBe("done");
    expect(JSON.stringify([stale, done])).not.toMatch(/secret|code=abc/);
    undoFill("task-editor/address", root);
    expect(address.value).toBe("https://host.example/p?token=secret#frag");
  });

  it("refuses while the user types in the focused field, and allows it after the quiet time", () => {
    vi.stubGlobal("document", { activeElement: title });
    handleUserInput({ target: title as unknown as EventTarget }, 1_000);
    expect(fill({ field: "task-editor/title", value: "덮기" }, 1_000 + USER_EDITING_MS - 1)).toMatchObject({ status: "user_editing" });
    expect(fill({ field: "task-editor/detail", value: "다른 칸" }, 1_000).status).toBe("done");
    expect(fill({ field: "task-editor/title", value: "덮기" }, 1_000 + USER_EDITING_MS).status).toBe("done");
  });

  it("protects a focused IME composition even after the quiet timeout, then restores the normal guard", () => {
    vi.stubGlobal("document", { activeElement: title });
    handleCompositionStart({ target: title as unknown as EventTarget }, 1_000);
    expect(fill({ field: "task-editor/title", value: "덮기" }, 100_000).status).toBe("user_editing");
    expect(title.events).toEqual([]);
    expect(fill({ field: "task-editor/detail", value: "다른 칸" }, 100_000).status).toBe("done");
    useAgentFills.setState({}, true);
    handleCompositionEnd({ target: title as unknown as EventTarget }, 100_000);
    expect(fill({ field: "task-editor/title", value: "덮기" }, 100_001).status).toBe("user_editing");
    expect(fill({ field: "task-editor/title", value: "새 제목" }, 100_000 + USER_EDITING_MS).status).toBe("done");
  });

  it("drops the AI mark when the user edits the field", () => {
    vi.stubGlobal("document", { activeElement: null, querySelectorAll: (selector: string) => (root as unknown as FakeElement).querySelectorAll(selector) });
    fill({ field: "task-editor/title", value: "AI 제목" });
    handleUserInput({ target: title as unknown as EventTarget });
    expect(useAgentFills.getState()).toEqual({});
  });

  it("denies secret, disabled, denied-subtree and unknown fields, and armed surfaces answer armed", () => {
    expect(fill({ field: "task-editor/secret", value: "x" })).toMatchObject({ status: "denied" });
    expect(secret.value).toBe("hunter2");
    expect(fill({ field: "task-editor/locked", value: "x" })).toMatchObject({ status: "denied" });
    expect(fill({ field: "task-editor/policy", value: "x" })).toMatchObject({ status: "denied" });
    expect(fill({ field: "task-editor/nothing", value: "x" })).toMatchObject({ status: "denied" });
    expect(fill({ field: "task-editor/title", value: "x", mode: "prepend" })).toMatchObject({ status: "denied" });
    setArmedCheck((surface) => surface === "task-editor");
    expect(fill({ field: "task-editor/title", value: "x" })).toMatchObject({ status: "armed" });
    expect(title.value).toBe("처음 제목");
  });

  it("compares long values by revision and keeps an escape-heavy stale answer inside the relay limit", () => {
    const appended = fill({ field: "task-editor/detail", value: "\n둘째 줄", mode: "append" });
    const revision = /revision=(\S+)$/.exec(appended.text)![1]!;
    expect(revision).toBe(rev("task-editor/detail"));
    expect(fill({ field: "task-editor/detail", value: "\n셋째 줄", mode: "append", expected_revision: revision }).status).toBe("done");
    expect(fill({ field: "task-editor/detail", value: "x", mode: "append", expected_revision: revision }))
      .toMatchObject({ status: "stale", text: expect.stringContaining(`revision now ${rev("task-editor/detail")}`) });
    // 같은 값이라도 편집기가 다른 대상을 열면 판이 다르다.
    const now = rev("task-editor/detail");
    surface.attributes["data-agent-target"] = "task-b";
    expect(fill({ field: "task-editor/detail", value: "x", expected_revision: now }).status).toBe("stale");
    // 줄바꿈 32,768개는 원문으로는 32,768자이지만 JSON 으로는 65,538자이다. 답은 예산 안의 앞부분과 #3186 의 잘림 표시를 싣는다.
    detail.value = "\n".repeat(32_768);
    const stale = fill({ field: "task-editor/detail", value: "x", expected: "다른 값" });
    expect(JSON.stringify(detail.value).length).toBeGreaterThan(SNAPSHOT_TEXT_BUDGET);
    expect(stale.status).toBe("stale");
    expect(stale.text.length).toBeLessThanOrEqual(65_536);
    const cut = / cut at (\d+) of 32768 chars; read the rest with field, offset=(\d+) and revision=(\S+)$/.exec(stale.text);
    expect(cut?.[1]).toBe(cut?.[2]);
    expect(cut?.[3]).toBe(rev("task-editor/detail"));
    expect(stale.text.startsWith(`The field changed (revision now ${rev("task-editor/detail")}). Current value: "`)).toBe(true);
    expect(detail.value).toBe("\n".repeat(32_768));
  });

  it("never lets undo write into another task: a changed value or a new edit target drops the mark", () => {
    // 작업 A 의 제목을 채운 뒤 사용자가 작업 B 를 연다. 편집기는 값만 바꾸고 표시는 남아 있다.
    fill({ field: "task-editor/title", value: "A 의 AI 제목" });
    title.value = "B 작업 제목";
    undoFill("task-editor/title", root);
    expect(title.value).toBe("B 작업 제목");
    // 표시가 그릴 때 값이 다르면 표시를 지운다.
    fill({ field: "task-editor/title", value: "A 의 AI 제목" });
    title.value = "B 작업 제목";
    checkFillMark("task-editor/title", root);
    expect(useAgentFills.getState()).toEqual({});
    // B 의 값이 우연히 같아도 편집 대상(data-agent-target)이 바뀌면 표시를 지우고 되돌리기는 아무것도 넣지 않는다.
    fill({ field: "task-editor/title", value: "같은 제목" });
    surface.attributes["data-agent-target"] = "task-b";
    undoFill("task-editor/title", root);
    expect(title.value).toBe("같은 제목");
    surface.attributes["data-agent-target"] = "draft";
    fill({ field: "task-editor/title", value: "같은 제목" });
    surface.attributes["data-agent-target"] = "task-b";
    checkFillMark("task-editor/title", root);
    expect(useAgentFills.getState()).toEqual({});
    // B 에서 새로 채우면 A 의 처음 값을 이어받지 않는다.
    surface.attributes["data-agent-target"] = "task-a";
    fill({ field: "task-editor/title", value: "A 제목" });
    surface.attributes["data-agent-target"] = "task-b";
    title.value = "B 처음 제목";
    fill({ field: "task-editor/title", value: "B 의 AI 제목" });
    expect(useAgentFills.getState()["task-editor/title"]?.previous).toBe("B 처음 제목");
  });

  it("rejects a stale checkbox revision after the user changes its checked state", () => {
    const name = "task-editor/essential[c1]";
    const before = rev(name);
    essential.checked = false;
    expect(rev(name)).not.toBe(before);
    expect(fill({ field: name, value: "checked", expected_revision: before }).status).toBe("stale");
    expect(essential.checked).toBe(false);
    expect(essential.events).toEqual([]);
  });

  it("never undoes an AI edit after a field becomes readonly or secret", () => {
    fill({ field: "task-editor/title", value: "AI 제목" });
    title.readOnly = true;
    undoFill("task-editor/title", root);
    expect(title.value).toBe("AI 제목");
    expect(title.events).toHaveLength(1);
    expect(useAgentFills.getState()).toEqual({});
    title.readOnly = false;
    fill({ field: "task-editor/title", value: "새 AI 제목" });
    title.type = "password";
    undoFill("task-editor/title", root);
    expect(title.value).toBe("새 AI 제목");
    expect(title.events).toHaveLength(2);
  });

  it("retains an undo record until a temporarily missing select option returns", () => {
    const name = "task-editor/recipe[c1]";
    expect(fill({ field: name, value: "git_diff_check_v1" }).status).toBe("done");
    const mark = useAgentFills.getState()[name];
    recipe.options = [{ value: "git_diff_check_v1" }];
    undoFill(name, root);
    expect(recipe.value).toBe("git_diff_check_v1");
    expect(recipe.events).toHaveLength(1);
    expect(useAgentFills.getState()[name]).toEqual(mark);
    checkFillMark(name, root);
    expect(useAgentFills.getState()[name]).toEqual(mark);
    recipe.options.push({ value: "" });
    undoFill(name, root);
    expect(recipe.value).toBe("");
    expect(state.recipe).toBe("");
    expect(useAgentFills.getState()[name]).toBeUndefined();
  });

  it("invalidates the revision when a field changes type with an identical value", () => {
    const name = "task-editor/title";
    expect(fill({ field: name, value: "same" }).status).toBe("done");
    const revision = rev(name);
    title.type = "search";
    expect(rev(name)).not.toBe(revision);
    expect(fill({ field: name, value: "new", expected_revision: revision }).status).toBe("stale");
    undoFill(name, root);
    expect(title.value).toBe("same");
    expect(useAgentFills.getState()[name]).toBeUndefined();
  });

  it("checks the secret guard even with a matching mark and revision", () => {
    const name = "task-editor/secret";
    useAgentFills.setState({ [name]: { previous: "must-not-write", filled: "", revision: rev(name) } });
    undoFill(name, root);
    expect(secret.value).toBe("hunter2");
    expect(secret.events).toEqual([]);
    expect(useAgentFills.getState()[name]).toBeUndefined();
  });

  it("does not undo a disabled field and restores a checkbox with a fresh revision", () => {
    const name = "task-editor/essential[c1]";
    const before = rev(name);
    expect(fill({ field: name, value: "unchecked" }).status).toBe("done");
    const after = rev(name);
    expect(after).not.toBe(before);
    undoFill(name, root);
    expect(essential.checked).toBe(true);
    expect(rev(name)).toBe(before);
    expect(fill({ field: name, value: "unchecked", expected_revision: after }).status).toBe("stale");
    expect(fill({ field: name, value: "unchecked" }).status).toBe("done");
    essential.disabled = true;
    undoFill(name, root);
    expect(essential.checked).toBe(false);
    expect(useAgentFills.getState()[name]).toBeUndefined();
  });

  it("respects the field's maxlength", () => {
    title.maxLength = 3;
    expect(fill({ field: "task-editor/title", value: "네 글자다" })).toMatchObject({ status: "denied" });
    expect(fill({ field: "task-editor/title", value: "세글자" }).status).toBe("done");
  });
});
