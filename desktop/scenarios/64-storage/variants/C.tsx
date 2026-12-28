// 시안 C · 지도 먼저: 면적이 크기이다. 두 층을 함께 그리고, 누르면 그 폴더로 들어간다. 색은 폴더의 종류이다.
import { useState } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { formatBytes, treemapTiles, type TreemapTile } from "../../../src/renderer/storage/storageNumbers";
import type { StorageNode } from "../../../src/renderer/storage/storageTypes";
import { childrenOf, nodeOf, ROOT, sizeOf } from "../core";
import { Crumbs, FolderFacts, Frame, guessOf, repositoryOf, skipSingle, Unseen, useAnalysis } from "../shared";

const KINDS = { guess: "다시 만들 수 있어 보임", git: "Git 폴더", other: "그 밖" } as const;
const kindOf = (node: StorageNode): keyof typeof KINDS => guessOf(node) ? "guess" : repositoryOf(node) ? "git" : "other";
const place = ({ x, y, width, height }: TreemapTile) => ({ left: `${x}%`, top: `${y}%`, width: `${width}%`, height: `${height}%` });

function Tile({ tile, depth, onOpen }: { tile: TreemapTile; depth: number; onOpen(node: StorageNode): void }) {
  const node = tile.id ? nodeOf(tile.id) : null;
  if (!node) return null;
  const folder = node.kind === "directory" ? skipSingle(node) : null;
  const inner = depth === 0 && folder ? childrenOf(folder.id) : [];
  const text = <>{folder?.name ?? node.name} <small>{formatBytes(tile.amount)}</small></>;
  return <div className="st-tile" data-kind={folder ? kindOf(folder) : "other"} style={place(tile)} title={`${folder?.name ?? node.name} · ${formatBytes(tile.amount)}`}>
    {folder ? <button type="button" onClick={() => onOpen(folder)} data-testid={`storage-open-${folder.name}`}>{text}</button> : <span>{text}</span>}
    {inner.length > 1 && <div className="st-inner">{treemapTiles(folder!, inner).map((each) => <Tile key={each.id} tile={each} depth={1} onOpen={onOpen} />)}</div>}
  </div>;
}

export function StorageC({ stage }: VariantProps) {
  const analysis = useAnalysis(stage);
  const [at, setAt] = useState(ROOT);
  const children = childrenOf(at.id).filter((node) => sizeOf(node) > 0n);
  return <Frame analysis={analysis}>
    <Crumbs at={at} onOpen={setAt} />
    {/* 하위 폴더가 없으면 지도는 사각형 하나이다. 그리지 않는다. */}
    {children.some(({ kind }) => kind === "directory") && <><div className="st-map">{treemapTiles(at, children).map((tile) => <Tile key={tile.id} tile={tile} depth={0} onOpen={setAt} />)}</div>
    <div className="st-legend">{(Object.keys(KINDS) as (keyof typeof KINDS)[]).map((kind) => <span key={kind}><i data-kind={kind} />{KINDS[kind]}</span>)}</div></>}
    <div className="st-under">{at.id === ROOT.id ? <Unseen /> : <FolderFacts node={at} />}</div>
  </Frame>;
}
