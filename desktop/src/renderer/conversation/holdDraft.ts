import { useUiStore } from "../session/uiStore";
import { isSentComposerDraft } from "./composerAction";

/**
 * 보낼 때의 초안을 잡는다. 돌려준 함수는 그 뒤에 초안이 바뀌지 않았을 때만 `clear` 를 부른다. 응답을 기다리는 동안 새로
 * 쓴 글은 남는다. 같은 글로 되돌아온 새 초안도 다른 초안이다 (글의 판이 다르다).
 */
export function holdDraft(key: string, clear: () => void): () => void {
  const sent = useUiStore.getState();
  const text = sent.drafts[key] ?? "";
  const revision = sent.draftTextRevisions[key] ?? 0;
  return () => {
    const current = useUiStore.getState();
    if ((current.draftTextRevisions[key] ?? 0) === revision && isSentComposerDraft(current.drafts[key], text)) clear();
  };
}
