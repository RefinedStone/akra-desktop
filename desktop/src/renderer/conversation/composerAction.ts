import { create } from "zustand";

/** 진행 중인 요청은 입력창 수명과 분리한다. 창을 다시 만들어도 같은 스레드를 중복 전송하지 않는다. */
export const useComposerRequests = create<{ pendingKeys: string[] }>(() => ({ pendingKeys: [] }));

export async function runComposerAction(key: string, action: () => Promise<void>): Promise<void> {
  if (useComposerRequests.getState().pendingKeys.includes(key)) return;
  useComposerRequests.setState((state) => ({ pendingKeys: [...state.pendingKeys, key] }));
  try {
    await action();
  } finally {
    useComposerRequests.setState((state) => ({ pendingKeys: state.pendingKeys.filter((candidate) => candidate !== key) }));
  }
}

/** 이전 입력창의 응답은 전송 뒤에 작성된 새 초안을 지울 수 없다. */
export function isSentComposerDraft(current: string | undefined, sent: string): boolean {
  return current === sent;
}

// Keep remote drafts, request locks, and agent targets out of the local/legacy namespace.
export function remoteComposerKey(endpoint: string, host: string, threadId: string): string {
  return "remote:" + JSON.stringify([endpoint, host, threadId]);
}

/** 일반 메시지와 동일한 원격 연결 및 대화 범위에서 목표 본문만 별도로 저장한다. */
export function goalDraftKey(messageKey: string): string {
  return "goal:" + messageKey;
}
