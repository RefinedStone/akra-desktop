// 시안들이 같이 쓰는 부품이다: 검토 상태, 보기 메뉴, 파일 메뉴, 전달 단계, 변경 한 곳씩의 diff. diff, 커밋, PR 은 제품의 부품이다.
import { useEffect, useRef, useState, type ReactNode } from "react";

import { BranchCommits } from "../../src/renderer/conversation/BranchCommits";
import { DiffBody, DiffCounts } from "../../src/renderer/conversation/DiffView";
import { setDiffStyle, useDiffStyle } from "../../src/renderer/conversation/diffStyle";
import { Icon, type IconName } from "../../src/renderer/design/icons";
import { toast } from "../../src/renderer/session/uiStore";
import { BRANCH, COMPARE, FILES, filesOf, startAt, SUMMARY, WORKSPACE, type Compare, type ReviewFile } from "./core";
import "./review.css";

const mock = (what: string) => toast(`시안입니다. 제품에서는 여기서 "${what}" 를 합니다.`);

/** 시안 안의 검토 상태이다. 실제 제품의 상태(useReviewedFiles 등)는 그대로 쓴다. */
export function useReview(stage: string) {
  const start = startAt(stage);
  const [compare, setCompare] = useState<Compare>("head_worktree");
  const [query, setQuery] = useState("");
  const [reviewed, setReviewed] = useState<ReadonlySet<string>>(new Set(start.reviewed));
  const [open, setOpen] = useState<string | null>(start.open);
  const [hunk, setHunk] = useState(0);
  const [wrap, setWrap] = useState(false);
  const [unreadOnly, setUnreadOnly] = useState(stage === "rest");
  const all = filesOf(compare);
  // 본 파일이라도 펼친 동안에는 남긴다. 다음 할 일이나 대화의 참조가 연 파일이 사라지지 않는다.
  const files = all.filter((file) => file.path.toLowerCase().includes(query.trim().toLowerCase()) && (!unreadOnly || !reviewed.has(file.path) || file.path === open));
  const show = (path: string | null, at = 0) => {
    if (path && !files.some((file) => file.path === path)) { setCompare("head_worktree"); setQuery(""); }
    setOpen(path);
    setHunk(at);
  };
  return {
    compare, setCompare, query, setQuery, reviewed, open, hunk, setHunk, wrap, setWrap, unreadOnly, setUnreadOnly, files, all, show,
    added: all.reduce((sum, file) => sum + file.added, 0), removed: all.reduce((sum, file) => sum + file.removed, 0),
    unread: files.find((file) => !reviewed.has(file.path)) ?? FILES.find((file) => !reviewed.has(file.path)),
    toggle: (path: string) => setReviewed((before) => { const next = new Set(before); if (!next.delete(path)) next.add(path); return next; }),
  };
}
export type Review = ReturnType<typeof useReview>;

export function Pop({ label, title, testId, startOpen = false, children }: {
  label: ReactNode; title: string; testId: string; startOpen?: boolean; children(close: () => void): ReactNode;
}) {
  const [open, setOpen] = useState(startOpen);
  const close = () => setOpen(false);
  return (
    <span className="c49-anchor" onKeyDown={(event) => { if (event.key === "Escape") close(); }}>
      <button type="button" className="icon-button" title={title} aria-label={title} aria-expanded={open} data-testid={testId} onClick={() => setOpen(!open)}>{label}</button>
      {open && <><div className="backdrop" onClick={close} /><div className="c49-menu" data-testid={`${testId}-list`}>{children(close)}</div></>}
    </span>
  );
}

function Item({ on, icon, children, onClick }: { on?: boolean; icon?: IconName; children: ReactNode; onClick(): void }) {
  return <button type="button" className="c49-item" aria-pressed={on} onClick={onClick}><span className="c49-mark">{on ? <Icon name="check" size={13} /> : icon && <Icon name={icon} size={13} />}</span>{children}</button>;
}

