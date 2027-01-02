import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const RENDERER = join(import.meta.dirname, "../src/renderer");
/** 안에 아이콘만 있는 단추이다. 첫 묶음이 속성이다. */
const ICON_ONLY = /<button\b((?:(?!<\/button>)[\s\S])*?)>\s*<Icon\b[^>]*\/>\s*<\/button>/g;

describe("icon buttons", () => {
  it("say what they do when the pointer rests on them", () => {
    const sources = readdirSync(RENDERER, { recursive: true, encoding: "utf8" }).filter((name) => name.endsWith(".tsx") && !name.startsWith("blueprint"));
    const buttons = sources.flatMap((name) => [...readFileSync(join(RENDERER, name), "utf8").matchAll(ICON_ONLY)].map((match) => ({ name, attributes: match[1]! })));
    expect(buttons.length).toBeGreaterThan(20);
    expect(buttons.filter(({ attributes }) => !attributes.includes("title=")).map(({ name, attributes }) => `${name}: ${attributes.trim().slice(0, 300)}`)).toEqual([]);
  });
});
