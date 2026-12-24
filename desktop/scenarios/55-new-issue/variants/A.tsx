// 시안 A · 두 단계: 쓰기에서는 템플릿의 섹션마다 칸이 있다. 다음에서 공유본을 보고 만든다. 고른 뒤에 옮기거나 지운다.
import { useEffect, useRef, useState } from "react";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { Automation, Bar, BodyField, errorOf, Head, MaskTools, Outcome, Publish, sectionsOf, SharedCopy, TitleField, useArea, useIssue } from "../shared";

export function IssueA(props: VariantProps) {
  const issue = useIssue(props);
  const [step, setStep] = useState<"write" | "review">(props.stage === "ready" || props.stage === "lost" ? "review" : "write");
  const { area, focus } = useArea();
  const root = useRef<HTMLDivElement>(null);
  const { opened, shared, text } = issue;
  // 만든 뒤에 다시 쓰면 첫 단계부터이다.
  useEffect(() => { if (opened && !issue.editable) setStep("write"); }, [opened, issue.editable]);
  if (!opened) return <div className="ni"><Head issue={issue} /><p className="muted ni-body">{issue.message ?? "템플릿을 읽는 중…"}</p></div>;
  if (!issue.editable) return <div className="ni"><Head issue={issue} /><div className="ni-body"><Outcome issue={issue} /></div></div>;
  const sections = sectionsOf(opened, text.body);
  const errors = shared?.errors;
  const next = () => {
    if (errors?.length === 0) { setStep("review"); return; }
    // 고칠 것이 있으면 넘어가지 않고 첫 자리로 간다.
    issue.setTried(true);
    root.current?.querySelector<HTMLElement>(".ni-field:has(b, i) :is(input, textarea)")?.focus();
  };
  return <div className="ni" ref={root}>
    <Head issue={issue}><ol className="ni-steps"><li aria-current={step === "write" ? "step" : undefined}>1 쓰기</li><li aria-current={step === "review" ? "step" : undefined}>2 확인하고 만들기</li></ol></Head>
    {step === "write" ? <>
      <div className="ni-body" data-testid="ni-write">
        <TitleField issue={issue} focus={focus} error={errorOf(errors, null)} />
        {sections ? sections.map((section) => <BodyField key={section.label} issue={issue} focus={focus} section={section} error={errorOf(errors, section.label)} />) : <BodyField issue={issue} focus={focus} />}
        <MaskTools issue={issue} area={area} />
      </div>
      <Bar issue={issue}><button type="button" className="button primary" disabled={!shared} onClick={next} data-testid="ni-next">다음: 공유본 확인</button></Bar>
    </> : <>
      <div className="ni-body" data-testid="ni-review"><p className="muted">이 내용이 {issue.name} 에 그대로 올라갑니다.</p><SharedCopy issue={issue} /><Automation issue={issue} /></div>
      <Bar issue={issue}><button type="button" className="button" onClick={() => setStep("write")} data-testid="ni-back">고치기</button><Publish issue={issue} /></Bar>
    </>}
  </div>;
}
