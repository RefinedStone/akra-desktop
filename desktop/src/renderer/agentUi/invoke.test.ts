import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fillField, handleCompositionEnd, handleCompositionStart, setArmedCheck, useAgentFills } from "./fill";
import {
  checkArmed, handleUserChange, handleUserClick, invokeAction, useArmedActions,
} from "./invoke";

// 화면 사건(AU7)은 창의 store 를 쓴다. 여기서는 모델의 누름이 asAgent 안에서 일어나는지만 본다.
const asAgent = vi.hoisted(() => vi.fn(<T>(run: () => T): T => run()));
vi.mock("./screenEvents", () => ({ asAgent }));

// node 환경의 vitest 에는 DOM 이 없다. 누르기가 쓰는 만큼만 흉내 낸 요소이다. `clicks` 는 버튼의 onClick 자리이다.
class FakeElement {
  readonly children: FakeElement[] = [];
  parent: FakeElement | null = null;
  labels: FakeElement[] | null = null;
  value = "";
  checked = false;
  disabled = false;
  type = "";
  clicks = 0;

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

  get parentElement(): FakeElement | null {
    return this.parent;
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

  dispatchEvent(): boolean {
    return true;
  }

  click(): void {
    this.clicks += 1;
  }
}

const node = (tag: string, attributes: Record<string, string> = {}, set: Partial<FakeElement> = {}): FakeElement =>
  Object.assign(new FakeElement(tag, attributes), set);

let title: FakeElement;
let save: FakeElement;
let expand: FakeElement;
let surface: FakeElement;
let root: ParentNode;

beforeEach(() => {
  title = node("input", { "data-agent-field": "title" }, { type: "text", value: "처음 제목" });
  save = node("button", { "data-agent-action": "save", "data-agent-class": "commit" }, { type: "submit" });
  expand = node("summary", { "data-agent-action": "expand", "data-agent-class": "local" });
  const bare = node("button", { "data-agent-action": "bare" });
  const locked = node("button", { "data-agent-action": "locked", "data-agent-class": "local" }, { disabled: true });
  const hidden = node("section", { "data-agent-deny": "" }).append(node("button", { "data-agent-action": "approve", "data-agent-class": "local" }));
  surface = node("dialog", { "data-agent-surface": "task-editor", "data-agent-target": "draft" }).append(title, save, expand, bare, locked, hidden);
  root = node("body").append(surface) as unknown as ParentNode;
  useArmedActions.setState({}, true);
  useAgentFills.setState({}, true);
  asAgent.mockClear();
  // 시험에는 document 가 없다. 채우기의 준비 확인이 이 시험의 root 를 보게 한다.
  setArmedCheck((name) => checkArmed(name, root));
});

afterEach(() => vi.unstubAllGlobals());

const invoke = (action: unknown) => invokeAction({ action }, root);
/** 창에서는 사건이 끝난 뒤에 푼다. 시험은 바로 푼다. */
const now = (run: () => void) => run();

describe("ui_invoke (plan 36 §5.5)", () => {
  it("runs a local button at once as the agent", () => {
    expect(invoke("task-editor/expand").status).toBe("done");
    expect(expand.clicks).toBe(1);
    expect(asAgent).toHaveBeenCalledTimes(1);
    expect(useArmedActions.getState()).toEqual({});
  });

  it("prepares a commit button without pressing it and counts the AI-filled fields", () => {
    fillField({ field: "task-editor/title", value: "AI 제목" }, root);
    const answer = invoke("task-editor/save");
    expect(answer.status).toBe("awaiting_user");
    expect(answer.text).toContain("1 AI-filled field");
    expect(save.clicks).toBe(0);
    expect(asAgent).not.toHaveBeenCalled();
    expect(useArmedActions.getState()["task-editor"]?.action).toBe("task-editor/save");
  });

  it("refuses fills on a prepared surface until the preparation ends", () => {
    invoke("task-editor/save");
    expect(fillField({ field: "task-editor/title", value: "덮기" }, root).status).toBe("armed");
    expect(title.value).toBe("처음 제목");
  });

  it("cancels the preparation when the user changes the surface or the value changes in code", () => {
    invoke("task-editor/save");
    handleUserChange({ target: title as unknown as EventTarget }, now);
    expect(useArmedActions.getState()).toEqual({});

    invoke("task-editor/save");
    title.value = "다른 작업의 제목";
    expect(checkArmed("task-editor", root)).toBe(false);
    expect(useArmedActions.getState()).toEqual({});
  });

  it("cancels the preparation when another item opens in the same editor", () => {
    invoke("task-editor/save");
    surface.attributes["data-agent-target"] = "task-2";
    expect(checkArmed("task-editor", root)).toBe(false);
  });

  it("ends the preparation when the user presses the prepared button", () => {
    invoke("task-editor/save");
    handleUserClick({ target: title as unknown as EventTarget }, root, now);
    expect(useArmedActions.getState()["task-editor"]).toBeDefined();
    handleUserClick({ target: save as unknown as EventTarget }, root, now);
    expect(useArmedActions.getState()).toEqual({});
  });

  it("binds fields of a surface nested inside the prepared one (composer send carries the attachment cards)", () => {
    const feedback = node("textarea", { "data-agent-field": "feedback" }, { type: "textarea", value: "처음 피드백" });
    const card = node("li", { "data-agent-key": "a1" }).append(feedback);
    const send = node("button", { "data-agent-action": "send", "data-agent-class": "commit" });
    const composer = node("div", { "data-agent-surface": "composer", "data-agent-target": "draft-1" })
      .append(node("section", { "data-agent-surface": "attachments", "data-agent-target": "draft-1" }).append(card), send);
    (root as unknown as FakeElement).append(composer);

    expect(invoke("composer/send").status).toBe("awaiting_user");
    expect(fillField({ field: "attachments/feedback[a1]", value: "덮기" }, root).status).toBe("armed");
    expect(feedback.value).toBe("처음 피드백");
    // 안쪽 칸이 코드로 바뀌거나 사용자가 고치면 바깥 준비가 풀린다.
    feedback.value = "바뀐 피드백";
    expect(checkArmed("composer", root)).toBe(false);
    invoke("composer/send");
    handleUserChange({ target: feedback as unknown as EventTarget }, now);
    expect(useArmedActions.getState()).toEqual({});
  });

  it("refuses rearming and local invocation while a focused field is composing", () => {
    vi.stubGlobal("document", { activeElement: title });
    expect(invoke("task-editor/save").status).toBe("awaiting_user");
    handleCompositionStart({ target: title as unknown as EventTarget });
    expect(checkArmed("task-editor", root)).toBe(false);
    expect(invoke("task-editor/save").status).toBe("user_editing");
    expect(invoke("task-editor/expand").status).toBe("user_editing");
    expect(expand.clicks).toBe(0);
    expect(useArmedActions.getState()).toEqual({});
    handleCompositionEnd({ target: title as unknown as EventTarget });
    expect(invoke("task-editor/save").status).toBe("awaiting_user");
  });

  it("denies unknown, class-less, disabled and denied-area buttons and fields", () => {
    for (const action of ["task-editor/nope", "task-editor/bare", "task-editor/approve", "task-editor/title", 3]) {
      expect(invoke(action).status).toBe("denied");
    }
    expect(invoke("task-editor/locked")).toEqual({ status: "denied", text: "The button is disabled." });
  });
});
