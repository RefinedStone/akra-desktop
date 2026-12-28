import { locale, t } from "../../shared/i18n";
import "./storage.css";
import { useEffect, useRef, useState } from "react";
import type { RegisteredPanelProps } from "../extensions/registry";
import { threadDraftKey } from "../conversation/threadDraftKey";
import { setDraft, toast, useUiStore } from "../session/uiStore";
import { clearStorageEvidence, useStorageEvidence } from "./storageEvidence";
import { formatBytes, formatRatio } from "./storageNumbers";
import { storageErrorText } from "./storageReasons";
import { completenessLabels, isActiveJob, jobLabels, nodeName, sharedFieldText, type SharePreview, type StorageEvidence, type StorageGrant, type StorageHotspot, type StorageNode, type StoragePage } from "./storageTypes";
import { sameSnapshot, useStorageExplorer } from "./useStorageExplorer";
import { StorageTree } from "./StorageTree";
import { StorageLiveTree } from "./StorageLiveTree";
import { StorageTreemap } from "./StorageTreemap";
import { StorageProtections } from "./StorageProtection";
import { prepareStorageNavigation, type StorageNavigation } from "./storageNavigation";

/** 분석기는 폴더의 이름과 옆의 파일만 보고 종류를 짐작한다. 안의 내용은 보지 않는다. 그 한계를 같은 줄에 적는다. */
function classificationText(kind: string): string {
  const guess = kind === "candidate_target" ? t("storage.guessCargo") : kind === "candidate_node_modules" ? t("storage.guessNpm")
    : kind === "candidate_library" ? t("storage.guessUnity") : null;
  if (guess) return t("storage.guessNote", { guess });
  return kind === "unclassified" ? t("storage.buildNameOnly") : kind;
}

