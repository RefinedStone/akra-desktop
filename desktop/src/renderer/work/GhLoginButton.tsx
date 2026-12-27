import { GH_LOGIN } from "../../shared/githubHandoff";
import { useShownFolder } from "../session/localConversation";
import { openTerminal } from "../session/uiStore";

/** gh 로그인이 필요하다는 오류 옆에 둔다. 앱은 토큰을 다루지 않으므로 사람이 터미널에서 로그인한다. */
export function GhLoginButton({ failure }: { failure: string | null }) {
  const folder = useShownFolder();
  if (!folder || !failure?.includes(GH_LOGIN)) return null;
  return <button type="button" className="button" data-testid="gh-login" onClick={() => openTerminal(folder, GH_LOGIN)}>터미널에서 로그인</button>;
}
