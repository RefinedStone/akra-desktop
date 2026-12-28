import { locale, t } from "../../shared/i18n";
import "./storage.css";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import type { ExtensionCall } from "../extensions/repositoryExtensions";
import type { RegisteredPanelProps } from "../extensions/registry";
import { useUiStore } from "../session/uiStore";
import { StorageCleanupList } from "./StorageCleanup";
import { clearStorageEvidence, useStorageEvidence } from "./storageEvidence";
import { StorageFolderView } from "./StorageFolderView";
import { StorageLiveTree } from "./StorageLiveTree";
import { isTotal } from "./storageNavigation";
import { bytes, formatBytes } from "./storageNumbers";
import { storageErrorText } from "./storageReasons";
import { isActiveJob, issueText, jobLabels, type StorageCleanup, type StorageEvidence, type StorageNode, type StorageSnapshot, type StorageVolume } from "./storageTypes";
import { sameSnapshot, useStorageExplorer } from "./useStorageExplorer";
import { useStorageShare } from "./useStorageShare";

const MAC = navigator.userAgent.includes("Mac");

/** 디스크 전체에서 비울지 볼 폴더를 모은다. 옛 버전이 만든 결과에는 이 목록이 없다. */
function useCleanup(call: ExtensionCall, snapshot: StorageSnapshot | null): { cleanup: StorageCleanup | null; failure: string } {
  const [state, setState] = useState<{ cleanup: StorageCleanup | null; failure: string }>({ cleanup: null, failure: "" });
  useEffect(() => {
    let current = true;
    setState({ cleanup: null, failure: "" });
    if (snapshot) void call<StorageCleanup>("cleanup_candidates", { snapshot_id: snapshot.id, limit: 100 }).then(
      cleanup => { if (current && sameSnapshot(cleanup, snapshot)) setState({ cleanup, failure: "" }); },
      error => { if (current) setState({ cleanup: null, failure: storageErrorText(error) }); });
    return () => { current = false; };
  }, [call, snapshot]);
  return state;
}

function ago(value: string | number | null): string {
  const time = value === null ? NaN : new Date(value).getTime(), minutes = Math.floor((Date.now() - time) / 60_000);
  if (Number.isNaN(minutes)) return t("storage.timeUnknown");
  if (minutes < 1) return t("storage.analyzedNow");
  const [amount, unit] = minutes < 60 ? [minutes, "minute"] as const : minutes < 48 * 60 ? [Math.floor(minutes / 60), "hour"] as const : [Math.floor(minutes / 1440), "day"] as const;
  return t("storage.analyzedAt", { time: new Intl.RelativeTimeFormat(locale()).format(-amount, unit) });
}

/** 디스크의 남은 공간이다. 모르면 0 이 아니라 모른다고 말한다. */
function Space({ volume }: { volume: StorageVolume | undefined }) {
  if (!volume?.capacity_bytes || !volume.available_bytes || bytes(volume.capacity_bytes) === 0n) return <span className="storage-grow muted">{t("storage.spaceUnknown")}</span>;
  return <span className="storage-grow">{t("storage.free", { size: formatBytes(volume.available_bytes) })} <span className="muted">/ {formatBytes(volume.capacity_bytes)}</span></span>;
}
function Meter({ volume }: { volume: StorageVolume | undefined }) {
  if (!volume?.capacity_bytes || !volume.available_bytes || bytes(volume.capacity_bytes) === 0n) return null;
  const capacity = bytes(volume.capacity_bytes), used = Number((capacity - bytes(volume.available_bytes)) * 1000n / capacity) / 10;
  return <div className="storage-meter" role="img" aria-label={t("storage.usedShare", { percent: used })}><span style={{ width: `${used}%` }} /></div>;
}

