// 새 이슈와 이슈 고치기가 같이 쓰는 이름과 템플릿 안내이다.
import type { IssueDraftOpened, IssueSpanAction, IssueSpanClass } from "./issueDraft";

export const CLASS_LABEL: Record<IssueSpanClass, string> = { secret: "비밀값", name: "이름", path: "경로", log: "로그" };
export const ACTION_LABEL: Record<IssueSpanAction, string> = { remove: "제거", restorable_mask: "표식으로 가림", user_confirm: "사용자가 정함" };
const TEMPLATE_PROBLEM: Record<string, string> = {
  missing: "정책이 가리킨 템플릿 파일이 없습니다.",
  unreadable: "템플릿 파일을 읽지 못했습니다.",
  invalid: "템플릿 파일을 해석하지 못했습니다.",
};
/** 템플릿을 읽지 못하면 검증할 수 없다. 그때는 게시도 만들기도 하지 않는다. */
export function TemplateProblem({ template }: { template: IssueDraftOpened["template"] }) {
  const problem = TEMPLATE_PROBLEM[template.status];
  return problem ? <div className="error" data-testid="issue-draft-template-problem">
    {problem} 검증할 수 없어서 게시를 막습니다. {template.path} {template.reason}
  </div> : null;
}
