import { describe, expect, it } from "vitest";
import { collectAgentElements, findAgentElement, readFieldValue, redactUrl, SNAPSHOT_TEXT_BUDGET, snapshotLines, valueRevision } from "./collector";

/** main 의 relay 가 받는 답의 최대 길이이다 (`agentUiRelay.ts` 의 `MAX_ANSWER_CHARS`). relay 시험이 같은 값을 고정한다. */
const RELAY_LIMIT = 65_536;

// node 환경의 vitest 에는 DOM 이 없다. 수집기가 쓰는 만큼만 흉내 낸 요소이다.
class FakeElement {
  readonly children: FakeElement[] = [];
  parent: FakeElement | null = null;
  labels: FakeElement[] | null = null;
  value = "";
  checked = false;
  disabled = false;
  placeholder = "";
  type = "";
  ownText = "";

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
    return this.ownText + this.children.map((child) => child.textContent).join("");
  }

  contains(other: FakeElement): boolean {
    for (let node: FakeElement | null = other; node; node = node.parent) if (node === this) return true;
    return false;
  }

  /** `[attr]`, `[a],[b]`, `:disabled` (자신 또는 상위 fieldset) 만 다룬다. */
  matches(selector: string): boolean {
    if (selector === ":disabled") {
      for (let node: FakeElement | null = this; node; node = node.parent) {
        if (node.disabled && (node === this || node.tagName === "fieldset")) return true;
      }
      return false;
    }
    return selector.split(",").some((part) => this.getAttribute(part.trim().slice(1, -1)) !== null);
  }

  closest(selector: string): FakeElement | null {
    for (let node: FakeElement | null = this; node; node = node.parent) if (node.matches(selector)) return node;
    return null;
  }

  querySelectorAll(selector: string): FakeElement[] {
    return this.children.flatMap((child) => [...(child.matches(selector) ? [child] : []), ...child.querySelectorAll(selector)]);
  }
}

const node = (tag: string, attributes: Record<string, string> = {}, set: Partial<FakeElement> = {}): FakeElement =>
  Object.assign(new FakeElement(tag, attributes), set);
const root = (...children: FakeElement[]) => node("body").append(...children) as unknown as ParentNode;

/** surface snapshot 의 잘린 description 줄을 읽는다. */
function cutMarker(lines: readonly string[]): { prefix: string; total: number; offset: number; revision: string } {
  const match = /^ {2}field detail \[textarea\] (".*") cut at (\d+) of (\d+) chars; read the rest with field, offset=(\d+) and revision=(\S+) label=/
    .exec(lines.find((line) => line.startsWith("  field detail")) ?? "");
  expect(match).not.toBeNull();
  return { prefix: JSON.parse(match![1]!) as string, total: Number(match![3]), offset: Number(match![4]), revision: match![5]! };
}

function taskEditor(detail = "짧은 설명"): FakeElement {
  const title = node("input", { "data-agent-field": "title" }, { value: "로그인 실패 시 재시도" });
  title.labels = [node("label", {}, { ownText: "작업 제목" })];
  const description = node("textarea", { "data-agent-field": "detail" }, { value: detail });
  description.labels = [node("label", {}, { ownText: "작업 설명" })];
  const select = node("select", { "data-agent-action": "open-existing", "data-agent-class": "commit" })
    .append(node("option", {}, { ownText: "새 작업 초안" }), node("option", {}, { ownText: "기존 작업 · 완료" }));
  const wrapping = node("label", {}, { ownText: "기존 작업 열기" }).append(select);
  select.labels = [wrapping];
  const save = node("button", { "data-agent-action": "save", "data-agent-class": "commit" }, { ownText: "작업 확정" });
  return node("dialog", { "data-agent-surface": "task-editor" }).append(wrapping, title, description, save);
}