/** 분석이 지금까지 센 양이다. 읽지 못하는 파일이 있어서 끝까지 차지 않을 수 있으므로 남은 시간은 말하지 않는다. */
function ReadSoFar({ volume, read }: { volume: StorageVolume | undefined; read: string | undefined }) {
  if (!read || !volume?.capacity_bytes || !volume.available_bytes) return null;
  const used = bytes(volume.capacity_bytes) - bytes(volume.available_bytes);
  if (used <= 0n) return null;
  const share = Math.min(100, Number(bytes(read) * 1000n / used) / 10);
  return <div className="storage-read" data-testid="storage-read">
    <p>{t("storage.readSoFar", { read: formatBytes(read), used: formatBytes(used.toString()) })}</p>
    <div className="storage-meter reading"><span style={{ width: `${share}%` }} /></div>
  </div>;
}

/** 디스크가 쓰는 양과 분석이 센 양의 차이이다. 까닭은 여러 가지이므로 하나로 말하지 않는다. */
function Difference({ volume, root }: { volume: StorageVolume | undefined; root: StorageNode }) {
  if (!volume?.capacity_bytes || !volume.available_bytes) return null;
  const missing = bytes(volume.capacity_bytes) - bytes(volume.available_bytes) - bytes(root.known_allocated_bytes);
  return <p className="storage-note muted">{missing >= 0n ? t("storage.usesMore", { size: formatBytes(missing.toString()) }) : t("storage.usesLess", { size: formatBytes((-missing).toString()) })}</p>;
}

