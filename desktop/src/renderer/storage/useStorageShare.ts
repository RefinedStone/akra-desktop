import { useEffect, useRef, useState } from "react";
import { t } from "../../shared/i18n";
import { threadDraftKey } from "../conversation/threadDraftKey";
import type { ExtensionCall } from "../extensions/repositoryExtensions";
import { setDraft, toast, useUiStore } from "../session/uiStore";
import { storageErrorText } from "./storageReasons";
import type { SharePreview, StorageGrant, StorageSnapshot } from "./storageTypes";
import { sameSnapshot } from "./useStorageExplorer";

/** 고른 폴더를 대화에 공유한다. 미리 보고, 초안에 넣고, 해제한다. 보내지 않는다. 고른 폴더나 대화가 바뀌면 늦은 답을 버린다. */
export function useStorageShare({ call, scopeKey, threadId, snapshot, nodeId, onError }: {
  call: ExtensionCall; scopeKey: string; threadId: string | null; snapshot: StorageSnapshot | null; nodeId: string | null; onError(message: string): void;
}) {
  const [preview, setPreview] = useState<SharePreview | null>(null);
  const [grant, setGrant] = useState<StorageGrant | null>(null);
  const [sharing, setSharing] = useState(false);
  const navigationRevision = useUiStore(state => state.navigationRevision);
  const key = JSON.stringify([scopeKey, threadId, nodeId, snapshot?.id, snapshot?.revision, navigationRevision]);
  const lifetime = useRef({ key });
  if (lifetime.current.key !== key) lifetime.current = { key };
  useEffect(() => () => { lifetime.current = { ...lifetime.current }; }, []);
  useEffect(() => { setPreview(null); setSharing(false); }, [key]);
  useEffect(() => { setGrant(null); }, [scopeKey, threadId]);

  const run = async (action: (current: () => boolean) => Promise<void>) => {
    const life = lifetime.current, current = () => lifetime.current === life;
    setSharing(true); onError("");
    try { await action(current); }
    catch (error) { if (current()) onError(storageErrorText(error)); }
    finally { if (current()) setSharing(false); }
  };
  return {
    preview, grant, sharing, closePreview: () => setPreview(null),
    openPreview: () => run(async current => {
      if (!snapshot || !nodeId || !threadId) return;
      const value = await call<SharePreview>("share_preview", { snapshot_id: snapshot.id, node_id: nodeId, thread_id: threadId });
      if (current() && value.thread_id === threadId && value.node_id === nodeId && sameSnapshot(value, snapshot)) setPreview(value);
    }),
    create: () => run(async current => {
      if (!preview || !threadId || preview.thread_id !== threadId) return;
      const draftKey = threadDraftKey(threadId);
      // 목록에 없는 대화는 읽기 전에 입력창의 초안 키를 모른다. 넣어도 보이지 않는다.
      if (draftKey === threadId) { toast(t("storage.shareAfterRead")); return; }
      const value = await call<StorageGrant>("share_create", { preview_id: preview.id, thread_id: threadId });
      if (!current() || value.thread_id !== threadId || threadDraftKey(threadId) !== draftKey) {
        void call("share_revoke", { grant_id: value.id }).catch(() => undefined);
        return;
      }
      const existing = useUiStore.getState().drafts[draftKey] ?? "";
      setDraft(draftKey, `${existing}${existing ? "\n\n" : ""}${value.prompt}`);
      setGrant(value); setPreview(null);
      toast(t("storage.shareAdded"));
    }),
    revoke: () => run(async current => {
      if (!grant) return;
      await call("share_revoke", { grant_id: grant.id });
      if (current()) { setGrant(null); toast(t("storage.shareStopped")); }
    }),
  };
}
export type StorageShare = ReturnType<typeof useStorageShare>;
