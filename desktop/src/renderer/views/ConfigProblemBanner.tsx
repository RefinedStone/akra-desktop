// Codex 가 설정 파일을 읽지 못했을 때 창 위에 보인다. 고친 뒤 앱으로 돌아오면 다시 읽는다.
import { useCallback, useEffect, useState } from "react";

import { useConfigProblem } from "../session/configProblem";
import { toast } from "../session/uiStore";

export function ConfigProblemBanner({ recheck }: { /** 고쳤으면 true, 묻지 못했으면 null 이다. */ recheck(): Promise<boolean | null> }) {
  const problem = useConfigProblem((state) => state.problem);
  const [checking, setChecking] = useState(false);
  const [openFailed, setOpenFailed] = useState(false);
  const broken = problem !== null;
  const check = useCallback(async () => {
    const repaired = await recheck();
    if (repaired) toast("Codex 설정을 읽었습니다. 이제 대화를 열 수 있습니다.");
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
    void check().then((repaired) => { if (repaired === null) toast("설정을 다시 읽지 못했습니다. 잠시 뒤에 다시 확인하세요."); }).finally(() => setChecking(false));
  };
  return (
    <div role="alert" className="banner config-problem" data-testid="config-problem">
      <div>
        <strong>Codex 설정 파일에 오류가 있어 대화를 열거나 시작할 수 없습니다.</strong>
        <p title={problem.path}><code>{problem.path.split(/[\\/]/).at(-1)}</code> {problem.line}번째 줄: {problem.detail}</p>
        {openFailed && <p className="error">파일을 열지 못했습니다. 이 파일을 직접 여세요: {problem.path}</p>}
      </div>
      <button type="button" className="button" onClick={open}>파일 열기</button>
      <button type="button" className="button" disabled={checking} onClick={checkNow}>{checking ? "확인 중…" : "다시 확인"}</button>
    </div>
  );
}