describe("agent element collector (plan 36 §5.3)", () => {
  it("prints the window tree of the task editor: fields with values, buttons with their class", () => {
    expect(snapshotLines(undefined, root(taskEditor()))).toEqual([
      "surface task-editor",
      "  action open-existing [commit] label=\"기존 작업 열기\"",
      "  field title [text] \"로그인 실패 시 재시도\" label=\"작업 제목\"",
      "  field detail [textarea] \"짧은 설명\" label=\"작업 설명\"",
      "  action save [commit]",
    ]);
  });

  it("shows long or multi-line text as a character count unless the surface is asked for", () => {
    const long = "가".repeat(1_204);
    expect(snapshotLines(undefined, root(taskEditor(long)))).toContain("  field detail [textarea] 1,204 chars label=\"작업 설명\"");
    expect(snapshotLines(undefined, root(taskEditor("한 줄\n두 줄")))).toContain("  field detail [textarea] 7 chars label=\"작업 설명\"");
    expect(snapshotLines("task-editor", root(taskEditor(long)))).toContain(`  field detail [textarea] "${long}" label="작업 설명"`);
    expect(snapshotLines("other", root(taskEditor()))).toEqual([]);
  });

  it("skips everything under data-agent-deny, elements outside a surface, and buttons without a class", () => {
    const denied = node("section", { "data-agent-deny": "" }).append(node("input", { "data-agent-field": "policy" }, { value: "never" }));
    const surface = node("div", { "data-agent-surface": "s" }).append(
      denied,
      node("button", { "data-agent-action": "go" }),
      node("button", { "data-agent-action": "maybe", "data-agent-class": "later" }),
      node("button", { "data-agent-action": "tab", "data-agent-class": "local" }),
    );
    const loose = node("input", { "data-agent-field": "loose" }, { value: "x" });
    const deniedSurface = node("div", { "data-agent-surface": "approval", "data-agent-deny": "" })
      .append(node("button", { "data-agent-action": "approve", "data-agent-class": "commit" }));
    expect(collectAgentElements(root(surface, loose, deniedSurface)).map((element) => element.name)).toEqual(["s/tab"]);
    expect(findAgentElement("s/policy", root(surface))).toBeNull();
  });

  it("never exports password or file values, and reports toggles as checked", () => {
    const surface = node("form", { "data-agent-surface": "login" }).append(
      node("input", { "data-agent-field": "secret", "aria-label": "비밀번호" }, { type: "password", value: "hunter2" }),
      node("input", { "data-agent-field": "upload" }, { type: "file", value: "C:\\fakepath\\a.txt" }),
      node("input", { "data-agent-field": "remember" }, { type: "checkbox", checked: true, placeholder: "unused" }),
    );
    const lines = snapshotLines("login", root(surface));
    expect(lines).toEqual([
      "surface login",
      "  field secret [password] hidden label=\"비밀번호\"",
      "  field upload [file] hidden",
      "  field remember [checkbox] checked label=\"unused\"",
    ]);
    expect(lines.join("\n")).not.toContain("hunter2");
    expect(findAgentElement("login/secret", root(surface))).toMatchObject({ secret: true, value: null });
  });

  it("names repeated rows by data-agent-key and reads labels in aria-label, label, placeholder order", () => {
    const row = (key: string) => node("li", { "data-agent-key": key })
      .append(node("input", { "data-agent-field": "text", "aria-label": `기준 ${key}` }, { placeholder: "ignored" }));
    const surface = node("ul", { "data-agent-surface": "criteria" }).append(row("a"), row("b"),
      node("input", { "data-agent-field": "note" }, { placeholder: "메모", disabled: true }));
    expect(collectAgentElements(root(surface)).map((element) => [element.name, element.label, element.disabled])).toEqual([
      ["criteria/text[a]", "기준 a", false],
      ["criteria/text[b]", "기준 b", false],
      ["criteria/note", "메모", true],
    ]);
    expect(snapshotLines(undefined, root(surface))).toContain("  field note [text] \"\" disabled label=\"메모\"");
  });

  it("reports fields of a disabled fieldset as disabled, like the task editor while it reads or saves", () => {
    const fieldset = node("fieldset", {}, { disabled: true }).append(node("input", { "data-agent-field": "title" }, { value: "t" }));
    const surface = node("dialog", { "data-agent-surface": "task-editor" }).append(fieldset,
      node("button", { "data-agent-action": "save", "data-agent-class": "commit" }));
    expect(snapshotLines(undefined, root(surface))).toEqual([
      "surface task-editor",
      "  field title [text] \"t\" disabled",
      "  action save [commit]",
    ]);
  });

  it("keeps a long surface inside the relay limit: other fields stay, the long value is cut and read back in chunks", () => {
    // 따옴표, 줄바꿈, 제어 문자는 JSON 에서 길어진다. 예산은 이스케이프한 길이로 센다.
    const detail = Array.from({ length: 70_000 }, (_, index) => ["가", "\"", "\n", "\u0001", "😀"][index % 5]).join("");
    const tree = root(taskEditor(detail));
    expect(SNAPSHOT_TEXT_BUDGET + 1_024).toBeLessThan(RELAY_LIMIT);
    const lines = snapshotLines("task-editor", tree);
    const text = [`window view=thread thread=${"t".repeat(36)} panel=kernel`, ...lines].join("\n");
    expect(text.length).toBeLessThanOrEqual(RELAY_LIMIT);
    expect(lines).toContain("  field title [text] \"로그인 실패 시 재시도\" label=\"작업 제목\"");
    expect(lines).toContain("  action save [commit]");
    const cut = cutMarker(lines);
    expect(cut.total).toBe(detail.length);
    let read = cut.prefix;
    let offset = cut.offset;
    for (let guard = 0; offset < detail.length && guard < 10; guard += 1) {
      const answer = readFieldValue("task-editor/detail", offset, cut.revision, tree);
      expect(answer?.status).toBe("done");
      const [range, chunk] = answer?.status === "done" ? answer.lines : [];
      expect([`window view=thread thread=t panel=none`, range, chunk].join("\n").length).toBeLessThanOrEqual(RELAY_LIMIT);
      expect(range).toContain(`revision=${cut.revision}`);
      read += JSON.parse(chunk!) as string;
      offset = Number(/(?:next offset=(\d+)|end of value)$/.exec(range!)![1] ?? detail.length);
    }
    expect(read).toBe(detail);
  });

  it("answers stale instead of splicing chunks when the value or the edited item changes between reads", () => {
    const detail = "가".repeat(70_000);
    const editor = taskEditor(detail);
    editor.attributes["data-agent-target"] = "task-a";
    const tree = root(editor);
    const cut = cutMarker(snapshotLines("task-editor", tree));
    const description = editor.children.find((child) => child.attributes["data-agent-field"] === "detail")!;
    // 같은 길이의 중간 수정도 판을 바꾼다.
    description.value = `${detail.slice(0, 35_000)}나${detail.slice(35_001)}`;
    const stale = readFieldValue("task-editor/detail", cut.offset, cut.revision, tree);
    expect(stale).toEqual({ status: "stale", revision: expect.not.stringMatching(cut.revision) });
    // 같은 편집기가 같은 글의 다른 작업을 열어도 판이 바뀐다.
    description.value = detail;
    expect(readFieldValue("task-editor/detail", cut.offset, cut.revision, tree)?.status).toBe("done");
    editor.attributes["data-agent-target"] = "task-b";
    expect(readFieldValue("task-editor/detail", cut.offset, cut.revision, tree)?.status).toBe("stale");
    const fresh = readFieldValue("task-editor/detail", 0, undefined, tree);
    expect(fresh?.status === "done" && fresh.lines[0]).toMatch(/^field task-editor\/detail chars 0\.\.\d+ of 70000 revision=70000-[0-9a-f]{8} target="task-b"; next offset=\d+$/);
    expect(valueRevision(findAgentElement("task-editor/detail", tree)!)).not.toBe(cut.revision);
  });

  it("does not read values that the window hides", () => {
    const surface = node("form", { "data-agent-surface": "login" }).append(
      node("input", { "data-agent-field": "secret" }, { type: "password", value: "hunter2" }),
      node("button", { "data-agent-action": "go", "data-agent-class": "commit" }),
    );
    expect(readFieldValue("login/secret", 0, undefined, root(surface))).toBeNull();
    expect(readFieldValue("login/go", 0, undefined, root(surface))).toBeNull();
    expect(readFieldValue("login/none", 0, undefined, root(surface))).toBeNull();
  });

  it("hides userinfo, query and fragment of a url field but revises over the full value", () => {
    expect(redactUrl("https://user:pass@host.example/path/a?token=secret#frag")).toBe("https://host.example/path/a?… (query hidden)");
    expect(redactUrl("host.example/p#frag")).toBe("host.example/p#… (fragment hidden)");
    expect(redactUrl("user@host.example/p")).toBe("host.example/p");
    expect(redactUrl("host.example/a@b")).toBe("host.example/a@b");
    const address = node("input", { "data-agent-field": "address", "data-agent-redact": "url" },
      { value: "https://u:p@host.example/path?token=secret#frag" });
    const tree = root(node("form", { "data-agent-surface": "browser" }).append(address));
    const lines = [...snapshotLines(undefined, tree), ...snapshotLines("browser", tree)];
    const read = readFieldValue("browser/address", 0, undefined, tree);
    const exported = JSON.stringify({ lines, read });
    expect(exported).toContain("https://host.example/path?… (query hidden)");
    expect(exported).not.toMatch(/secret|frag"|u:p@/);
    const before = valueRevision(findAgentElement("browser/address", tree)!);
    address.value = "https://u:p@host.example/path?token=other#frag";
    expect(valueRevision(findAgentElement("browser/address", tree)!)).not.toBe(before);
  });

  it("returns nothing without a document", () => {
    expect(collectAgentElements(undefined)).toEqual([]);
    expect(snapshotLines()).toEqual([]);
  });
});
