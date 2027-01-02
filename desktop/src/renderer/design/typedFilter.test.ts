import { expect, it } from "vitest";

import { typedFilter } from "./typedFilter";

const names = ["터미널 열기", "설정", "글자 크기", "값 확인", "과제", "Git graph"];
const find = (query: string, items: readonly string[] = names) => typedFilter(items, query, (name) => name.toLowerCase().includes(query.trim().toLowerCase()), (name) => name);

it("keeps the entry at every key of a Korean word", () => {
  for (const [stages, name] of [
    [["ㅌ", "터", "텀", "터미", "터민", "터미너", "터미널"], "터미널 열기"],
    [["ㅅ", "서", "설", "설ㅈ", "설저", "설정"], "설정"],
    [["글ㅈ", "글자", "글자 ㅋ", "글자 크", "글자 크기"], "글자 크기"],
    [["가", "갑", "값"], "값 확인"],
    [["고", "과", "괒", "과제"], "과제"],
  ] as const) for (const query of stages) expect([query, find(query).includes(name)]).toEqual([query, true]);
});

it("adds nothing when an entry matches, and nothing to other text", () => {
  expect(find("설", ["서류", "설정"])).toEqual(["설정"]);
  expect(find("없는말")).toEqual([]);
  expect(find("graphx")).toEqual([]);
  // 다 친 앞 글자는 그대로 있어야 한다.
  expect(find("서정")).toEqual([]);
});
