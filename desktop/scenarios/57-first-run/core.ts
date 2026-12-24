// plan 57 의 시안이 단계마다 보일 값이다. 값은 모두 지어낸 값이다.
export type CheckState = "ok" | "todo" | "blocked" | "wait";
export interface StartCheck {
  id: "gateway" | "codex" | "login" | "folder";
  title: string;
  state: CheckState;
  detail: string;
  command?: string;
  action?: string;
}

const gateway: StartCheck = { id: "gateway", title: "Akra Gateway", state: "ok", detail: "연결됨" };
const codex: StartCheck = { id: "codex", title: "Codex", state: "ok", detail: "codex-cli 0.171.0" };
const login: StartCheck = { id: "login", title: "Codex 로그인", state: "ok", detail: "ChatGPT 계정" };
const folder: StartCheck = { id: "folder", title: "작업 폴더", state: "todo", detail: "에이전트가 읽고 고칠 폴더입니다.", action: "폴더 고르기" };

const STAGES: Record<string, readonly StartCheck[]> = {
  folder: [gateway, codex, login, folder],
  login: [gateway, codex, { ...login, state: "todo", detail: "로그인해야 답을 받을 수 있습니다. 브라우저가 열립니다.", action: "로그인" }, folder],
  codex: [gateway, { ...codex, state: "blocked", detail: "Codex 를 실행하지 못했습니다. 설치하면 저절로 다시 연결합니다.", command: "npm install -g @openai/codex" },
    { ...login, state: "wait", detail: "Codex 가 준비되면 확인합니다." }, folder],
};

export const checksOf = (stage: string): readonly StartCheck[] => STAGES[stage] ?? STAGES.folder!;
export const LEAVE = "창을 닫아도 시작한 작업은 Gateway 에서 계속됩니다.";