export default function StoragePanel({ call, epoch, scopeKey, threadId, enabled }: RegisteredPanelProps) {
  const model = useStorageExplorer(call, epoch, scopeKey, enabled);
  const selected = model.selectedId ? model.nodes.get(model.selectedId) ?? null : null;
  const aggregate = selected?.kind === "direct_files" || selected?.kind === "shared_files";
  const aggregateOwner = aggregate && selected?.parent_id ? model.nodes.get(selected.parent_id) : undefined;
  const scanVolumeAvailable = model.volumes.some(volume => volume.id === model.volumeId && volume.supported);
  const job = model.jobs[0] ?? null;
  const progress = job?.progress && typeof job.progress === "object" ? job.progress as { files_scanned?: number; directories_scanned?: number; volume_id?: string } : null;
  const [mode, setMode] = useState<"tree" | "summary">("tree");
  const [showMap, setShowMap] = useState(false);
  const [files, setFiles] = useState<StoragePage | null>(null);
  const [summary, setSummary] = useState<StoragePage<StorageHotspot> | null>(null);
  const [nameFilter, setNameFilter] = useState("");
  const [extensionFilter, setExtensionFilter] = useState("");
  const [recursive, setRecursive] = useState(false);
  const [preview, setPreview] = useState<SharePreview | null>(null);
  const [grant, setGrant] = useState<StorageGrant | null>(null);
  const [sharing, setSharing] = useState(false);
  const [focusRequest, setFocusRequest] = useState(0);
  const evidence = useStorageEvidence();
  const handledEvidence = useRef(0);
  const navigationRequest = useRef(0);
  const navigationRevision = useUiStore(state => state.navigationRevision);
  const snapshotKey = model.snapshot ? model.snapshot.id + ":" + model.snapshot.revision : "";
  const shareLifetime = useRef({ scopeKey, threadId, selectedId: model.selectedId, snapshotKey, navigationRevision });
  if (shareLifetime.current.scopeKey !== scopeKey || shareLifetime.current.threadId !== threadId || shareLifetime.current.selectedId !== model.selectedId
    || shareLifetime.current.snapshotKey !== snapshotKey || shareLifetime.current.navigationRevision !== navigationRevision) {
    shareLifetime.current = { scopeKey, threadId, selectedId: model.selectedId, snapshotKey, navigationRevision };
  }
  useEffect(() => () => { shareLifetime.current = { ...shareLifetime.current }; }, []);
  const fileSequence = useRef(0);
  const summarySequence = useRef(0);

  useEffect(() => { setPreview(null); setSharing(false); }, [scopeKey, threadId, model.selectedId, snapshotKey, navigationRevision]);
  useEffect(() => { setGrant(null); }, [scopeKey, threadId]);
  useEffect(() => {
    if (!selected || !model.snapshot || selected.kind !== "directory") { setFiles(null); return; }
    const sequence = ++fileSequence.current, basis = model.snapshot, life = model.scope.current;
    setFiles(null);
    void call<StoragePage>("list_files", { snapshot_id: basis.id, node_id: selected.id, limit: 100, sort: "allocated_desc", name_filter: nameFilter || null, extension_filter: extensionFilter || null, recursive }).then(page => {
      if (sequence === fileSequence.current && model.scope.current === life && sameSnapshot(page, basis)) setFiles(page);
    }).catch(error => { if (sequence === fileSequence.current && model.scope.current === life) model.setError(storageErrorText(error)); });
    return () => { fileSequence.current++; };
  }, [call, model.snapshot, selected?.id, nameFilter, extensionFilter, recursive]);
  useEffect(() => {
    if (selected?.kind === "directory" && !model.pages.has(selected.id)) void model.loadChildren(selected.id);
  }, [selected?.id, model.snapshot, model.loadChildren]);
  useEffect(() => {
    if (mode !== "summary" || !model.snapshot) return;
    const sequence = ++summarySequence.current, basis = model.snapshot, life = model.scope.current;
    setSummary(null);
    void call<StoragePage<StorageHotspot>>("find_hotspots", { snapshot_id: basis.id, node_id: basis.root_node_id, limit: 100,
      thresholds: { absolute_bytes: "1073741824", relative_min_bytes: "268435456", parent_percent: 20 } }).then(page => {
      if (sequence === summarySequence.current && model.scope.current === life && sameSnapshot(page, basis)) setSummary(page);
    }).catch(error => { if (sequence === summarySequence.current && model.scope.current === life) model.setError(storageErrorText(error)); });
    return () => { summarySequence.current++; };
  }, [mode, model.snapshot, call]);

  const moreFiles = async () => {
    const basis = model.snapshot, life = model.scope.current, current = files, id = selected?.id, sequence = fileSequence.current;
    if (!basis || !current?.next_cursor || !id) return;
    try {
      const page = await call<StoragePage>("list_files", { snapshot_id: basis.id, node_id: id, cursor: current.next_cursor, limit: 100, sort: "allocated_desc", name_filter: nameFilter || null, extension_filter: extensionFilter || null, recursive });
      if (sequence === fileSequence.current && model.scope.current === life && sameSnapshot(page, basis)) setFiles(previous => previous?.next_cursor === current.next_cursor ? { ...page, items: [...current.items, ...page.items.filter(item => !current.items.some(old => old.id === item.id))] } : previous);
    } catch (error) { if (sequence === fileSequence.current && model.scope.current === life) model.setError(storageErrorText(error)); }
  };
  const moreSummary = async () => {
    const basis = model.snapshot, life = model.scope.current, current = summary, sequence = summarySequence.current;
    if (!basis || !current?.next_cursor) return;
    try {
      const page = await call<StoragePage<StorageHotspot>>("find_hotspots", { snapshot_id: basis.id, node_id: basis.root_node_id, cursor: current.next_cursor, limit: 100,
        thresholds: { absolute_bytes: "1073741824", relative_min_bytes: "268435456", parent_percent: 20 } });
      if (sequence === summarySequence.current && model.scope.current === life && sameSnapshot(page, basis)) setSummary(previous => previous?.next_cursor === current.next_cursor ? { ...page, items: [...current.items, ...page.items.filter(item => !current.items.some(old => old.node.id === item.node.id && old.role === item.role))] } : previous);
    } catch (error) { if (sequence === summarySequence.current && model.scope.current === life) model.setError(storageErrorText(error)); }
  };

  const applyNavigation = ({ chain, pages }: StorageNavigation) => {
    model.setNodes(previous => {
      const next = new Map(previous);
      for (const node of chain) next.set(node.id, node);
      for (const page of pages.values()) for (const node of page.items) next.set(node.id, node);
      return next;
    });
    model.setPages(previous => {
      const next = new Map(previous);
      for (const [id, page] of pages) {
        const old = next.get(id);
        const extra = old?.snapshot_id === page.snapshot_id && old.revision === page.revision ? old.items.filter(node => !page.items.some(item => item.id === node.id)) : [];
        next.set(id, { ...page, items: [...page.items, ...extra], next_cursor: extra.length ? old!.next_cursor : page.next_cursor });
      }
      return next;
    });
    model.setRevealedPath(chain.map(node => node.id));
    model.setExpanded(previous => new Set([...previous, ...chain.filter(node => node.kind === "directory").map(node => node.id)]));
    model.setSelectedId(chain.at(-1)!.id);
    setMode("tree"); setFocusRequest(value => value + 1); model.setError("");
  };
  const selectNode = async (node: StorageNode) => {
    const basis = model.snapshot, life = model.scope.current;
    if (!basis || !sameSnapshot(node, basis)) return;
    const request = ++navigationRequest.current, interaction = ++model.interaction.current;
    const valid = () => navigationRequest.current === request && model.scope.current === life && model.interaction.current === interaction
      && model.currentSnapshot.current?.id === basis.id && model.currentSnapshot.current.revision === basis.revision;
    try {
      const navigation = await prepareStorageNavigation(call, basis, node.id, valid);
      if (navigation && valid()) applyNavigation(navigation);
    } catch (error) { if (valid()) model.setError(storageErrorText(error)); }
  };

  const previewShare = async () => {
    const life = shareLifetime.current, basis = model.snapshot;
    if (!selected || !threadId || !basis) return;
    setSharing(true); model.setError("");
    try {
      const value = await call<SharePreview>("share_preview", { snapshot_id: basis.id, node_id: selected.id, thread_id: threadId });
      if (shareLifetime.current === life && value.thread_id === threadId && value.node_id === selected.id && sameSnapshot(value, basis)) setPreview(value);
    } catch (error) { if (shareLifetime.current === life) model.setError(storageErrorText(error)); }
    finally { if (shareLifetime.current === life) setSharing(false); }
  };
  const createShare = async () => {
    const life = shareLifetime.current;
    if (!preview || !threadId || preview.thread_id !== threadId) return;
    const draftKey = threadDraftKey(threadId);
    // 대화를 읽기 전에는 입력창의 초안 키를 모른다. 넣어도 보이지 않는다.
    if (draftKey === threadId) { toast(t("storage.shareAfterRead")); return; }
    setSharing(true);
    try {
      const value = await call<StorageGrant>("share_create", { preview_id: preview.id, thread_id: threadId });
      if (shareLifetime.current !== life || value.thread_id !== threadId || threadDraftKey(threadId) !== draftKey) {
        void call("share_revoke", { grant_id: value.id }).catch(() => undefined);
        return;
      }
      const existing = useUiStore.getState().drafts[draftKey] ?? "";
      setDraft(draftKey, `${existing}${existing ? "\n\n" : ""}${value.prompt}`);
      setGrant(value); setPreview(null);
      toast(t("storage.shareAdded"));
    } catch (error) { if (shareLifetime.current === life) model.setError(storageErrorText(error)); }
    finally { if (shareLifetime.current === life) setSharing(false); }
  };
  const revokeShare = async () => {
    const current = grant, life = shareLifetime.current;
    if (!current) return;
    setSharing(true);
    try { await call("share_revoke", { grant_id: current.id }); if (shareLifetime.current === life) { setGrant(null); toast(t("storage.shareStopped")); } }
    catch (error) { if (shareLifetime.current === life) model.setError(storageErrorText(error)); }
    finally { if (shareLifetime.current === life) setSharing(false); }
  };

  useEffect(() => {
    if (!evidence || evidence.id === handledEvidence.current || !model.snapshot && model.loading) return;
    handledEvidence.current = evidence.id;
    clearStorageEvidence(evidence.id);
    const request = ++navigationRequest.current;
    const life = model.scope.current, interaction = model.interaction.current, basis = model.snapshot;
    const valid = () => navigationRequest.current === request && handledEvidence.current === evidence.id && model.scope.current === life && model.interaction.current === interaction
      && (basis ? model.currentSnapshot.current?.id === basis.id && model.currentSnapshot.current.revision === basis.revision : model.currentSnapshot.current === null)
      && useUiStore.getState().navigationRevision === evidence.navigationRevision
      && shareLifetime.current.threadId === evidence.threadId && shareLifetime.current.scopeKey === scopeKey;
    if (threadId !== evidence.threadId || !valid()) return;
    void (async () => {
      const result = await call<StorageEvidence>("resolve_evidence", { reference: evidence.reference, thread_id: threadId });
      if (!valid()) return;
      if (!basis) throw new Error(t("storage.evidenceNone"));
      if (!sameSnapshot(result, basis)) throw new Error(t("storage.evidenceOld"));
      const navigation = await prepareStorageNavigation(call, basis, result.node_id, valid);
      if (!navigation || !valid()) return;
      // 준비하는 동안 철회되었거나 참조의 근거가 바뀌었으면 선택을 옮기지 않는다.
      const checked = await call<StorageEvidence>("resolve_evidence", { reference: evidence.reference, thread_id: threadId });
      if (!valid()) return;
      if (!sameSnapshot(checked, basis) || checked.node_id !== result.node_id) throw new Error(t("storage.evidenceChanged"));
      applyNavigation(navigation);
    })().catch(error => { if (valid()) model.setError(storageErrorText(error)); });
  }, [evidence, model.snapshot, model.loading, call, scopeKey, threadId]);

  const reveal = async () => {
    const life = shareLifetime.current, basis = model.snapshot;
    if (!selected || !basis) return;
    try {
      const result = await call<{ path: string; host_id: string; snapshot_id: string; node_id: string }>("reveal_path", { snapshot_id: basis.id, node_id: selected.id });
      if (shareLifetime.current !== life) return;
      if (result.snapshot_id !== basis.id || result.node_id !== selected.id) throw new Error(t("storage.revealMismatch"));
      await window.akra.revealStoragePath({ path: result.path, host: "local" });
    } catch (error) { if (shareLifetime.current === life) model.setError(storageErrorText(error)); }
  };

  return <section className="storage-panel" aria-label={t("storage.analyzer")}>
    {!enabled && <p role="status">{t("storage.extensionOff")}</p>}
    {model.error && <div className="storage-error" role="alert">{model.error}<button type="button" onClick={() => { model.setError(""); void model.refresh(); }}>{t("storage.refreshState")}</button></div>}
    <div className="storage-controls">
      <select aria-label={t("storage.driveToAnalyze")} value={model.volumeId} onChange={event => { model.interaction.current++; model.setVolumeId(event.target.value); }} disabled={!enabled || model.busy || model.restoring || isActiveJob(job)}>
        {!model.volumes.length && <option value="">{t("storage.checkingDrives")}</option>}
        {model.volumeId && !model.volumes.some(volume => volume.id === model.volumeId) && <option value={model.volumeId} disabled>{t("storage.driveMissing")}</option>}
        {model.volumes.map(volume => <option key={volume.id} value={volume.id} disabled={!volume.supported}>{volume.label !== volume.root_path && `${volume.label} · `}{volume.root_path}{!volume.supported ? ` · ${t("storage.unsupported")}` : ""}</option>)}
      </select>
      <button type="button" onClick={() => void model.scan()} disabled={!enabled || model.busy || model.restoring || !scanVolumeAvailable || isActiveJob(job)}>{model.busy || model.restoring ? t("common.checking") : model.snapshot ? t("storage.analyzeAgain") : t("storage.analyze")}</button>
      {isActiveJob(job) && <button type="button" disabled={model.busy || job?.state === "cancelling"} onClick={() => void model.cancel()}>{t("storage.cancelShared")}</button>}
    </div>
    <div className="storage-progress" aria-live="polite" role="status">
      <strong>{job ? jobLabels[job.state] : t("storage.startHint")}</strong>
      {!model.snapshot && !job && <span className="muted"> {t("storage.readOnlyHint")}</span>}
      {model.snapshot && <span className="muted">{model.snapshot.state !== "complete" && ` · ${completenessLabels[model.snapshot.state]}`}{` · ${t("storage.totals", { files: model.snapshot.files_scanned.toLocaleString(locale()), folders: model.snapshot.directories_scanned.toLocaleString(locale()) })}`}</span>}
      {!model.snapshot && progress && <span> · {t("storage.totalsSoFar", { files: progress.files_scanned ?? 0, folders: progress.directories_scanned ?? 0 })}</span>}
      {job?.error && <p>{storageErrorText(job.error)}</p>}
      {job?.state === "interrupted" && <p>{t("storage.interruptedHint")}</p>}
      {isActiveJob(job) && <p className="muted">{t("storage.sharedHint")}</p>}
      {model.snapshot?.issues.map(issue => <p key={issue.code} className="muted">{t("storage.issueCount", { message: issue.message, number: issue.count })}</p>)}
    </div>
    {!model.snapshot && job && isActiveJob(job) && <div className="storage-list"><StorageLiveTree key={scopeKey + ":" + job.id} call={call} epoch={epoch} jobId={job.id}
      rootName={model.volumes.find(volume => volume.id === progress?.volume_id)?.label ?? t("storage.driveInAnalysis")} /></div>}
    {model.snapshot && <>
      <nav className="segmented" aria-label={t("storage.viewMode")}>
        <button type="button" className={mode === "tree" ? "selected" : undefined} aria-pressed={mode === "tree"} onClick={() => { model.interaction.current++; setMode("tree"); }}>{t("storage.folderTree")}</button>
        <button type="button" className={mode === "summary" ? "selected" : undefined} aria-pressed={mode === "summary"} onClick={() => { model.interaction.current++; setMode("summary"); }}>{t("storage.largeFolders")}</button>
      </nav>
      <div className="storage-list">{mode === "tree" ? <StorageTree model={model} focusRequest={focusRequest} /> : <div aria-label={t("storage.largeFolders")}>
        {summary?.items.map((item, index) => <button type="button" key={`${item.node.id}:${item.role}:${index}`} className="storage-summary-row" onClick={() => void selectNode(item.node)}>
          <span>{nodeName(item.node)}{item.role === "remainder" ? ` · ${t("storage.restOfFolder")}` : ""}</span><strong>{formatBytes(item.included_bytes)}{item.provisional ? ` · ${t("storage.provisional")}` : ""}</strong><small>{item.reason}</small>
        </button>)}
        {summary?.next_cursor && <button type="button" onClick={() => void moreSummary()}>{t("storage.summaryMore")}</button>}
      </div>}</div>
      {selected && <section key={selected.id} className="storage-details" aria-label={t("storage.selectedDetails")}>
        <div className="storage-details-head">
          <h3>{nodeName(selected)}</h3>
          {!aggregate && <div className="storage-actions">
            <button type="button" onClick={() => void reveal()} disabled={!enabled}>{t("storage.reveal")}</button>
            <button type="button" onClick={() => void previewShare()} disabled={!enabled || !threadId || sharing || selected.kind === "file"}>{t("storage.askAi")}</button>
          </div>}
        </div>
        <p className="muted" title={t("storage.sizesInBytes", { allocated: selected.known_allocated_bytes, logical: selected.logical_bytes })}>{[
          formatBytes(selected.known_allocated_bytes) + (selected.state === "complete" ? "" : ` ${t("storage.partlyChecked")}`),
          selected.ratio.reason !== "root" && t("storage.ofParent", { ratio: formatRatio(selected.ratio) }),
          formatBytes(selected.logical_bytes) !== formatBytes(selected.known_allocated_bytes) && t("storage.contentSize", { size: formatBytes(selected.logical_bytes) }),
          !aggregate && !threadId && t("storage.openToAsk"),
        ].filter(Boolean).join(" · ")}</p>
        {selected.issues.map(issue => <p key={issue.code}>{t("storage.issueCount", { message: issue.message, number: issue.count })}</p>)}
        {selected.classification.map((item, index) => <p key={index} title={item.evidence}>{classificationText(item.kind)}</p>)}
        <StorageProtections reasons={selected.protection} />
        {aggregate && <div role="note" aria-label={t("storage.fileTotalRow")}>
          <p>{selected.kind === "direct_files" ? t("storage.singlePathTotal") : t("storage.sharedPathTotal")}</p>
          <p>{t("storage.useOwner")}</p>
          {aggregateOwner?.kind === "directory"
            ? <button type="button" onClick={() => void selectNode(aggregateOwner)}>{t("storage.goToOwner")}</button>
            : <p className="muted">{t("storage.ownerUnknown")}</p>}
        </div>}
        {!aggregate && preview && <section className="storage-share" aria-label={t("storage.sharePreview")}>
          <h4>{t("storage.shareEvidence")}</h4><p>{t("storage.shareHint")}</p><p>{t("storage.shareScope", { name: /[/\\:]/.test(selected.name) ? t("storage.sharedFolder") : preview.root.name })}</p>
          <ul>{preview.shared_fields.map((field, index) => <li key={field}>{sharedFieldText(field, preview.shared_field_codes?.[index])}</li>)}</ul>
          <details><summary>{t("storage.shareAll")}</summary><pre>{JSON.stringify(preview.root, null, 2)}</pre></details>
          <p className="muted">{t("storage.shareRevokeHint")}</p>
          <button type="button" disabled={sharing} onClick={() => void createShare()}>{t("storage.shareToComposer")}</button>
          <button type="button" disabled={sharing} onClick={() => setPreview(null)}>{t("common.cancel")}</button>
        </section>}
        {grant && <p role="status">{t("storage.shareReady")} <button type="button" disabled={sharing} onClick={() => void revokeShare()}>{t("storage.stopSharing")}</button></p>}
        {selected.kind === "directory" && <>
          {showMap && <StorageTreemap parent={selected} nodes={model.pages.get(selected.id)?.items ?? []} selectedId={model.selectedId} onSelect={node => void selectNode(node)} />}
          <div className="storage-filters">
            <input placeholder={t("storage.fileName")} value={nameFilter} onChange={event => { model.interaction.current++; setNameFilter(event.target.value); }} aria-label={t("storage.fileNameFilter")} />
            <input placeholder={t("storage.extension")} value={extensionFilter} onChange={event => { model.interaction.current++; setExtensionFilter(event.target.value); }} aria-label={t("storage.extensionFilter")} />
            <label><input type="checkbox" checked={recursive} onChange={event => { model.interaction.current++; setRecursive(event.target.checked); }} />{t("storage.includeNested")}</label>
            <label><input type="checkbox" checked={showMap} onChange={event => setShowMap(event.target.checked)} aria-label={t("storage.showTreemap")} />{t("storage.treemap")}</label>
          </div>
          <table className="storage-files"><caption>{files === null || files.total_count === null ? t("storage.filesUnknown") : t("storage.filesCount", { count: files.total_count })}</caption>
            <thead><tr><th>{t("storage.name")}</th><th>{t("storage.size")}</th><th>{t("storage.logicalSize")}</th></tr></thead>
            <tbody>{files?.items.map(node => <tr key={node.id}><td><button type="button" onClick={() => void selectNode(node)}>{node.name}</button></td><td>{formatBytes(node.allocated_bytes)}</td><td>{formatBytes(node.logical_bytes)}</td></tr>)}</tbody>
          </table>
          {files?.next_cursor && <button type="button" onClick={() => void moreFiles()}>{t("storage.moreFiles")}</button>}
        </>}
      </section>}
    </>}
  </section>;
}
