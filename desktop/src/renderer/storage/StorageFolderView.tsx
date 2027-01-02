// 폴더 하나이다: 무엇인지, 비우기 전에 볼 점, 할 일, 안에 있는 것. 파일을 지우는 단추는 없다.
import { type RefObject, useEffect, useRef, useState } from "react";
import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import type { ExtensionCall } from "../extensions/repositoryExtensions";
import { guessOf } from "./StorageCleanup";
import { appendPage, isTotal, readStorageChildren, readStorageFolder, type StorageFolder } from "./storageNavigation";
import { formatBytes, formatRatio, ratioWidth } from "./storageNumbers";
import { cleanupCommand, joinPath } from "./storagePaths";
import { concerns, StorageProtections } from "./StorageProtection";
import { storageErrorText } from "./storageReasons";
import { StorageTreemap } from "./StorageTreemap";
import { completenessLabels, issueText, nodeName, sharedFieldText, type StorageCleanupItem, type StorageNode, type StoragePage, type StorageSnapshot } from "./storageTypes";
import { sameSnapshot } from "./useStorageExplorer";
import type { StorageShare } from "./useStorageShare";

const MAC = navigator.userAgent.includes("Mac");
const REVEAL = MAC ? t("storage.revealFinder") : t("common.showInFileManager");

interface Common { call: ExtensionCall; snapshot: StorageSnapshot; onOpen(node: StorageNode): void; onError(message: string): void; }

export function StorageFolderView({ call, snapshot, nodeId, rootPath, listed, crumbs, wantFocus, share, canShare, onOpen, onError }: Common & {
  nodeId: string; rootPath: string | null; listed: StorageCleanupItem | undefined; crumbs: boolean; wantFocus: RefObject<boolean>; share: StorageShare; canShare: boolean;
}) {
  const [folder, setFolder] = useState<StorageFolder | null>(null);
  const [showMap, setShowMap] = useState(false);
  const request = useRef(0);
  const heading = useRef<HTMLHeadingElement>(null), files = useRef<HTMLElement>(null);
  useEffect(() => {
    const mine = ++request.current;
    void readStorageFolder(call, snapshot, nodeId, () => request.current === mine).then(next => { if (next) setFolder(next); },
      failure => { if (request.current === mine) onError(storageErrorText(failure)); });
    return () => { request.current++; };
  }, [call, snapshot, nodeId, onError]);
  const node = folder?.chain.at(-1);
  // 자리를 옮기면 누른 단추가 없어진다. 새 폴더의 제목으로 간다. 뒤의 새로 고침은 초점을 옮기지 않는다.
  useEffect(() => {
    if (node?.id !== nodeId || !wantFocus.current) return;
    wantFocus.current = false;
    heading.current?.focus();
  }, [node, nodeId, wantFocus]);
  if (!folder || node?.id !== nodeId) return <p className="storage-note muted" role="status">{t("common.loading")}</p>;

  const more = async () => {
    const mine = request.current, shown = folder.children;
    if (!shown?.next_cursor) return;
    try {
      const page = await readStorageChildren(call, snapshot, node.id, shown.next_cursor);
      if (request.current === mine) setFolder(old => old?.children === shown ? { ...old, children: appendPage(shown, page) } : old);
    } catch (failure) { if (request.current === mine) onError(storageErrorText(failure)); }
  };
  const open = (next: StorageNode) => { if (isTotal(next)) files.current?.scrollIntoView({ block: "start" }); else onOpen(next); };
  const path = listed?.path ?? (rootPath === null ? null : joinPath(rootPath, folder.chain.slice(1).map(({ name }) => name)));
  const children = folder.children?.items ?? [];
  return <>
    {crumbs && folder.chain.length > 1 && <nav className="storage-crumbs" aria-label={t("storage.place")}>{folder.chain.map((each, index) => <span key={each.id}>{index > 0 && <Icon name="chevronRight" size={11} />}
      {index === folder.chain.length - 1 ? <strong aria-current="true">{each.name}</strong> : <button type="button" onClick={() => onOpen(each)}>{each.name}</button>}</span>)}</nav>}
    <div className="storage-scroll">
      <Facts key={node.id} call={call} snapshot={snapshot} node={node} chain={folder.chain} path={path} listed={listed} heading={heading} share={share} canShare={canShare} onError={onError} />
      {folder.children && <>
        <div className="storage-line storage-heading"><h3 className="storage-grow">{t("storage.contents")}</h3>
          <label><input type="checkbox" checked={showMap} onChange={event => setShowMap(event.target.checked)} aria-label={t("storage.showTreemap")} />{t("storage.treemap")}</label></div>
        {showMap && <StorageTreemap parent={node} nodes={children} onSelect={open} />}
        {children.length === 0 && <p className="storage-note muted">{node.state === "complete" ? t("storage.emptyFolder") : t("storage.nothingSeen")}</p>}
        <ul className="storage-level" aria-label={t("storage.contents")}>{children.map(child => <Level key={child.id} node={child} onOpen={open} />)}</ul>
        {folder.children.next_cursor && <button type="button" className="storage-more" onClick={() => void more()}>{t("storage.moreOf", { name: node.name })}</button>}
        <Files key={"files:" + node.id} call={call} snapshot={snapshot} nodeId={node.id} section={files} onOpen={onOpen} onError={onError} />
      </>}
    </div>
  </>;
}

