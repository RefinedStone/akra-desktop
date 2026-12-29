import { currentFileTarget } from "./attachmentSource";
import { targetKey } from "./fileAttachment";

/** 입력창이 이 대화의 초안에 쓰는 키이다. 화면에 열려 있지 않은 대화는 `threadId` 를 그대로 돌려준다. */
export function threadDraftKey(threadId: string): string {
  // 입력창과 같이, 연결이 끊긴 동안에도 대화를 여는 동안에도 같은 키를 쓴다.
  const target = currentFileTarget(false, false);
  return target?.threadId === threadId ? targetKey(target) : threadId;
}
