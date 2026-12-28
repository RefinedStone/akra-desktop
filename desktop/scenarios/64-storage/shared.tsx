// plan 64 의 고른 시안 A 의 조각이다. 분석과 취소는 이 화면 안에서만 바뀐다. 파일을 지우는 단추는 없다.
import { type ReactNode, useEffect, useState } from "react";

import { addToDraft } from "../../src/renderer/conversation/addToDraft";
import { Icon } from "../../src/renderer/design/icons";
import { formatBytes, formatRatio } from "../../src/renderer/storage/storageNumbers";
import { REASONS, reasonGroups } from "../../src/renderer/storage/storageReasons";
import type { StorageNode } from "../../src/renderer/storage/storageTypes";
import { ancestorsOf, ANALYZED_AT, CAPACITY, childrenOf, filesOf, FREE, pathOf, PROGRESS, ROOT, sizeOf, VOLUME } from "./core";
import "./storage.css";

export const size = (node: StorageNode) => formatBytes(node.known_allocated_bytes);
export const total = (nodes: readonly StorageNode[]) => formatBytes(nodes.reduce((sum, node) => sum + sizeOf(node), 0n).toString());
const GUESS: Record<string, string> = { candidate_target: "Cargo 의 빌드 결과", candidate_node_modules: "npm 이 설치한 패키지", candidate_library: "Unity 의 캐시" };
export const guessOf = (node: StorageNode): string | null => GUESS[node.classification[0]?.kind ?? ""] ?? null;
const has = (node: StorageNode, code: string) => node.protection.find((reason) => reason.code === code);
export const isWorktree = (node: StorageNode) => has(node, "linked_worktree") !== undefined;
export const branchOf = (node: StorageNode) => has(node, "branch")?.detail ?? null;
/** 이 폴더이거나 이 폴더가 든 Git 폴더이다. 지우기 전에 볼 점은 거기에 있다. */
export const repositoryOf = (node: StorageNode): StorageNode | null => ancestorsOf(node.id).reverse().find((each) => each.protection.length > 0) ?? null;
/** 저장소의 종류를 말하는 것은 뺀다: 그것은 확인할 일이 아니라 이 폴더가 무엇인지이다. */
const IDENTITY = new Set(["linked_worktree", "main_checkout"]);
const codesOf = (node: StorageNode) => reasonGroups(node.protection).filter(({ kind }) => kind === "check").flatMap(({ reasons }) => reasons).map(({ code }) => code).filter((code) => !IDENTITY.has(code));
export const checksOf = (node: StorageNode): string[] => codesOf(node).map((code) => REASONS[code]!.title);
/** 지금 누가 쓰는 중이라는 관측이다. 저장소 안의 폴더에서는 이것을 앞세우고, 커밋과 파일의 상태는 흐리게 보인다. */
const IN_USE = new Set(["active_session", "repository_active_session", "git_operation_locked"]);
/** 이 폴더를 비우기 전에 볼 점과, 이 폴더가 든 저장소의 나머지 점이다. */
export function concerns(node: StorageNode): { repository: StorageNode | null; checks: string[]; others: string[] } {
  const repository = repositoryOf(node), codes = repository ? codesOf(repository) : [];
  const mine = repository?.id === node.id ? codes : codes.filter((code) => IN_USE.has(code));
  return { repository, checks: mine.map((code) => REASONS[code]!.title), others: codes.filter((code) => !mine.includes(code)).map((code) => REASONS[code]!.title) };
}
/** 확인하지 못한 점이다. 볼 점이 없다는 말과 섞지 않는다. */
export const unknownsOf = (node: StorageNode): string[] => reasonGroups(node.protection).filter(({ kind }) => kind === "unknown").flatMap(({ reasons }) => reasons).map(({ code }) => REASONS[code]!.title);
/** 폴더 하나만 있는 층은 건너뛴다: `Users \ minji`. */
export function skipSingle(node: StorageNode): StorageNode {
  const [only, ...rest] = childrenOf(node.id);
  return only?.kind === "directory" && rest.length === 0 ? skipSingle(only) : node;
}
const between = (from: StorageNode, to: StorageNode) => ancestorsOf(to.id).slice(ancestorsOf(from.id).length - 1).map(({ name }) => name).join(" \\ ");

export type Phase = "first" | "running" | "done" | "nodrive";
export interface Analysis { phase: Phase; at: number; start(): void; cancel(): void }
export function useAnalysis(stage: string): Analysis {
  const [state, setState] = useState<{ phase: Phase; at: number; back: Phase }>(() => ({ phase: stage === "folder" ? "done" : stage as Phase, at: ANALYZED_AT, back: "first" }));
  const [pressed, setPressed] = useState(false);
  useEffect(() => {
    // 단계 `running` 은 멈춰 둔다. 단추를 눌렀을 때에만 끝까지 간다.
    if (state.phase !== "running" || !pressed) return;
    const timer = setTimeout(() => setState({ phase: "done", at: Date.now(), back: "done" }), 2_000);
    return () => clearTimeout(timer);
  }, [state.phase, pressed]);
  return {
    phase: state.phase, at: state.at,
    start: () => { setPressed(true); setState((old) => ({ ...old, phase: "running", back: old.phase })); },
    cancel: () => setState((old) => ({ ...old, phase: old.back })),
  };
}

