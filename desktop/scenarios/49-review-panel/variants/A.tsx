// 시안 A · 한 줄로 모으기: 지금처럼 파일을 목록 안에서 펼친다. 줄 넷(위치, 도구, 비교와 찾기, 원문 범위)을 머리 한 줄과 메뉴 둘로 모은다.
import { useState } from "react";

import { DiffCounts } from "../../../src/renderer/conversation/DiffView";
import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { Commits, FileMenu, Find, Hunks, Next, Path, Seen, Stepper, Steps, Tags, useReview, ViewMenu, Where } from "../shared";

export function ReviewA({ stage }: VariantProps) {
  const review = useReview(stage);
  const [finding, setFinding] = useState(false);
  return (
    <section className="c49" data-testid="c49-a">
      <header className="c49-bar c49-top">
        <Where review={review} />
        <span className="c49-end">
          <button type="button" className="icon-button" title="파일 찾기" aria-label="파일 찾기" aria-pressed={finding} onClick={() => { setFinding(!finding); review.setQuery(""); }}><Icon name="search" size={15} /></button>
          <ViewMenu review={review} stage={stage} />
        </span>
        {finding && <Find review={review} focus />}
      </header>
      <div className="c49-bar"><Steps review={review} /><span className="c49-end"><Next review={review} onShow={review.show} /></span></div>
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
