// Codex 가 설정 파일을 읽지 못했을 때 창 위에 보인다. 고친 뒤 앱으로 돌아오면 다시 읽는다.
import { useCallback, useEffect, useState } from "react";

import { t } from "../../shared/i18n";
import { T } from "../design/T";
import { useConfigProblem } from "../session/configProblem";
import { toast } from "../session/uiStore";

export function ConfigProblemBanner({ recheck }: { /** 고쳤으면 true, 묻지 못했으면 null 이다. */ recheck(): Promise<boolean | null> }) {
  const problem = useConfigProblem((state) => state.problem);
  const [checking, setChecking] = useState(false);
  const [openFailed, setOpenFailed] = useState(false);
  const broken = problem !== null;
  const check = useCallback(async () => {
    const repaired = await recheck();
    if (repaired) toast(t("views.configRead"));
    return repaired;
  }, [recheck]);
  useEffect(() => {
    if (!broken) return;
    window.addEventListener("focus", check);
    return () => window.removeEventListener("focus", check);
  }, [broken, check]);
  if (!problem) return null;
  const open = () => {
    setOpenFailed(false);
    window.akra.openAnswerFile("", problem.path, problem.line).catch(() => setOpenFailed(true));
  };
  const checkNow = () => {
    setChecking(true);
    void check().then((repaired) => { if (repaired === null) toast(t("views.configReadFailed")); }).finally(() => setChecking(false));
  };
  return (
    <div role="alert" className="banner config-problem" data-testid="config-problem">
      <div>
        <strong>{t("views.configProblem")}</strong>
        <p title={problem.path}><T k="views.configProblemAt" values={{ file: <code>{problem.path.split(/[\\/]/).at(-1)}</code>, line: problem.line, detail: problem.detail }} /></p>
        {openFailed && <p className="error">{t("views.configOpenFailed", { path: problem.path })}</p>}
      </div>
      <button type="button" className="button" onClick={open}>{t("common.openFile")}</button>
      <button type="button" className="button" disabled={checking} onClick={checkNow}>{checking ? t("common.checking") : t("common.checkAgain")}</button>
    </div>
  );
}
