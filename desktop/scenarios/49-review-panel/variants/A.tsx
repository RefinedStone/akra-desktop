// 시안 A · 한 줄로 모으기: 지금처럼 파일을 목록 안에서 펼친다. 흩어진 조작을 머리 한 줄과 메뉴 둘로 모은다.
// 사람이 A 를 고르면서 둘을 더했다: 시안 B 의 늘 보이는 찾기 칸, 본 파일을 목록에서 빼는 "안 본 파일만" (PR #3896).
import { DiffCounts } from "../../../src/renderer/conversation/DiffView";
import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { Commits, FileMenu, Find, Hunks, Next, Path, Seen, Stepper, Steps, Tags, UnreadOnly, useReview, ViewMenu, Where } from "../shared";

export function ReviewA({ stage }: VariantProps) {
  const review = useReview(stage);
  return (
    <section className="c49" data-testid="c49-a">
      <header className="c49-bar c49-top">
        <Where review={review} />
        <span className="c49-end"><ViewMenu review={review} stage={stage} /></span>
      </header>
      <div className="c49-bar"><Steps review={review} /><span className="c49-end"><Next review={review} onShow={review.show} /></span></div>
      <div className="c49-bar"><Find review={review} /><UnreadOnly review={review} /></div>
      {review.files.length === 0 && <p className="muted diff-hint">{review.query.trim() ? "맞는 파일이 없습니다." : "모두 보았습니다."}</p>}
      <div className="c49-files">{review.files.map((file) => {
        const open = file.path === review.open;
        return <article key={file.path} className="c49-file">
          <header className={open ? "c49-row c49-under" : "c49-row"}>
            <button type="button" className="c49-name" aria-expanded={open} data-testid={`c49-file-${file.path}`} onClick={() => review.show(open ? null : file.path)}>
              <Icon name={open ? "chevronDown" : "chevronRight"} size={13} /><Path path={file.path} />
            </button>
            <Tags file={file} /><DiffCounts added={file.added} removed={file.removed} />
            {open && file.hunks.length > 1 && <Stepper what="변경" at={review.hunk} total={file.hunks.length} onGo={review.setHunk} />}
            <Seen review={review} path={file.path} onSeen={() => open && review.show(null)} />
            <FileMenu file={file} />
          </header>
          {open && <Hunks file={file} wrap={review.wrap} current={review.hunk} />}
        </article>;
      })}</div>
      <Commits />
    </section>
  );
}
