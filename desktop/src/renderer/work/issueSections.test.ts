import { expect, it } from "vitest";
import { composeBody, sectionStart, splitBody } from "./issueSections";

const SCAFFOLD = "### 현상\n\n\n\n### 확인\n\n- [ ] 다시 해 보았다\n\n### 완료 기준\n\n\n";

it("Gateway 의 첫 본문을 섹션마다 나누고, 합치면 같은 글이 된다", () => {
  // 같은 이름의 확인 칸이 여러 번 요구될 수 있다. 섹션은 하나이다.
  const sections = splitBody(["현상", "확인", "확인", "완료 기준"], SCAFFOLD);
  expect(sections.map(({ label, value }) => [label, value])).toEqual([["현상", ""], ["확인", "- [ ] 다시 해 보았다"], ["완료 기준", ""]]);
  expect(composeBody(sections)).toBe(SCAFFOLD);
});

it("칸의 자리는 합친 본문에서 그 칸의 글이 있는 자리이다", () => {
  const sections = splitBody(["현상", "완료 기준"], "## 현상\n재고가 -1\n## 완료 기준\n하나만 성공\n");
  const body = composeBody(sections);
  sections.forEach(({ value }, index) => expect(body.slice(sectionStart(sections, index)).startsWith(value)).toBe(true));
  const typed = sections.map((section, index) => index === 0 ? { ...section, value: "끝의 빈 줄\n\n" } : section);
  expect(composeBody(typed).slice(sectionStart(typed, 1))).toBe("하나만 성공\n");
});

it("나눌 수 없는 본문은 한 칸이고 그대로 보낸다", () => {
  for (const [labels, body] of [[[], "자유로운 글\n\n"], [["없음"], "## 현상\n글"], [["현상"], "머리말\n## 현상\n글"], [["나중", "먼저"], "## 먼저\n\n## 나중\n"]] as const) {
    const sections = splitBody(labels, body);
    expect(sections).toEqual([{ label: null, head: "", value: body }]);
    expect(composeBody(sections)).toBe(body);
  }
});
