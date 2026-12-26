import { expect, it } from "vitest";

import { InsertedText } from "../src/renderer/conversation/insertedText";

it("takes back what the app put into the input, one step at a time", () => {
  const input = new InsertedText("");
  input.typed("read ");
  input.shown("read ");
  input.shown("read src/a.ts ");
  input.shown("read src/a.ts > quote");
  // 넣은 뒤에 친 글은 브라우저가 되돌린다.
  input.typed("read src/a.ts > quote!");
  expect(input.undo("read src/a.ts > quote!")).toBeNull();
  input.typed("read src/a.ts > quote");
  expect(input.undo("read src/a.ts > quote")).toBe("read src/a.ts ");
  input.shown("read src/a.ts ");
  expect(input.undo("read src/a.ts ")).toBe("read ");
  expect(input.undo("read ")).toBeNull();
  expect(input.redo("read ")).toBe("read src/a.ts ");
  expect(input.redo("read src/a.ts ")).toBe("read src/a.ts > quote");
  expect(input.redo("read src/a.ts > quote")).toBeNull();
});

it("does not bring a sent message back", () => {
  const input = new InsertedText("");
  input.shown("> quote");
  input.shown("");
  expect(input.undo("")).toBeNull();
});