/** 비교 기준, diff 모양, 새로 고침이다. 지금 줄 셋에 흩어져 있다. 한 번 고르면 오래 두는 것만 있다. */
export function ViewMenu({ review, stage }: { review: Review; stage: string }) {
  const style = useDiffStyle();
  return (
    <Pop testId="c49-view" title="보기 설정" startOpen={stage === "options"} label={<Icon name="sliders" size={15} />}>{(close) => <>
      <h4>비교</h4>
      {COMPARE.map(({ id, label }) => <Item key={id} on={review.compare === id} onClick={() => { review.setCompare(id); close(); }}>{label}</Item>)}
      <h4>모양</h4>
      <Item on={style === "split"} onClick={() => setDiffStyle(style === "split" ? "unified" : "split")}>좌우로 보기</Item>
      <Item on={review.wrap} onClick={() => review.setWrap(!review.wrap)}>긴 줄 바꾸기</Item>
      <hr />
      <Item icon="refresh" onClick={() => { close(); mock("새로 고침"); }}>새로 고침</Item>
    </>}</Pop>
  );
}

/** 파일 하나의 동작이다. 지금 파일 줄의 아이콘 셋과 diff 위의 두 줄에 있다. */
export function FileMenu({ file }: { file: ReviewFile }) {
  const actions: readonly [IconName, string][] = [
    ["pencil", "편집기로 열기"], file.staged ? ["minus", "스테이지 취소"] : ["plus", "스테이지"], ["stack", "일부만 스테이지"],
    ["search", "줄 번호로 원문 보기"], ["undo", "변경 버리기"],
  ];
  return <Pop testId="c49-file-menu" title={`${file.path} 동작`} label={<span aria-hidden>⋯</span>}>{(close) =>
    actions.map(([icon, label]) => <Item key={label} icon={icon} onClick={() => { close(); mock(label); }}>{label}</Item>)
  }</Pop>;
}

/** 비교 기준이 기본이 아니면 늘 보인다: 메뉴 안에 숨은 상태가 목록을 줄인 것을 알린다. */
export function CompareChip({ review }: { review: Review }) {
  if (review.compare === "head_worktree") return null;
  return <button type="button" className="chip-button selected" title="모든 변경으로 돌아가기" onClick={() => review.setCompare("head_worktree")}>
    {COMPARE.find(({ id }) => id === review.compare)?.label}<Icon name="close" size={11} />
  </button>;
}

export function Where({ review }: { review: Review }) {
  return <><span className="c49-branch" title={`이 PC · ${WORKSPACE}`}><Icon name="branch" size={13} />{BRANCH}</span>
    <span className="muted c49-nowrap">{review.all.length}개</span><DiffCounts added={review.added} removed={review.removed} /><CompareChip review={review} /></>;
}

export function Steps({ review }: { review: Review }) {
  const total = FILES.length;
  const count = review.reviewed.size;
  const done = count === total;
  return (
    <ol className="delivery-steps c49-steps" aria-label="전달 단계">
      <li className={done ? "delivery-done" : "delivery-active"} aria-current={done ? undefined : "step"}>{done && <Icon name="check" size={11} />}검토 {count}/{total}</li>
      <li className={done ? "delivery-active" : "delivery-todo"} aria-current={done ? "step" : undefined}>커밋</li>
      {["푸시", "PR", "CI", "병합"].map((label) => <li key={label} className="delivery-todo">{label}</li>)}
    </ol>
  );
}

/** 다음 할 일 하나이다. 찾기와 비교 기준은 진행에 영향을 주지 않는다. */
export function Next({ review, onShow }: { review: Review; onShow(path: string): void }) {
  const { unread } = review;
  return unread
    ? <button type="button" className="button" data-testid="c49-next" onClick={() => onShow(unread.path)}>안 본 파일 열기</button>
    : <button type="button" className="button primary" data-testid="c49-next" onClick={() => mock("커밋할 터미널 열기")}>커밋할 터미널 열기</button>;
}

