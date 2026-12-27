// 이 PC 의 Codex 앱에서 대화를 연다. 그 앱은 연 대화를 닫힐 때까지 잠그므로, 같은 대화를 이어 쓸 곳은 그 앱이다.
import { create } from "zustand";

import { toast } from "./uiStore";

export const useCodexApp = create(() => ({ knows: false }));

/** 접속한 서버의 대화를 이 PC 의 Codex 앱이 아는지 묻는다. 묻기를 그만두는 함수를 준다. */
export function findCodexApp(codexHome: string | null): () => void {
  let current = true;
  useCodexApp.setState({ knows: false });
  if (codexHome) void window.akra.codexAppKnows(codexHome).then((knows) => { if (current) useCodexApp.setState({ knows }); }, () => undefined);
  return () => { current = false; };
}

/** 링크는 글을 받지 않으므로 `written` 을 먼저 복사한다. 쓰던 글은 여기에도 남긴다. 붙여 넣고 돌아온 사람은 알림에서 `forget` 으로 지운다. */
export async function openInCodexApp(threadId: string, written = "", images = false, forget?: () => void): Promise<void> {
  const copied = written !== "" && await navigator.clipboard.writeText(written).then(() => true, () => false);
  const opened = await window.akra.openCodexThread(threadId).catch(() => false);
  const said = [!opened && "Codex 앱에서 열지 못했습니다.", copied && "써 둔 글을 복사했습니다. Codex 앱의 입력창에 붙여 넣으세요.",
    written && !copied && "써 둔 글을 복사하지 못했습니다.", images && "이미지는 복사하지 않았습니다."].filter(Boolean);
  if (said.length > 0) toast(said.join(" "), copied && opened ? forget : undefined, "여기서 지우기");
}