function ago(at: number): string {
  const minutes = Math.floor((Date.now() - at) / 60_000);
  return minutes < 1 ? "방금 분석" : minutes < 60 ? `${minutes}분 전 분석` : `${Math.floor(minutes / 60)}시간 전 분석`;
}

/** 패널의 머리이다: 디스크의 남은 공간과 분석의 상태. */
export function Frame({ analysis, children }: { analysis: Analysis; children: ReactNode }) {
  const { phase, at, start, cancel } = analysis;
  if (phase === "nodrive") return <section className="st" data-testid="storage-look"><div className="st-empty">
    <strong>이 PC 의 디스크는 아직 분석할 수 없습니다.</strong>
    <p>지금은 Windows 의 로컬 드라이브만 분석합니다.</p>
  </div></section>;
  const used = BigInt(CAPACITY) - BigInt(FREE), share = Number(used * 1000n / BigInt(CAPACITY)) / 10;
  return <section className="st" data-testid="storage-look">
    <header className="st-disk">
      <div className="st-line"><strong>{VOLUME.label}</strong><span className="st-grow">{formatBytes(FREE)} 남음 <span className="muted">/ {formatBytes(CAPACITY)}</span></span>
        {phase === "done" && <><span className="muted">{ago(at)}</span><button type="button" onClick={start} data-testid="storage-scan">다시 분석</button></>}</div>
      <div className="st-meter" role="img" aria-label={`${share}% 사용`}><span style={{ width: `${share}%` }} /></div>
    </header>
    {phase === "first" && <div className="st-empty">
      <strong>무엇이 디스크를 채웠는지 봅니다.</strong>
      <p>폴더의 이름과 크기, Git 의 상태를 읽습니다. 파일의 내용은 읽지 않고, 파일을 바꾸거나 지우지 않습니다.</p>
      <button type="button" className="primary" onClick={start} data-testid="storage-scan">{VOLUME.label} 분석</button>
    </div>}
    {phase === "running" && <div className="st-empty" role="status">
      <strong>분석하고 있습니다.</strong>
      <p>지금까지 파일 {PROGRESS.files_scanned.toLocaleString("ko")}개, 폴더 {PROGRESS.directories_scanned.toLocaleString("ko")}개를 보았습니다. 패널을 닫아도 계속합니다.</p>
      <p>다른 창도 같은 분석을 봅니다. 취소하면 모든 창에서 멈춥니다.</p>
      <button type="button" onClick={cancel} data-testid="storage-cancel">분석 취소</button>
    </div>}
    {phase === "done" && children}
  </section>;
}

/** 이 폴더를 비우는 공식 명령이다. Akra 는 실행하지 않는다. 없으면 `null` 이다. */
function commandOf(node: StorageNode): string | null {
  const path = pathOf(node.id);
  if (node.classification[0]?.kind === "candidate_target") return `cargo clean --manifest-path "${path.slice(0, -"target".length)}Cargo.toml"`;
  return isWorktree(node) ? `git -C "C:\\Users\\minji\\work\\shop-api" worktree remove "${path}"` : null;
}

