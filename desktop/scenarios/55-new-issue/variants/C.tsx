// 시안 C · 넓은 창: 왼쪽에서 쓰고 오른쪽에서 공유본을 본다. 대화를 가린다. 고른 뒤에 옮기거나 지운다.
import { useEffect, useRef } from "react";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { Automation, Bar, BodyField, errorOf, Head, MaskTools, Outcome, Publish, sectionsOf, SharedCopy, TitleField, useArea, useIssue } from "../shared";

export function IssueC(props: VariantProps) {
  const issue = useIssue(props);
  const { area, focus } = useArea();
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => { dialog.current?.showModal(); }, []);
  const { opened, shared, text } = issue;
  const sections = opened && sectionsOf(opened, text.body);
  return <dialog ref={dialog} className="ni ni-wide" aria-label="새 이슈" onCancel={(event) => { event.preventDefault(); void issue.close(); }}>
    <Head issue={issue} />
    {!opened ? <p className="muted ni-body">{issue.message ?? "템플릿을 읽는 중…"}</p> : !issue.editable ? <div className="ni-body"><Outcome issue={issue} /></div> : <>
      <div className="ni-columns">
        <div className="ni-body" data-testid="ni-write">
          <TitleField issue={issue} focus={focus} error={errorOf(shared?.errors, null)} />
          {sections ? sections.map((section) => <BodyField key={section.label} issue={issue} focus={focus} section={section} error={errorOf(shared?.errors, section.label)} />) : <BodyField issue={issue} focus={focus} />}
          <MaskTools issue={issue} area={area} />
        </div>
        <div className="ni-body ni-right" data-testid="ni-review"><p className="muted">이 내용이 {issue.name} 에 그대로 올라갑니다.</p><SharedCopy issue={issue} /><Automation issue={issue} /></div>
      </div>
      <Bar issue={issue}><Publish issue={issue} /></Bar>
    </>}
  </dialog>;
}
