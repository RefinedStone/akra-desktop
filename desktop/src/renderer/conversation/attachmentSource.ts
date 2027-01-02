import type { GitDiffSource, GitFileDiff } from "../../shared/bridge";
import { t } from "../../shared/i18n";
import { openThreadCwd, useDesktopStore } from "../session/desktopStore";
import { useUiStore } from "../session/uiStore";
import { AttachmentError, targetKey, type DraftTarget, type FileAttachment } from "./fileAttachment";
import { isManifestLedger, type ManifestLedger } from "./attachmentManifest";

export type ManifestRequest = <T>(method: string, params: unknown) => Promise<T>;
/** `requireRead` 가 false 이면 아직 읽는 중인 대화도 준다. 목록이 그 대화의 폴더를 알 때이다. */
export function currentFileTarget(requireConnection = true, requireRead = true): DraftTarget | null {
  const state = useDesktopStore.getState(), worktree = openThreadCwd(state);
  return useUiStore.getState().view === "thread" && state.connection && (!requireConnection || state.connection.phase === "connected")
    && state.openThreadId && (!requireRead || state.openThreadId === state.transcript?.threadId) && worktree
    ? { hostId: state.connection.endpoint, worktree, threadId: state.openThreadId } : null;
}

type Source = { readonly path: string; readonly previousId?: string; readonly kind?: GitDiffSource };

export async function readSource(request: ManifestRequest, target: DraftTarget, source: Source): Promise<{
  diff: GitFileDiff; manifestLedger: ManifestLedger; changed: boolean;
}> {
  const [diff, manifest] = await Promise.all([
    window.akra.gitFileDiff(target.worktree, source.path, source.kind === "untracked", source.kind ?? "worktree_file"),
    readManifest(request, target, source),
  ]);
  return { diff, ...manifest };
}

const DOCUMENTS_UNREADABLE = t("conversation.documentsUnreadable");
export async function readManifest(request: ManifestRequest, target: DraftTarget, source: Source) {
  const result = await request<unknown>("akra/context/manifest", { cwd: target.worktree, paths: [source.path], previousId: source.previousId });
  if (!result || typeof result !== "object" || !("manifest" in result) || !result.manifest ||
      typeof result.manifest !== "object" || !("unverifiedCount" in result) ||
      !("changed" in result) || typeof result.changed !== "boolean") throw new AttachmentError(DOCUMENTS_UNREADABLE);
  const manifestLedger = { ...result.manifest, unverifiedCount: result.unverifiedCount };
  if (!isManifestLedger(manifestLedger)) throw new AttachmentError(DOCUMENTS_UNREADABLE);
  return {
    manifestLedger: { id: manifestLedger.id, unverifiedCount: manifestLedger.unverifiedCount,
      entries: manifestLedger.entries.map(({ kind, key, selected, reason, observedVersion }) => ({ kind, key, selected, reason, observedVersion })) },
    changed: result.changed,
  };
}

/**
 * 고른 줄의 코드가 지금도 같은 자리에 그대로 있다. 스테이지나 커밋만 했으면 그렇다. 확인하지 못하면 바뀐 것으로 본다.
 * 지운 줄(`old`)은 옛 코드가 그대로여도 그 뒤에 파일이 다시 바뀌었을 수 있으므로 언제나 사람에게 묻는다.
 */
async function sameCode({ snapshot }: GitFileDiff, { origin, side, startLine, endLine, selected }: FileAttachment): Promise<boolean> {
  if (!snapshot || side === "old") return false;
  const now = await window.akra.gitDiffContext(origin.worktree, { snapshotId: snapshot.snapshotId, source: snapshot.source, side, startLine, endLine });
  // 앱은 읽은 판을 잠시 둔다. 그 사이에 파일이 또 바뀌었으면 같은 글이어도 지금의 코드가 아니다.
  return now.status === "available" && now.current && now.text === selected;
}

/** 다른 대화에서 고른 줄이다. 그 폴더의 코드이므로 보내기 전에 사람이 정한다. */
export const COPIED_SELECTION = t("conversation.otherConversationLines");
/** 이유의 첫 줄이 사람이 읽는 말이다. 다음 줄은 어느 판을 보고 말했는지이다: 다시 바뀌면 이유가 달라지고 동의를 다시 받는다. */
export const staleText = (reason: string): string => reason.split("\n", 1)[0]!;

/** Observe the original scope only. Never resolve a remote or copied path against the current host. */
export async function reviewFiles(request: ManifestRequest, files: readonly FileAttachment[], target: DraftTarget): Promise<readonly FileAttachment[]> {
  return Promise.all(files.map(async (item) => {
    if (!item.included) return item;
    let reason: string | null = null;
    let original = item.manifestLedger, current = item.currentLedger;
    if (item.origin.hostId !== target.hostId) reason = t("conversation.otherComputerLines");
    else {
      try {
        const source = await readSource(request, item.origin, { path: item.filePath, kind: item.sourceKind, previousId: item.manifestId });
        const observed = source.manifestLedger;
        if (observed.id === item.manifestId) original ??= observed;
        current = observed.id === item.manifestId ? undefined : current?.id === observed.id ? current : observed;
        const snapshotId = source.diff.snapshot?.snapshotId;
        const moved = snapshotId !== item.snapshotId && !await sameCode(source.diff, item);
        if (moved || source.changed || current) {
          reason = `${moved ? t("conversation.codeChanged") : t("conversation.documentsChanged")}\n${snapshotId ?? "?"} / ${observed.id}`;
        } else if (targetKey(item.origin) !== targetKey(target)) reason = COPIED_SELECTION;
      } catch (error) {
        throw new AttachmentError(t("conversation.changeUnverified", { reason: error instanceof Error ? error.message : String(error) }));
      }
    }
    if (reason === item.staleReason && original === item.manifestLedger && current === item.currentLedger) return item;
    const { manifestLedger, currentLedger, ...quote } = item;
    return { ...quote, staleReason: reason, useOriginal: reason === item.staleReason && item.useOriginal,
      ...(original && { manifestLedger: original }), ...(current && { currentLedger: current }) };
  }));
}
