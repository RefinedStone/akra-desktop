import { useEffect, useRef } from "react";
import { GH_LOGIN } from "../../shared/githubHandoff";
import { t } from "../../shared/i18n";
import { openTerminal } from "../session/uiStore";
import { whenTerminalSettles } from "../terminal/terminalSettled";

/**
 * gh 로그인이 필요하다는 오류 옆에 둔다. 앱은 토큰을 다루지 않으므로 사람이 앱 안의 터미널에서 로그인한다. 터미널이 잠잠해질
 * 때마다 `onRetry` 로 다시 읽는다. 로그인하지 않은 gh 는 네트워크를 쓰지 않고 바로 거절한다.
 */
export function GhLoginButton({ failure, onRetry }: { failure: string | null; onRetry(): void }) {
  const needed = !!failure?.includes(GH_LOGIN);
  const retry = useRef(onRetry);
  retry.current = onRetry;
  useEffect(() => needed ? whenTerminalSettles(() => retry.current()) : undefined, [needed]);
  if (!needed) return null;
  return <button type="button" className="button" data-testid="gh-login" onClick={() => openTerminal(null, GH_LOGIN)}>{t("work.signInTerminal")}</button>;
}
