import type { IssueDraftTemplate, IssueDraftValidationError } from "./issueDraft";

// 새 이슈의 본문을 템플릿의 섹션마다 한 칸으로 나누고 다시 합친다 (plan 55). 칸의 경계는 화면의 상태가 가진다. 그래서 글 안에 같은 제목을
// 써도 칸이 섞이지 않는다.

export interface IssueSection {
  /** 섹션의 이름이다. 나눌 수 없는 본문은 null 이고 한 칸이다. */
  label: string | null;
  /** 제목 줄과 그 다음의 빈 줄이다. */
  head: string;
  value: string;
}

const GAP = "\n\n";

/** Gateway 가 준 첫 본문을 나눈다. 요구된 섹션이 순서대로 있지 않으면 본문 전체가 한 칸이다. */
export function splitBody(labels: readonly string[], body: string): IssueSection[] {
  const lines = body.split("\n");
  const unique = [...new Set(labels.map((label) => label.trim()))];
  let from = 0;
  const heads = unique.map((label) => {
    const at = lines.findIndex((line, index) => index >= from && /^#{1,6} /.test(line) && line.replace(/^#+/, "").trim() === label);
    from = at + 1;
    return at;
  });
  if (heads.length === 0 || heads.includes(-1) || lines.slice(0, heads[0]).some((line) => line.trim())) return oneField(body);
  return unique.map((label, index) => ({
    label,
    head: lines[heads[index]!] + GAP,
    value: lines.slice(heads[index]! + 1, heads[index + 1]).join("\n").replace(/^\n+|\n+$/g, ""),
  }));
}

/** 이미 있는 이슈의 본문을 나눈다. 합친 글이 원문과 다르거나 한 줄 칸에 여러 줄이 있으면 나누지 않는다. 고치지 않은 글이 바뀌면 안 된다. */
export function splitExisting(inputs: IssueDraftTemplate["requiredInputs"], requiredSections: readonly string[], body: string): IssueSection[] {
  const sections = splitBody([...inputs.map((input) => input.label), ...requiredSections], body);
  const oneLine = new Set(inputs.filter(({ kind }) => kind === "input" || kind === "dropdown").map(({ label }) => label.trim()));
  const same = composeBody(sections).trimEnd() === body.trimEnd() && !sections.some(({ label, value }) => label !== null && oneLine.has(label) && value.includes("\n"));
  return same ? sections : oneField(body);
}

export const oneField = (body: string): IssueSection[] => [{ label: null, head: "", value: body }];

export function composeBody(sections: readonly IssueSection[]): string {
  if (sections[0]?.label === null) return sections[0].value;
  return sections.map(({ head, value }) => head + value).join(GAP) + "\n";
}

/** 다시 읽은 템플릿에만 있는 섹션을 끝에 더한다. 있던 글과 그 자리는 그대로이다. 한 칸인 본문은 사용자가 직접 고친다. */
export function addMissingSections(sections: readonly IssueSection[], current: readonly IssueSection[]): IssueSection[] {
  if (sections[0]?.label === null) return [...sections];
  return [...sections, ...current.filter(({ label }) => label !== null && !sections.some((section) => section.label === label))];
}

/** 지금 칸으로는 고칠 수 없는 오류가 있는지이다. 쓰는 동안 템플릿이나 정책이 바뀐 것이다: 칸이 없거나, 고른 값이 더는 선택지가 아니다. */
export function templateChanged(sections: readonly IssueSection[], inputs: IssueDraftTemplate["requiredInputs"], errors: readonly IssueDraftValidationError[]): boolean {
  if (sections[0]?.label === null) return false;
  return errors.some(({ field, kind, label }) => {
    if (field === "title" || field === "code_validator") return false;
    const section = sections.find((each) => each.label === label?.trim());
    const options = inputs.find((input) => input.kind === "dropdown" && input.label.trim() === section?.label)?.options;
    return !section || (kind === "invalid_format" && Boolean(options?.includes(section.value)));
  });
}

/** 그 칸의 글이 본문에서 시작하는 자리이다. */
export function sectionStart(sections: readonly IssueSection[], index: number): number {
  return sections.slice(0, index).reduce((sum, { head, value }) => sum + head.length + value.length + GAP.length, sections[index]!.head.length);
}
