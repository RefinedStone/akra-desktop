// 병렬 실행을 막는 이유이다. 커널은 준비 상태를 영어 한 줄로 준다 (`ParallelModeCapabilitySnapshot::summary`).
// 아는 항목은 이유와 할 일을 한국어로 말하고, 커널의 글은 자세히 볼 때만 보인다.
import { t } from "../../shared/i18n";

const CAPABILITY: Readonly<Record<string, string>> = {
  "git worktree": t("kernel.needWorktree"),
  push: t("kernel.needPush"),
  "gh binary": t("kernel.needGh"),
  "gh auth": t("kernel.needGhLogin"),
  planning: t("kernel.needPlanning"),
  "authority store": t("kernel.needStore"),
};

export interface ParallelNotice {
  text: string;
  /** 커널이 준 글이다. `text` 가 그 글이면 없다. */
  detail?: string;
  /** Git 저장소가 아니다. 이 폴더에서는 병렬 실행을 시작할 수 없다. */
  outsideRepository?: true;
}

export function parallelNotice(notice: string): ParallelNotice {
  const [, name, state, cause = ""] = /^([a-z ]+): (blocked|degraded|repairing) \/ (?:cause|detail): (.*?)(?: \/ next action: .*)?$/s.exec(notice) ?? [];
  if (!name) return { text: notice };
  if (name === "git repo") return { text: t("kernel.onlyGit"), outsideRepository: true };
  if (name === "akra branch") {
    const missing = /^required remote integration branch `(.+)` is unavailable$/.exec(cause)?.[1];
    return {
      text: missing ? t("kernel.noIntegrationBranch", { branch: missing })
        : /No such remote/.test(cause) ? t("kernel.noRemote")
        : t("kernel.integrationBranchUnknown"),
      detail: notice,
    };
  }
  if (name === "planning" && cause === "planning workspace is not initialized") return { text: t("kernel.noTasksYet"), detail: notice };
  const text = CAPABILITY[name];
  if (!text) return { text: notice };
  return { text: state === "repairing" ? t("kernel.repairing", { reason: text }) : text, detail: notice };
}

/** 커널의 상태 글은 영어 한 줄이다. 잘 도는 때의 글은 화면의 다른 값과 같은 말이므로 보이지 않고, 막힌 것만 그대로 보인다. */
export const parallelTrouble = (status: string | null | undefined): string | null =>
  status && /\b(blocked|failed|withheld|deferred|requires parent opt-in)\b/.test(status) ? status : null;
