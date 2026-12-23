// 시안 B · 목록과 파일 하나: 목록에서 파일을 고르면 그 파일만 보인다. diff 위에는 한 줄만 있다. 아래의 "봤음, 다음 파일" 로 차례로 넘긴다.
// 넓은 패널에서는 목록이 왼쪽에 같이 있다.
import { DiffCounts } from "../../../src/renderer/conversation/DiffView";
import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { Commits, CompareChip, FileMenu, Find, Hunks, Next, Path, Stepper, Steps, Tags, useReview, ViewMenu, Where } from "../shared";

export function ReviewB({ stage }: VariantProps) {
  const review = useReview(stage);
  const { file, index, files } = review;
  const seen = file && review.reviewed.has(file.path);
  const go = (step: number) => review.show(files[index + step]?.path ?? null);
  return (
    <section className="c49 c49-box" data-testid="c49-b"><div className="c49-split" data-open={file ? "" : undefined}>
      <div className="c49-side">
        <header className="c49-bar c49-top"><Where review={review} /><span className="c49-end"><ViewMenu review={review} stage={file ? "" : stage} /></span></header>
        <div className="c49-bar"><Steps review={review} /><span className="c49-end"><Next review={review} onShow={review.show} /></span></div>
        <div className="c49-bar"><Find review={review} /></div>
        <ul className="c49-list">{files.map((each) => <li key={each.path}>
          <button type="button" className="c49-row" aria-current={each === file || undefined} data-testid={`c49-file-${each.path}`} onClick={() => review.show(each.path)}>
            <span className="c49-mark">{review.reviewed.has(each.path) ? <Icon name="check" size={13} /> : <i className="c49-dot" />}</span>
            <Path path={each.path} /><Tags file={each} /><DiffCounts added={each.added} removed={each.removed} />
          </button>
        </li>)}</ul>
        <Commits />
      </div>
      {file && <div className="c49-main">
        <header className="c49-bar c49-top">
          <button type="button" className="icon-button c49-back" title="파일 목록" aria-label="파일 목록" data-testid="c49-back" onClick={() => review.show(null)}><Icon name="chevronLeft" size={15} /></button>
          <Path path={file.path} /><Tags file={file} /><DiffCounts added={file.added} removed={file.removed} /><CompareChip review={review} />
          <span className="c49-end">
            {file.hunks.length > 1 && <Stepper what="변경" at={review.hunk} total={file.hunks.length} onGo={review.setHunk} />}
            <ViewMenu review={review} stage={stage} /><FileMenu file={file} />
          </span>
        </header>
        <Hunks key={file.path} file={file} wrap={review.wrap} current={review.hunk} />
        <footer className="c49-bar c49-foot">
          <Stepper what="파일" at={index} total={files.length} onGo={(at) => review.show(files[at]!.path)} />
          <span className="c49-end">
            {seen && <button type="button" className="button" onClick={() => review.toggle(file.path)}>봤음 취소</button>}
            <button type="button" className="button primary" data-testid="c49-seen-next" onClick={() => { if (!seen) review.toggle(file.path); go(1); }}>
              {seen ? "" : "봤음, "}{index < files.length - 1 ? "다음 파일" : "목록으로"}<Icon name="chevronRight" size={13} />
            </button>
          </span>
        </footer>
      </div>}
    </div></section>
  );
}
