// 변경 패널에서 커밋, push, PR 만들기가 실패한 까닭이다. hook 의 기록은 길다. 알림은 사라지고 고를 수도 없어서 패널에 남긴다.
import { useLayoutEffect, useRef } from "react";

import { t } from "../../shared/i18n";
import { addToDraft } from "./addToDraft";
import { appendCode } from "./quote";

export function GitFailure({ cwd, action, text }: { cwd: string; /** 실패한 단추의 이름이다. */ action: string; text: string }) {
  const box = useRef<HTMLPreElement>(null);
  // 까닭은 대개 끝에 있다.
  useLayoutEffect(() => { box.current!.scrollTop = box.current!.scrollHeight; }, [text]);
  return (
    <div className="git-failure" role="alert" data-testid="git-failure">
      <pre ref={box} className="error">{text}</pre>
      <button type="button" className="button" onClick={() => addToDraft((draft, output) => appendCode(
        `${t("conversation.draftFixGit", { cwd, action })}\n`, "", draft, output), text)}>{t("conversation.errorToDraft")}</button>
    </div>
  );
}