function Level({ node, onOpen }: { node: StorageNode; onOpen(node: StorageNode): void }) {
  const guess = guessOf(node), checks = node.protection.length > 0 ? concerns(node, node).mine.length : 0;
  const body = <><span className="storage-bar" style={{ width: `${ratioWidth(node.ratio) ?? 0}%` }} aria-hidden="true" /><Icon name={isTotal(node) ? "file" : "folder"} size={13} />
    <span className="storage-grow storage-ellipsis">{nodeName(node)}
      {guess && <small className="muted">{guess}</small>}
      {node.protection.some(({ code }) => code === "linked_worktree") && <small className="muted">{t("storage.isWorktree")}</small>}
      {checks > 0 && <small className="storage-warn">{t("storage.toCheck")} {checks}</small>}
      {node.state !== "complete" && <small className="muted">{completenessLabels[node.state]}</small>}</span>
    <span className="storage-size" title={t("storage.sizesInBytes", { allocated: node.known_allocated_bytes, logical: node.logical_bytes })}>{formatBytes(node.known_allocated_bytes)}</span></>;
  // 여러 폴더에 있는 같은 파일은 이 폴더의 파일 목록에 나오지 않는다. 누를 곳이 없다.
  return <li>{node.kind === "shared_files" ? <div className="storage-row" title={t("storage.sharedPathTotal")} data-node-id={node.id}>{body}</div>
    : <button type="button" className="storage-row" title={nodeName(node)} onClick={() => onOpen(node)} data-node-id={node.id}>{body}</button>}</li>;
}

function Facts({ call, snapshot, node, chain, path, listed, heading, share, canShare, onError }: Pick<Common, "call" | "snapshot" | "onError"> & {
  node: StorageNode; chain: StorageNode[]; path: string | null; listed: StorageCleanupItem | undefined; heading: RefObject<HTMLHeadingElement | null>; share: StorageShare; canShare: boolean;
}) {
  const [copied, setCopied] = useState("");
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  // 저장소가 아니라 분석 전체에 대한 관측은 맨 위 폴더에만 있다. 그것만 있는 폴더는 저장소가 아니다.
  const repository = [...chain].reverse().find(each => each.protection.some(({ code }) => code !== "runtime_candidates_partial"));
  const command = listed ? cleanupCommand(listed) : null, guess = guessOf(node);
  const summary = [
    node.state !== "complete" && t("storage.partlyChecked"),
    node.ratio.reason !== "root" && t("storage.ofParent", { ratio: formatRatio(node.ratio) }),
    formatBytes(node.logical_bytes) !== formatBytes(node.known_allocated_bytes) && t("storage.contentSize", { size: formatBytes(node.logical_bytes) }),
  ].filter(Boolean).join(" · ");
  const reveal = async () => {
    onError("");
    try {
      const result = await call<{ path: string; snapshot_id: string; node_id: string }>("reveal_path", { snapshot_id: snapshot.id, node_id: node.id });
      if (!alive.current) return;
      if (result.snapshot_id !== snapshot.id || result.node_id !== node.id) throw new Error(t("storage.revealMismatch"));
      await window.akra.revealStoragePath({ path: result.path, host: "local" });
    } catch (failure) { if (alive.current) onError(storageErrorText(failure)); }
  };
  return <section className="storage-facts" aria-label={t("storage.selectedDetails")}>
    <div className="storage-line"><h3 className="storage-grow" ref={heading} tabIndex={-1} data-node-id={node.id}>{node.name}</h3><strong title={t("storage.sizesInBytes", { allocated: node.known_allocated_bytes, logical: node.logical_bytes })}>{formatBytes(node.known_allocated_bytes)}</strong></div>
    {path !== null && path !== node.name && <code className="storage-path">{path}</code>}
    {summary && <p className="muted">{summary}</p>}
    {node.issues.map(issue => <p key={issue.code} className="muted">{t("storage.issueCount", { message: issueText(issue), number: issue.count })}</p>)}
    {guess ? <p title={node.classification[0]?.evidence}>{t("storage.guessNote", { guess })}</p>
      : node.classification.length > 0 && <p>{t("storage.buildNameOnly")}</p>}
    {repository && <StorageProtections node={node} repository={repository} />}
    <div className="storage-line storage-wrap">
      <button type="button" onClick={() => void reveal()} data-testid="storage-reveal">{REVEAL}</button>
      {node.kind === "directory" && <button type="button" onClick={() => void share.openPreview()} disabled={!canShare || share.sharing} title={canShare ? undefined : t("storage.openToAsk")} data-testid="storage-ask">{t("storage.askAi")}</button>}
      {node.kind === "directory" && !canShare && <span className="muted">{t("storage.openToAsk")}</span>}
    </div>
    {command && <div className="storage-command"><span className="muted">{t("storage.commandHint")}</span>
      <div className="storage-line"><code className="storage-grow storage-path">{command}</code>
        <button type="button" onClick={() => void navigator.clipboard.writeText(command).then(() => setCopied(t("storage.commandCopied")), () => setCopied(t("storage.commandNotCopied")))} data-testid="storage-copy">{t("common.copy")}</button></div>
      {copied && <p role="status">{copied}</p>}</div>}
    {share.preview?.node_id === node.id && <section className="storage-share" aria-label={t("storage.sharePreview")}>
      <h4>{t("storage.shareEvidence")}</h4><p>{t("storage.shareHint")}</p><p>{t("storage.shareScope", { name: /[/\\:]/.test(node.name) ? t("storage.sharedFolder") : share.preview.root.name })}</p>
      <ul>{share.preview.shared_fields.map((field, index) => <li key={field}>{sharedFieldText(field, share.preview?.shared_field_codes?.[index])}</li>)}</ul>
      <details><summary>{t("storage.shareAll")}</summary><pre>{JSON.stringify(share.preview.root, null, 2)}</pre></details>
      <p className="muted">{t("storage.shareRevokeHint")}</p>
      <div className="storage-line"><button type="button" className="primary" disabled={share.sharing} onClick={() => void share.create()}>{t("storage.shareToComposer")}</button>
        <button type="button" disabled={share.sharing} onClick={share.closePreview}>{t("common.cancel")}</button></div>
    </section>}
  </section>;
}

