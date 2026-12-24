// 첫 부탁을 보내기 전에 필요한 것의 목록이다 (plan 57 시안 A). 막힌 것도 할 일도 없으면 그리지 않는다.
import { copyText } from "../conversation/copyText";
import { Icon } from "../design/icons";
import { useCodexLogin } from "../session/codexLogin";
import { useDesktopStore } from "../session/desktopStore";
import { startChecks, type StartCheck } from "../session/startChecks";
import { useUiStore } from "../session/uiStore";

const MARK: Record<StartCheck["state"], string> = { ok: "완료", todo: "할 일", blocked: "막힘", wait: "기다리는 중" };

export function StartChecks({ onLogin, onChooseFolder }: { onLogin(): void; onChooseFolder(): void }) {
  const connection = useDesktopStore((state) => state.connection);
  const blockedBy = useDesktopStore((state) => state.blockedBy);
  const gateway = useDesktopStore((state) => state.gateway);
  const folders = useDesktopStore((state) => state.folders);
  const login = useCodexLogin();
  const folder = useUiStore((state) => state.homeCwd);
  const checks = startChecks({ connection, blockedBy, gateway, folders }, login, folder);
  if (!checks) return null;
  const next = checks.find((check) => check.state === "todo" || check.state === "blocked");
  const action = (check: StartCheck) => {
    if (check.state !== "todo") return null;
    const [text, run] = check.id === "folder" ? ["폴더 고르기", onChooseFolder] as const
      : [login.loginId ? "브라우저 다시 열기" : login.error ? "다시 시도" : "로그인", onLogin] as const;
    return <button type="button" className={check === next ? "button primary" : "button"} data-testid={`start-${check.id}-action`} onClick={run}>{text}</button>;
  };
  return (
    <section className="start-checks" aria-label="시작하기 전에" data-testid="start-checks">
      <h2>시작하기 전에</h2>
      <ul>
        {checks.map((check) => (
          <li key={check.id} data-state={check.state} data-testid={`start-${check.id}`}>
            <span className="start-mark" role="img" aria-label={MARK[check.state]}>{check.state === "ok" && <Icon name="check" size={11} />}</span>
            <span className="start-text">
              <strong>{check.title}</strong>
              <span role={check.state === "blocked" ? "status" : undefined}>{check.detail}</span>
              {check.command && <span className="start-command"><code>{check.command}</code>
                <button type="button" className="button" onClick={() => copyText(check.command!, "명령을 복사했습니다")}>복사</button></span>}
            </span>
            {action(check)}
          </li>
        ))}
      </ul>
      <p>창을 닫아도 보낸 작업은 계속됩니다.</p>
    </section>
  );
}
