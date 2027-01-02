// 첫 부탁을 보내기 전에 필요한 것의 목록이다 (plan 57 시안 A). 막힌 것도 할 일도 없으면 그리지 않는다.
import { t } from "../../shared/i18n";
import { copyText } from "../conversation/copyText";
import { Icon } from "../design/icons";
import { loginButton, useCodexLogin } from "../session/codexLogin";
import { useDesktopStore } from "../session/desktopStore";
import { startChecks, type StartCheck } from "../session/startChecks";
import { useUiStore } from "../session/uiStore";

const MARK: Record<StartCheck["state"], string> = { ok: t("common.done"), todo: t("views.checkTodo"), blocked: t("common.blocked"), wait: t("views.checkWait") };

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
    const [text, run] = check.id === "folder" ? [t("views.checkFolder"), onChooseFolder] as const
      : [loginButton(login), onLogin] as const;
    return <button type="button" className={check === next ? "button primary" : "button"} data-testid={`start-${check.id}-action`} onClick={run}>{text}</button>;
  };
  return (
    <section className="start-checks" aria-label={t("views.beforeStart")} data-testid="start-checks">
      <h2>{t("views.beforeStart")}</h2>
      <ul>
        {checks.map((check) => (
          <li key={check.id} data-state={check.state} data-testid={`start-${check.id}`}>
            <span className="start-mark" role="img" aria-label={MARK[check.state]}>{check.state === "ok" && <Icon name="check" size={11} />}</span>
            <span className="start-text">
              <strong>{check.title}</strong>
              <span role={check.state === "blocked" ? "status" : undefined}>{check.detail}</span>
              {check.command && <span className="start-command"><code>{check.command}</code>
                <button type="button" className="button" onClick={() => copyText(check.command!, t("views.commandCopied"))}>{t("common.copy")}</button></span>}
            </span>
            {action(check)}
          </li>
        ))}
      </ul>
      <p>{t("views.workContinues")}</p>
    </section>
  );
}
