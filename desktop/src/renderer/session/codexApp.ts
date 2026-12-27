// 이 PC 의 Codex 앱에서 대화를 연다. 그 앱은 연 대화를 닫힐 때까지 잠그므로, 같은 대화를 이어 쓸 곳은 그 앱이다.
import { create } from "zustand";

import { toast } from "./uiStore";

export const useCodexApp = create(() => ({ installed: false }));

export function findCodexApp(): void {
  void window.akra.codexAppInstalled().then((installed) => useCodexApp.setState({ installed }), () => undefined);
}

/** 링크는 글을 받지 않으므로 `written` 을 먼저 복사한다. 쓰던 글은 여기에도 남긴다. */
export async function openInCodexApp(threadId: string, written = "", images = false): Promise<void> {
  const copied = written !== "" && await navigator.clipboard.writeText(written).then(() => true, () => false);
  if (!await window.akra.openCodexThread(threadId).catch(() => false)) return toast("Codex 앱에서 열지 못했습니다.");
  const left = [written && !copied && "써 둔 글", images && "이미지"].filter(Boolean).join("과 ");
  if (copied || left) toast(`${copied ? "써 둔 글을 복사했습니다. Codex 앱의 입력창에 붙여 넣으세요. " : ""}${left && `${left}은 복사하지 못했습니다.`}`.trim());
}
