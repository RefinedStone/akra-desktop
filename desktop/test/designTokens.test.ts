// 디자인 토큰의 두 규칙을 확인한다: CSS 는 정의한 토큰만 쓰고, 글자 색은 놓이는 바탕에서 대비 4.5 이상이다 (WCAG AA).
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

const RENDERER = join(import.meta.dirname, "../src/renderer");
const files = readdirSync(RENDERER, { recursive: true, encoding: "utf8" }).filter((path) => /\.(css|tsx?)$/.test(path));
const read = (path: string) => readFileSync(join(RENDERER, path), "utf8");
const tokensCss = read("design/tokens.css");

type Rgb = readonly [number, number, number];

function tokens(theme: "light" | "dark"): Map<string, string> {
  const start = theme === "light" ? 0 : tokensCss.indexOf(':root[data-theme="dark"]');
  const block = tokensCss.slice(start, tokensCss.indexOf("\n}", start));
  return new Map([...block.matchAll(/(--[a-z0-9-]+):\s*([^;]+);/g)].map((match) => [match[1]!, match[2]!]));
}

function parse(value: string): { rgb: Rgb; alpha: number } {
  const hex = /^#([0-9a-f]{6})$/.exec(value)?.[1];
  const parts = hex ? [0, 2, 4].map((at) => parseInt(hex.slice(at, at + 2), 16)) : value.match(/[\d.]+/g)!.map(Number);
  return { rgb: [parts[0]!, parts[1]!, parts[2]!], alpha: parts[3] ?? 1 };
}

const over = (top: string, below: Rgb): Rgb => {
  const { rgb, alpha } = parse(top);
  return [0, 1, 2].map((index) => rgb[index]! * alpha + below[index]! * (1 - alpha)) as unknown as Rgb;
};

function luminance(rgb: Rgb): number {
  const [r, g, b] = rgb.map((value) => (value / 255 <= 0.03928 ? value / 255 / 12.92 : ((value / 255 + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
}

function contrast(first: Rgb, second: Rgb): number {
  const [low, high] = [luminance(first), luminance(second)].sort((left, right) => left - right);
  return (high! + 0.05) / (low! + 0.05);
}

describe("design tokens", () => {
  it("uses only custom properties that the renderer defines", () => {
    const defined = new Set(files.flatMap((path) => [...read(path).matchAll(/(--[a-z0-9-]+)["'\]]*\s*:/g)].map((match) => match[1])));
    const unknown = files.filter((path) => path.endsWith(".css")).flatMap((path) =>
      [...read(path).matchAll(/var\((--[a-z0-9-]+)/g)].filter((match) => !defined.has(match[1])).map((match) => `${path}: ${match[1]}`));
    expect(unknown).toEqual([]);
  });

  it.each(["light", "dark"] as const)("keeps text readable in the %s theme", (theme) => {
    const values = tokens(theme);
    const value = (name: string) => values.get(name)!;
    const solid = ["--bg", "--bg-sidebar", "--bg-elevated"].map((name) => [name, parse(value(name)).rgb] as const);
    const low: string[] = [];
    const check = (text: string, where: string, background: Rgb) => {
      const ratio = contrast(parse(value(text)).rgb, background);
      if (ratio < 4.5) low.push(`${text} on ${where}: ${ratio.toFixed(2)}`);
    };
    for (const [name, background] of solid) {
      for (const text of ["--text", "--text-2", "--text-3"]) {
        check(text, name, background);
        check(text, `${name} + --bg-active`, over(value("--bg-active"), background));
      }
      for (const [text, tint] of [["--ok", "--add-bg"], ["--warn", "--warn-bg"], ["--bad", "--bad-bg"]] as const) {
        check(text, name, background);
        check(text, `${name} + ${tint}`, over(value(tint), background));
      }
    }
    expect(low).toEqual([]);
  });
});