export function Seen({ review, path, onSeen }: { review: Review; path: string; onSeen?(): void }) {
  const on = review.reviewed.has(path);
  return <button type="button" className={on ? "chip-button c49-seen on" : "chip-button c49-seen"} aria-pressed={on} data-testid="c49-seen"
    onClick={() => { review.toggle(path); if (!on) onSeen?.(); }}>{on && <Icon name="check" size={11} />}봤음</button>;
}

/** 이전/다음 단추와 가운데 글이다. 파일과 변경에 같이 쓴다. */
export function Stepper({ what, at, total, onGo }: { what: string; at: number; total: number; onGo(index: number): void }) {
  return <span className="c49-stepper">
    <button type="button" className="icon-button" title={`이전 ${what}`} aria-label={`이전 ${what}`} disabled={at <= 0} onClick={() => onGo(at - 1)}><Icon name="chevronLeft" size={14} /></button>
    <span className="c49-nowrap">{what} {at + 1}/{total}</span>
    <button type="button" className="icon-button" title={`다음 ${what}`} aria-label={`다음 ${what}`} disabled={at >= total - 1} onClick={() => onGo(at + 1)}><Icon name="chevronRight" size={14} /></button>
  </span>;
}

export function Path({ path }: { path: string }) {
  const cut = path.lastIndexOf("/") + 1;
  return <code className="c49-path" title={path}><span className="muted">{path.slice(0, cut)}</span>{path.slice(cut)}</code>;
}

/** 새 파일과 스테이지 표시이다. 보통의 수정은 표시하지 않는다. */
export function Tags({ file }: { file: ReviewFile }) {
  return <>{file.isNew && <span className="diff-kind git-status-new">새 파일</span>}{file.staged && <span className="badge badge-ok">스테이지</span>}</>;
}

export function Find({ review }: { review: Review }) {
  return <input className="c49-find" aria-label="파일 찾기" placeholder="파일 찾기" value={review.query} onChange={(event) => review.setQuery(event.target.value)} />;
}

/** 본 파일을 목록에서 뺀다. 본 뒤에 다시 바뀐 파일은 "봤음" 이 풀리므로 목록에 돌아온다. */
export function UnreadOnly({ review }: { review: Review }) {
  return <button type="button" className={review.unreadOnly ? "chip-button selected" : "chip-button"} aria-pressed={review.unreadOnly} data-testid="c49-unread-only"
    onClick={() => review.setUnreadOnly(!review.unreadOnly)}>{review.unreadOnly && <Icon name="check" size={11} />}안 본 파일만</button>;
}

/** 파일의 변경을 한 곳씩 그린다. `current` 의 변경으로 간다. */
export function Hunks({ file, wrap, current }: { file: ReviewFile; wrap: boolean; current: number | null }) {
  const active = useRef<HTMLDivElement>(null);
  const first = useRef(true);
  useEffect(() => {
    if (!first.current && current !== null) active.current?.scrollIntoView({ block: "nearest" });
    first.current = false;
  }, [current]);
  return <div className="c49-hunks">{file.hunks.map((hunk, index) =>
    <div key={index} ref={index === current ? active : undefined} className={index === current && file.hunks.length > 1 ? "c49-hunk current" : "c49-hunk"} data-testid="c49-hunk">
      <DiffBody file={hunk} interaction={{ selectedLines: null, onLineSelected: () => undefined, wrap }} />
    </div>)}</div>;
}

/** 제품의 커밋과 PR 이다. */
export function Commits() {
  return <BranchCommits cwd={WORKSPACE} state={{ phase: "loaded", summary: SUMMARY }} git={window.akra} lock={{ busy: false, setBusy: () => undefined }}
    onChanged={() => undefined} onOpenUrl={() => undefined} />;
}
