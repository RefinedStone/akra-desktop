// 병렬 실행을 막는 이유이다. 커널은 준비 상태를 영어 한 줄로 준다 (`ParallelModeCapabilitySnapshot::summary`).
// 아는 항목은 이유와 할 일을 한국어로 말하고, 커널의 글은 자세히 볼 때만 보인다.

const CAPABILITY: Readonly<Record<string, string>> = {
  "git worktree": "이 저장소에서 git worktree 를 쓸 수 없습니다. git 을 새로 설치하거나 저장소를 고치세요.",
  push: "브랜치를 push 할 GitHub 원격을 쓸 수 없습니다. 원격 주소가 GitHub HTTPS 인지, push 권한이 있는지 확인하세요.",
  "gh binary": "GitHub 자동화에 필요한 프로그램을 찾지 못했습니다.",
  "gh auth": "이 저장소에서 GitHub 로그인을 확인하지 못했습니다. 터미널에서 `gh auth login` 을 실행하세요.",
  planning: "이 저장소의 작업 목록을 쓸 수 없습니다.",
  "authority store": "작업 저장소를 확인하지 못했습니다.",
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
  if (name === "git repo") return { text: "병렬 실행은 Git 저장소에서만 할 수 있습니다.", outsideRepository: true };
  if (name === "akra branch") {
    const missing = /^required remote integration branch `(.+)` is unavailable$/.exec(cause)?.[1];
    return {
      text: missing ? `원격에 통합 브랜치 ${missing} 이(가) 없습니다. 그 브랜치를 먼저 만드세요.`
        : /No such remote/.test(cause) ? "이 저장소에는 원격이 없습니다. GitHub 원격을 더하면 병렬 실행을 할 수 있습니다."
        : "GitHub 원격에서 통합 브랜치를 확인하지 못했습니다.",
      detail: notice,
    };
  }
  if (name === "planning" && cause === "planning workspace is not initialized") return { text: "이 저장소에는 아직 작업이 없습니다. \"작업 편집\"에서 먼저 만드세요.", detail: notice };
  const text = CAPABILITY[name];
  if (!text) return { text: notice };
  return { text: state === "repairing" ? `${text} 고치는 중입니다.` : text, detail: notice };
}

/** 커널의 상태 글은 영어 한 줄이다. 잘 도는 때의 글은 화면의 다른 값과 같은 말이므로 보이지 않고, 막힌 것만 그대로 보인다. */
export const parallelTrouble = (status: string | null | undefined): string | null =>
  status && /\b(blocked|failed|withheld|deferred)\b/.test(status) ? status : null;
