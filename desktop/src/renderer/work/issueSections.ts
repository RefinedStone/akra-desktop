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
  if (heads.length === 0 || heads.includes(-1) || lines.slice(0, heads[0]).some((line) => line.trim())) return [{ label: null, head: "", value: body }];
  return unique.map((label, index) => ({
    label,
    head: lines[heads[index]!] + GAP,
    value: lines.slice(heads[index]! + 1, heads[index + 1]).join("\n").replace(/^\n+|\n+$/g, ""),
  }));
}

export function composeBody(sections: readonly IssueSection[]): string {
  if (sections[0]?.label === null) return sections[0].value;
  return sections.map(({ head, value }) => head + value).join(GAP) + "\n";
}

/** 그 칸의 글이 본문에서 시작하는 자리이다. */
export function sectionStart(sections: readonly IssueSection[], index: number): number {
  return sections.slice(0, index).reduce((sum, { head, value }) => sum + head.length + value.length + GAP.length, sections[index]!.head.length);
}