function Files({ call, snapshot, nodeId, section, onOpen, onError }: Common & { nodeId: string; section: RefObject<HTMLElement | null> }) {
  const [files, setFiles] = useState<StoragePage | null>(null);
  const [name, setName] = useState("");
  const [extension, setExtension] = useState("");
  const [recursive, setRecursive] = useState(false);
  const request = useRef(0);
  const read = (cursor: string | null) => call<StoragePage>("list_files", { snapshot_id: snapshot.id, node_id: nodeId, limit: 100, cursor, sort: "allocated_desc", name_filter: name || null, extension_filter: extension || null, recursive });
  const load = async (shown: StoragePage | null) => {
    const mine = ++request.current;
    try {
      const page = await read(shown?.next_cursor ?? null);
      if (request.current === mine && sameSnapshot(page, snapshot)) setFiles(shown ? appendPage(shown, page) : page);
    } catch (failure) { if (request.current === mine) onError(storageErrorText(failure)); }
  };
  useEffect(() => { setFiles(null); void load(null); return () => { request.current++; }; }, [call, snapshot, nodeId, name, extension, recursive]);
  return <section ref={section} aria-label={t("storage.files")}>
    <h3>{files === null ? t("common.loading") : files.total_count === null ? t("storage.filesUnknown") : t("storage.filesCount", { count: files.total_count })}</h3>
    <div className="storage-line storage-wrap storage-filters">
      <input placeholder={t("storage.fileName")} value={name} onChange={event => setName(event.target.value)} aria-label={t("storage.fileNameFilter")} />
      <input placeholder={t("storage.extension")} value={extension} onChange={event => setExtension(event.target.value)} aria-label={t("storage.extensionFilter")} />
      <label><input type="checkbox" checked={recursive} onChange={event => setRecursive(event.target.checked)} />{t("storage.includeNested")}</label>
    </div>
    <ul className="storage-level">{files?.items.map(file => <li key={file.id}><button type="button" className="storage-row" title={file.name} aria-label={file.name} onClick={() => onOpen(file)} data-node-id={file.id}>
      <Icon name="file" size={13} /><span className="storage-grow storage-ellipsis">{file.name}</span><span className="storage-size">{formatBytes(file.allocated_bytes)}</span></button></li>)}</ul>
    {files?.next_cursor && <button type="button" className="storage-more" onClick={() => void load(files)}>{t("storage.moreFiles")}</button>}
  </section>;
}