/** 폴더 하나의 사실, 지우기 전에 볼 점, 할 일이다. */
export function FolderFacts({ node, heading = true }: { node: StorageNode; heading?: boolean }) {
  const [said, setSaid] = useState<string | null>(null);
  useEffect(() => setSaid(null), [node.id]);
  const guess = guessOf(node), command = commandOf(node), { repository, checks, others } = concerns(node);
  const own = repository?.id === node.id, unknowns = repository ? unknownsOf(repository) : [];
  return <div className="st-facts" data-testid="storage-facts">
    {heading && <div className="st-line"><strong className="st-grow st-ellipsis">{node.name}</strong><strong>{size(node)}</strong></div>}
    <code className="st-path">{pathOf(node.id)}</code>
    <p className="muted">{[!heading && size(node), node.parent_id && `위 폴더의 ${formatRatio(node.ratio)}`, guess && `${guess}로 보입니다. 이름과 옆의 파일로 짐작했습니다`].filter(Boolean).join(" · ")}</p>
    {repository && <div className="st-box">
      <span><strong>{own ? isWorktree(node) ? "Git worktree" : "Git 저장소" : `${repository.name} 안에 있습니다`}</strong> <span className="muted">{branchOf(repository)}</span></span>
      {checks.map((title) => <span key={title} className="st-warn">{title}</span>)}
      {others.length > 0 && <span className="muted">저장소에서 확인할 점: {others.join(", ")}</span>}
      {unknowns.length > 0 && <span className="muted">확인하지 못한 점: {unknowns.join(", ")}</span>}
    </div>}
    <div className="st-line st-wrap">
      <button type="button" onClick={() => setSaid("제품에서는 탐색기가 이 폴더를 고른 채로 열립니다.")} data-testid="storage-reveal">탐색기에서 보기</button>
      <button type="button" onClick={() => { addToDraft((draft, text) => `${draft}${draft ? "\n\n" : ""}${text}`, `${pathOf(node.id)} 폴더(${size(node)})를 지워도 되는지 확인해 줘.`); setSaid("입력창에 넣었습니다. 보내기는 직접 합니다."); }} data-testid="storage-ask">대화에서 묻기</button>
    </div>
    {command && <div className="st-command"><span className="muted">직접 비울 때 쓰는 명령입니다. Akra 는 실행하지 않습니다.</span>
      <div className="st-line"><code className="st-grow st-path">{command}</code><button type="button" onClick={() => { void navigator.clipboard.writeText(command).then(() => setSaid("명령을 복사했습니다."), () => setSaid("복사하지 못했습니다. 글을 직접 고르세요.")); }} data-testid="storage-copy">복사</button></div></div>}
    {said && <p role="status" className="st-said">{said}</p>}
  </div>;
}

/** 지금 폴더의 자리이다. 누르면 그 층으로 간다. */
export function Crumbs({ at, onOpen }: { at: StorageNode; onOpen(node: StorageNode): void }) {
  return <nav className="st-crumbs" aria-label="폴더의 자리">{ancestorsOf(at.id).map((node, index, all) => <span key={node.id}>{index > 0 && <Icon name="chevronRight" size={11} />}
    {index === all.length - 1 ? <strong aria-current="true">{node.name}</strong> : <button type="button" onClick={() => onOpen(node)}>{node.name}</button>}</span>)}</nav>;
}

export function Chips({ node }: { node: StorageNode }) {
  const guess = guessOf(node), checks = checksOf(node);
  return <>{guess && <span className="st-chip">{guess}</span>}{isWorktree(node) && <span className="st-chip">worktree</span>}{checks.length > 0 && <span className="st-chip st-warn">확인할 점 {checks.length}</span>}</>;
}

/** 한 층의 폴더와 파일이다. 큰 것부터 보이고, 막대는 위 폴더에서 차지하는 만큼이다. */
export function Level({ at, onOpen }: { at: StorageNode; onOpen(node: StorageNode): void }) {
  const folders = childrenOf(at.id).filter(({ kind }) => kind === "directory"), files = filesOf(at.id), direct = childrenOf(at.id).find(({ kind }) => kind === "direct_files");
  const other = (direct ? sizeOf(direct) : 0n) - files.reduce((sum, node) => sum + sizeOf(node), 0n);
  const width = (amount: bigint) => `${sizeOf(at) === 0n ? 0 : Number(amount * 1000n / sizeOf(at)) / 10}%`;
  const rows = [...folders, ...files].sort((left, right) => sizeOf(left) > sizeOf(right) ? -1 : 1);
  return <ul className="st-level">
    {rows.map((node) => {
      const target = node.kind === "directory" ? skipSingle(node) : node;
      const body = <><span className="st-bar" style={{ width: width(sizeOf(node)) }} aria-hidden="true" /><Icon name={node.kind === "directory" ? "folder" : "file"} size={13} />
        <span className="st-grow st-ellipsis">{target === node ? node.name : between(node, target)} <Chips node={target} /></span><span className="st-size">{size(node)}</span></>;
      return <li key={node.id}>{node.kind === "directory" ? <button type="button" className="st-row" onClick={() => onOpen(target)} data-testid={`storage-open-${target.name}`}>{body}</button> : <div className="st-row">{body}</div>}</li>;
    })}
    {other > 0n && <li><div className="st-row"><span className="st-bar" style={{ width: width(other) }} aria-hidden="true" /><Icon name="file" size={13} /><span className="st-grow muted">{files.length ? "그 밖의 파일" : "이 폴더의 파일"}</span><span className="st-size">{formatBytes(other.toString())}</span></div></li>}
  </ul>;
}

/** 디스크가 쓰는 양과 분석이 센 양의 차이이다. 까닭은 여러 가지이므로 하나로 말하지 않는다. */
export function Unseen() {
  const missing = BigInt(CAPACITY) - BigInt(FREE) - sizeOf(ROOT);
  return <p className="muted st-note">디스크 사용량은 분석한 합계보다 {formatBytes(missing.toString())} 많습니다. 읽지 못한 폴더와 파일 시스템이 쓰는 공간이 들어 있을 수 있습니다.</p>;
}
