// 새 이슈와 이슈 고치기가 같이 쓰는 이름과 템플릿 안내이다.
import { t } from "../../shared/i18n";
import type { IssueDraftOpened, IssueSpanAction, IssueSpanClass } from "./issueDraft";

export const CLASS_LABEL: Record<IssueSpanClass, string> = { secret: t("work.spanSecret"), name: t("work.spanName"), path: t("work.spanPath"), log: t("work.spanLog") };
export const ACTION_LABEL: Record<IssueSpanAction, string> = { remove: t("work.actionRemove"), restorable_mask: t("work.actionMask"), user_confirm: t("work.actionAsk") };
const TEMPLATE_PROBLEM: Record<string, string> = {
  missing: t("work.templateMissing"),
  unreadable: t("work.templateUnreadable"),
  invalid: t("work.templateInvalid"),
};
/** 템플릿을 읽지 못하면 검증할 수 없다. 그때는 게시도 만들기도 하지 않는다. */
export function TemplateProblem({ template }: { template: IssueDraftOpened["template"] }) {
  const problem = TEMPLATE_PROBLEM[template.status];
  return problem ? <div className="error" data-testid="issue-draft-template-problem">
    {problem} {t("work.publishBlocked")} {template.path} {template.reason}
  </div> : null;
}
