// 시안 A · 비울 만한 것 먼저: 디스크 전체에서 다시 만들 수 있어 보이는 폴더와 worktree 를 모은다. 폴더를 차례로 보는 화면은 옆 탭이다.
import { useState } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import type { StorageNode } from "../../../src/renderer/storage/storageTypes";
import { ancestorsOf, bigFolders, childrenOf, guessedFolders, pathOf, ROOT, worktrees } from "../core";
import { branchOf, concerns, Crumbs, FolderFacts, Frame, guessOf, Level, size, total, Unseen, useAnalysis } from "../shared";

/** 이름이 같은 폴더가 많으므로 위 폴더의 이름을 함께 쓴다. */
const label = (node: StorageNode) => guessOf(node) ? `${ancestorsOf(node.id).at(-2)!.name} \\ ${node.name}` : node.name;
const inside = (node: StorageNode, parent: StorageNode) => ancestorsOf(node.id).some(({ id }) => id === parent.id);

function Row({ node, about, onOpen }: { node: StorageNode; about: string; onOpen(node: StorageNode): void }) {
  const { checks } = concerns(node);
  return <li><button type="button" className="st-item" onClick={() => onOpen(node)} data-testid={`storage-open-${node.name}`}>
    <span className="st-line"><strong className="st-grow st-ellipsis">{label(node)}</strong><span className="st-size">{size(node)}</span></span>
    <span className="st-about"><span className="st-ellipsis">{about}</span>{checks.length > 0 && <span className="st-warn st-ellipsis">{checks[0]}{checks.length > 1 && ` 외 ${checks.length - 1}`}</span>}</span>
  </button></li>;
}

export function StorageA({ stage }: VariantProps) {
  const analysis = useAnalysis(stage);
  const [view, setView] = useState<"free" | "folders">("free");
  const [opened, setOpened] = useState<StorageNode | null>(null);
  const [at, setAt] = useState(ROOT);
  const guessed = guessedFolders(), trees = worktrees(), big = bigFolders().filter((node) => !guessOf(node));
  // worktree 안의 빌드 결과는 위에서 이미 세었다. 두 번 세지 않는다.
  const treesOnly = trees.flatMap((tree) => childrenOf(tree.id).filter((child) => !guessed.some((node) => inside(node, child))));
  return <Frame analysis={analysis}>
    <div className="st-line st-tabs"><div className="segmented" role="group" aria-label="보는 방법">
      <button type="button" aria-pressed={view === "free"} onClick={() => setView("free")} data-testid="storage-view-free">비울 만한 것</button>
      <button type="button" aria-pressed={view === "folders"} onClick={() => setView("folders")} data-testid="storage-view-folders">모든 폴더</button></div></div>
    {view === "free" ? <div className="st-scroll">
      <h3>다시 만들 수 있어 보이는 폴더 <span>{guessed.length}개 · {total(guessed)}</span></h3>
      <ul>{guessed.map((node) => <Row key={node.id} node={node} about={guessOf(node)!} onOpen={setOpened} />)}</ul>
      <h3>Git worktree <span>{trees.length}개 · 위의 폴더를 빼면 {total(treesOnly)}</span></h3>
      <ul>{trees.map((node) => <Row key={node.id} node={node} about={branchOf(node) ?? ""} onOpen={setOpened} />)}</ul>
      <h3>그 밖의 큰 폴더 <span>{big.length}개</span></h3>
      <ul>{big.map((node) => <Row key={node.id} node={node} about={pathOf(node.id)} onOpen={setOpened} />)}</ul>
      <Unseen />
    </div> : <><Crumbs at={at} onOpen={setAt} /><div className="st-scroll">{at.id !== ROOT.id && <FolderFacts node={at} />}<Level at={at} onOpen={setAt} />{at.id === ROOT.id && <Unseen />}</div></>}
    {opened && <section className="st-cover" aria-label={opened.name}>
      <div className="st-line st-head"><button type="button" onClick={() => setOpened(null)} data-testid="storage-back">목록</button><strong className="st-grow st-ellipsis">{label(opened)}</strong><strong>{size(opened)}</strong></div>
      <div className="st-scroll"><FolderFacts node={opened} heading={false} /><h3>안에 있는 것</h3><Level at={opened} onOpen={(node) => { setOpened(null); setView("folders"); setAt(node); }} /></div>
    </section>}
  </Frame>;
}