export default function StoragePanel({ call, epoch, scopeKey, threadId, enabled }: RegisteredPanelProps) {
  const model = useStorageExplorer(call, epoch, scopeKey, enabled);
  const { snapshot, root, volumes, volumeId, setError } = model;
  const [view, setView] = useState<"free" | "folders">("free");
  /** 누른 폴더이다. 다른 분석 결과로 바뀌면 맨 위 폴더로 돌아간다. */
  const [picked, setPicked] = useState<{ snapshotId: string; nodeId: string; opened: boolean } | null>(null);
  const place = snapshot && picked?.snapshotId === snapshot.id ? picked : null;
  const job = model.jobs[0] ?? null, active = isActiveJob(job);
  const reading = volumes === null ? model.loading : !!job?.result && !snapshot && model.loading;
  const shown = snapshot && root && snapshot.volume_id === volumeId && !active && !reading ? { snapshot, root } : null;
  /** 목록을 덮은 폴더이다. 덮을 목록이 없으면 이것도 없다. */
  const opened = shown !== null && view === "free" && place?.opened === true;
  const nodeId = place?.nodeId ?? snapshot?.root_node_id ?? null;
  const { cleanup, failure } = useCleanup(call, snapshot);
  const share = useStorageShare({ call, scopeKey, threadId, snapshot, nodeId: view === "folders" || opened ? nodeId : null, onError: setError });
  const wantFocus = useRef(false);
  const evidence = useStorageEvidence();
  const handledEvidence = useRef(0);
  const latest = useRef({ threadId, scopeKey });
  latest.current = { threadId, scopeKey };

  const go = useCallback((next: StorageNode, to: "cover" | "folders") => {
    model.interaction.current++;
    wantFocus.current = true;
    setError("");
    setPicked({ snapshotId: next.snapshot_id, nodeId: next.id, opened: to === "cover" });
    if (to === "folders") setView("folders");
  }, [model.interaction, setError]);
  const show = (next: "free" | "folders") => { model.interaction.current++; setView(next); setPicked(old => old?.opened ? null : old); };

  useEffect(() => {
    if (!evidence || evidence.id === handledEvidence.current || !snapshot && model.loading) return;
    handledEvidence.current = evidence.id;
    clearStorageEvidence(evidence.id);
    const life = model.scope.current, interaction = model.interaction.current;
    const valid = () => handledEvidence.current === evidence.id && model.scope.current === life && model.interaction.current === interaction
      && model.currentSnapshot.current?.id === snapshot?.id && model.currentSnapshot.current?.revision === snapshot?.revision
      && useUiStore.getState().navigationRevision === evidence.navigationRevision
      && latest.current.threadId === evidence.threadId && latest.current.scopeKey === scopeKey;
    if (!valid()) return;
    void (async () => {
      const { node, ...result } = await call<StorageEvidence>("resolve_evidence", { reference: evidence.reference, thread_id: evidence.threadId });
      if (!valid()) return;
      if (!snapshot) throw new Error(t("storage.evidenceNone"));
      if (!sameSnapshot(result, snapshot)) throw new Error(t("storage.evidenceOld"));
      model.setVolumeId(snapshot.volume_id);
      go(isTotal(node) && node.parent_id ? { ...node, id: node.parent_id } : node, "folders");
    })().catch(error => { if (valid()) setError(storageErrorText(error)); });
  }, [evidence, snapshot, model.loading, call, scopeKey, threadId]);

  const progress = job?.progress && typeof job.progress === "object" ? job.progress as { files_scanned?: number; directories_scanned?: number; known_allocated_bytes?: string; volume_id?: string } : null;
  const volume = volumes?.find(each => each.id === volumeId), missing = volumeId !== "" && volumes !== null && !volume;
  const locked = !enabled || model.busy || model.restoring || active;
  const scanButton = (label: string, primary: boolean) => <button type="button" className={primary ? "primary" : undefined} onClick={() => void model.scan()} disabled={locked || !volume?.supported} data-testid="storage-scan">
    {model.busy ? t("common.checking") : label}</button>;
  const page = (at: string, crumbs: boolean) => snapshot && <StorageFolderView call={call} snapshot={snapshot} nodeId={at} crumbs={crumbs} wantFocus={wantFocus} share={share} canShare={enabled && threadId !== null}
    rootPath={volume?.root_path ?? null} listed={cleanup ? [...cleanup.rebuildable.items, ...cleanup.worktrees.items].find(({ node }) => node.id === at) : undefined}
    onOpen={node => go(node, "folders")} onError={setError} />;

  const partlyKnown = shown?.root.protection.some(({ code }) => code === "runtime_candidates_partial");
  // 연 폴더가 목록을 덮으므로, 오류와 공유 해제와 분석 전체의 한계는 덮은 화면에도 보인다.
  const notices = <>
    {model.error && <div className="storage-error" role="alert">{model.error}<button type="button" onClick={() => { setError(""); void model.refresh(); }}>{t("storage.refreshState")}</button></div>}
    {share.grant && <p className="storage-note" role="status">{t("storage.shareReady")} <button type="button" disabled={share.sharing} onClick={() => void share.revoke()}>{t("storage.stopSharing")}</button></p>}
    {partlyKnown && <p className="storage-note muted" title={t("storage.akraPartlyNote")} data-testid="storage-partly-known">{t("storage.akraPartly")}</p>}
  </>;
  const soFar = t("storage.totalsSoFar", { files: (progress?.files_scanned ?? 0).toLocaleString(locale()), folders: (progress?.directories_scanned ?? 0).toLocaleString(locale()) });
  let body: ReactNode;
  if (active) body = <div className="storage-scroll">
    <div className="storage-empty">
      <strong>{jobLabels[job!.state]}</strong>
      <ReadSoFar volume={volume} read={progress?.known_allocated_bytes} />
      <p>{soFar}</p>
      <p className="muted">{t("storage.sharedHint")}</p>
      <button type="button" disabled={model.busy || job!.state === "cancelling"} onClick={() => void model.cancel()} data-testid="storage-cancel">{t("storage.cancelShared")}</button>
    </div>
    <StorageLiveTree key={scopeKey + ":" + job!.id} call={call} epoch={epoch} jobId={job!.id} rootName={volumes?.find(each => each.id === progress?.volume_id)?.label ?? t("storage.driveInAnalysis")} />
  </div>;
  else if (reading) body = <p className="storage-note muted" role="status">{t("common.loading")}</p>;
  else if (shown) body = <>
    <div className="storage-tabs"><div className="segmented" role="group" aria-label={t("storage.viewMode")}>
      <button type="button" className={view === "free" ? "selected" : undefined} aria-pressed={view === "free"} onClick={() => show("free")} data-testid="storage-view-free">{t("storage.viewFree")}</button>
      <button type="button" className={view === "folders" ? "selected" : undefined} aria-pressed={view === "folders"} onClick={() => show("folders")} data-testid="storage-view-folders">{t("storage.viewFolders")}</button></div></div>
    {view === "folders" ? page(nodeId!, true) : <div className="storage-scroll" data-testid="storage-free">
      {cleanup ? <StorageCleanupList cleanup={cleanup} onOpen={node => go(node, "cover")} /> : <p className="storage-note muted" role={failure ? "alert" : "status"}>{failure || t("common.loading")}</p>}
      {shown.snapshot.state !== "complete" && <p className="storage-note muted">{t("storage.partlyRead")}{MAC && ` ${t("storage.macNotOpened")}`}</p>}
      <Difference volume={volume} root={shown.root} />
      <p className="storage-note muted">{t("storage.totals", { files: shown.snapshot.files_scanned.toLocaleString(locale()), folders: shown.snapshot.directories_scanned.toLocaleString(locale()) })}</p>
    </div>}
    {opened && <div className="storage-cover">
      <div className="storage-line storage-cover-head"><button type="button" onClick={() => show("free")} data-testid="storage-back">{t("storage.backToList")}</button></div>
      {notices}
      {page(nodeId!, false)}
    </div>}
  </>;
  else if (volumes?.length === 0 && !snapshot) body = <div className="storage-empty">
    <strong>{t("storage.noDrive")}</strong><p>{t("storage.noDriveHint")}</p>
    <button type="button" onClick={() => void model.refresh()} disabled={model.loading}>{t("common.checkAgain")}</button>
  </div>;
  else if (volumes !== null) body = <div className="storage-empty">
    {job && job.state !== "completed" && <p>{jobLabels[job.state]}{job.error && ` · ${storageErrorText(job.error)}`}</p>}
    {job?.state === "interrupted" && <p>{t("storage.interruptedHint")}</p>}
    <strong>{t("storage.startHint")}</strong><p>{t("storage.readOnlyHint")}</p>
    {MAC && <p>{t("storage.macAsks")}</p>}
    {snapshot && <p>{t("storage.otherResult", { name: volumes.find(({ id }) => id === snapshot.volume_id)?.label ?? t("storage.driveMissing") })}</p>}
    {missing ? <p>{t("storage.errorVolumeMissing")}</p> : volume && !volume.supported ? <p>{t("storage.unsupported")}</p> : scanButton(t("storage.analyze"), true)}
  </div>;

  return <section className="storage-panel" data-testid="storage-panel" aria-label={t("storage.analyzer")}>
    {/* 화면 읽기 프로그램은 먼저 있던 요소의 바뀐 글만 읽으므로, 분석의 상태를 알리는 요소는 늘 둔다. */}
    <p className="visually-hidden" role="status">{job && [jobLabels[job.state], active && soFar].filter(Boolean).join(" · ")}</p>
    {(volumes?.length ?? 0) > 0 && <header className="storage-disk">
      <div className="storage-line">
        {volumes!.length === 1 && !missing ? <strong className="storage-ellipsis" title={volume?.root_path}>{volume?.label}</strong>
          : <select aria-label={t("storage.driveToAnalyze")} value={volumeId} onChange={event => { model.interaction.current++; model.setVolumeId(event.target.value); }} disabled={locked}>
            {missing && <option value={volumeId} disabled>{t("storage.driveMissing")}</option>}
            {volumes!.map(each => <option key={each.id} value={each.id} disabled={!each.supported}>{each.label !== each.root_path && `${each.label} · `}{each.root_path}{!each.supported ? ` · ${t("storage.unsupported")}` : ""}</option>)}
          </select>}
        <Space volume={volume} />
      </div>
      <Meter volume={volume} />
      {shown && <div className="storage-line"><span className="storage-grow muted" title={shown.snapshot.finished_at === null ? undefined : new Date(shown.snapshot.finished_at).toLocaleString(locale())}>{ago(shown.snapshot.finished_at)}</span>
        {!missing && scanButton(t("storage.analyzeAgain"), false)}</div>}
    </header>}
    {!enabled && <p className="storage-note" role="status">{t("storage.extensionOff")}</p>}
    {shown?.snapshot.issues.filter(({ code }) => code !== "partial_observation").map(issue => <p key={issue.code} className="storage-note muted">{t("storage.issueCount", { message: issueText(issue), number: issue.count })}</p>)}
    {!opened && notices}
    {body}
  </section>;
}
