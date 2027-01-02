import { expect, it } from "vitest";
import { addMissingSections, composeBody, sectionStart, splitBody, splitExisting, templateChanged } from "./issueSections";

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

it("지금 칸으로 고칠 수 없는 오류만 템플릿이 바뀐 것으로 본다", () => {
  const inputs = [{ label: "심각도", kind: "dropdown", options: ["low", "high"] }];
  const sections = (value: string) => splitBody(["심각도", "현상"], `### 심각도\n\n${value}\n\n### 현상\n\n\n`);
  const invalid = [{ field: "template_field", label: "심각도", kind: "invalid_format" }] as const;
  expect(templateChanged(sections("low"), inputs, invalid)).toBe(true);
  expect(templateChanged(sections("low"), inputs, [{ field: "required_section", label: "완료 기준", kind: "missing" }])).toBe(true);
  expect(templateChanged(sections(""), inputs, [{ field: "template_field", label: "심각도", kind: "empty" }, { field: "title", label: null, kind: "empty" }])).toBe(false);
  expect(templateChanged(splitBody([], "글"), [], [{ field: "required_section", label: "완료 기준", kind: "missing" }])).toBe(false);
});

it("다시 읽은 템플릿의 새 섹션은 끝에 더해서 있던 글의 자리가 바뀌지 않는다", () => {
  const before = splitBody(["현상"], "### 현상\n\n재고가 -1\n");
  const after = addMissingSections(before, splitBody(["완료 기준", "현상"], "### 완료 기준\n\n\n\n### 현상\n\n\n"));
  expect(after.map(({ label, value }) => [label, value])).toEqual([["현상", "재고가 -1"], ["완료 기준", ""]]);
  expect(sectionStart(after, 0)).toBe(sectionStart(before, 0));
});

it("이미 있는 본문은 합친 글이 원문과 같을 때만 나눈다", () => {
  const inputs = [{ label: "버전", kind: "input", options: [] }];
  const labels = (body: string) => splitExisting(inputs, ["현상"], body).map(({ label }) => label);
  expect(labels("### 버전\n\n1.2\n\n### 현상\n\n재고가 -1")).toEqual(["버전", "현상"]);
  // 제목 바로 다음 줄의 글, 셋 이상의 빈 줄, 한 줄 칸의 여러 줄은 나누면 글이 바뀐다.
  for (const body of ["### 버전\n1.2\n### 현상\n재고가 -1", "### 버전\n\n1.2\n\n\n\n### 현상\n\n재고가 -1", "### 버전\n\n1.2\n1.3\n\n### 현상\n\n재고가 -1"]) {
    expect(labels(body)).toEqual([null]);
    expect(composeBody(splitExisting(inputs, ["현상"], body))).toBe(body);
  }
});
