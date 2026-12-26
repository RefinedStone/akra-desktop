import { expect, it } from "vitest";

import { InsertedText } from "../src/renderer/conversation/insertedText";

it("takes back what the app put into the input, one step at a time", () => {
  const input = new InsertedText("");
  input.typed("read ", false);
  input.shown("read ");
  input.shown("read src/a.ts ");
  input.shown("read src/a.ts > quote");
  // 넣은 뒤에 친 글은 브라우저가 되돌린다.
  input.typed("read src/a.ts > quote!", false);
  expect(input.undo("read src/a.ts > quote!")).toBeNull();
  input.typed("read src/a.ts > quote", true);
  expect(input.undo("read src/a.ts > quote")).toBe("read src/a.ts ");
  input.shown("read src/a.ts ");
  expect(input.undo("read src/a.ts ")).toBe("read ");
  expect(input.undo("read ")).toBeNull();
  expect(input.redo("read ")).toBe("read src/a.ts ");
  expect(input.redo("read src/a.ts ")).toBe("read src/a.ts > quote");
  // 되돌리기로 사라졌던 뒤에 친 글도 이어서 다시 넣는다.
  expect(input.redo("read src/a.ts > quote")).toBe("read src/a.ts > quote!");
  expect(input.redo("read src/a.ts > quote!")).toBeNull();
  expect(input.undo("read src/a.ts > quote!")).toBe("read src/a.ts > quote");
});

it("forgets the undone text once the person writes something new", () => {
  const input = new InsertedText("a");
  input.shown("a > quote");
  expect(input.undo("a > quote")).toBe("a");
  input.typed("ab", false);
  input.typed("a", true);
  expect(input.redo("a")).toBeNull();
});

it("does not bring a sent message back", () => {
  const input = new InsertedText("");
  input.shown("> quote");
  input.shown("");
  expect(input.undo("")).toBeNull();
});
