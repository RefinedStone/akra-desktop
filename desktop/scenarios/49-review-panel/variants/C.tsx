// 시안 C · 이어 읽기: 모든 파일의 변경이 한 문서처럼 이어진다. 위에는 조작이 없다. 아래 막대 하나가 변경, 파일, 보기, 다음 할 일을 갖는다.
import { useEffect, useRef, useState } from "react";

import { DiffCounts } from "../../../src/renderer/conversation/DiffView";
import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { FILES, startAt } from "../core";
import { Commits, FileMenu, Find, Hunks, Next, Path, Pop, Seen, Stepper, Steps, Tags, useReview, ViewMenu, Where } from "../shared";

export function ReviewC({ stage }: VariantProps) {
  const review = useReview(stage);
  const { files, reviewed } = review;
  /** 다시 펼친 본 파일이다. 본 파일은 접힌다. */
  const [unfolded, setUnfolded] = useState<ReadonlySet<string>>(new Set());
  const list = useRef<HTMLDivElement>(null);
  const shown = (path: string) => !reviewed.has(path) || unfolded.has(path);
  const stops = files.filter((file) => shown(file.path)).flatMap((file) => file.hunks.map((_, hunk) => ({ path: file.path, hunk })));
  const at = Math.max(0, stops.findIndex((stop) => stop.path === review.open && stop.hunk === review.hunk));
  const scrollTo = (path: string) => requestAnimationFrame(() => list.current?.querySelector(`[data-path="${path}"]`)?.scrollIntoView({ block: "start" }));
  const jump = (path: string) => { setUnfolded((before) => new Set(before).add(path)); review.show(path); scrollTo(path); };
  useEffect(() => { const { open } = startAt(stage); if (open) scrollTo(open); }, [stage]);
  return (
    <section className="c49" data-testid="c49-c">
      <div ref={list} className="c49-doc">{files.map((file) => {
        const open = shown(file.path);
        return <article key={file.path} data-path={file.path}>
          <header className="c49-row c49-top">
            <button type="button" className="c49-name" aria-expanded={open} data-testid={`c49-file-${file.path}`}
              onClick={() => { if (open) { if (!reviewed.has(file.path)) review.toggle(file.path); setUnfolded((before) => new Set([...before].filter((path) => path !== file.path))); } else jump(file.path); }}>
              <Icon name={open ? "chevronDown" : "chevronRight"} size={13} /><Path path={file.path} />
            </button>
            <Tags file={file} /><DiffCounts added={file.added} removed={file.removed} />
            <Seen review={review} path={file.path} onSeen={() => setUnfolded((before) => new Set([...before].filter((path) => path !== file.path)))} />
            <FileMenu file={file} />
          </header>
          {open && <Hunks file={file} wrap={review.wrap} current={file.path === review.open ? review.hunk : null} />}
        </article>;
      })}</div>
      <Commits />
      <footer className="c49-bar c49-foot">
        <Pop testId="c49-files" title="파일 목록과 전달 단계" up className="chip-button" label={<>파일 · 검토 {reviewed.size}/{FILES.length}</>}>{(close) => <>
          <div className="c49-bar"><Where review={review} /></div><div className="c49-bar"><Steps review={review} /></div><div className="c49-bar"><Find review={review} /></div>
          {files.map((file) => <button key={file.path} type="button" className="c49-item" onClick={() => { close(); jump(file.path); }}>
            <span className="c49-mark">{reviewed.has(file.path) && <Icon name="check" size={13} />}</span><Path path={file.path} /><DiffCounts added={file.added} removed={file.removed} /></button>)}
        </>}</Pop>
        {stops.length > 0 && <Stepper what="변경" at={at} total={stops.length} onGo={(index) => { const stop = stops[index]!; review.show(stop.path, stop.hunk); }} />}
        <span className="c49-end"><ViewMenu review={review} stage={stage} up /><Next review={review} onShow={jump} /></span>
      </footer>
    </section>
  );
}
