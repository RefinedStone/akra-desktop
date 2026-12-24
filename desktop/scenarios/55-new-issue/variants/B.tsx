// 시안 B · 한 장과 탭: 본문은 지금처럼 Markdown 한 칸이다. "공유본" 탭에서만 만든다. 고른 뒤에 옮기거나 지운다.
import { useEffect, useRef, useState } from "react";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { Automation, Bar, BodyField, Head, MaskTools, Outcome, Problems, Publish, SharedCopy, TitleField, useArea, useIssue } from "../shared";

export function IssueB(props: VariantProps) {
  const issue = useIssue(props);
  const [tab, setTab] = useState<"write" | "copy">(props.stage === "ready" ? "copy" : "write");
  const { area, focus } = useArea();
  const root = useRef<HTMLDivElement>(null);
  const body = useRef<HTMLTextAreaElement>(null);
  // 만든 뒤에 다시 쓰면 쓰기부터이다.
  useEffect(() => { if (issue.opened && !issue.editable) setTab("write"); }, [issue.opened, issue.editable]);
  if (!issue.opened) return <div className="ni"><Head issue={issue} /><p className="muted ni-body">{issue.message ?? "템플릿을 읽는 중…"}</p></div>;
  if (!issue.editable) return <div className="ni"><Head issue={issue} /><div className="ni-body"><Outcome issue={issue} /></div></div>;
  const go = (label: string | null) => {
    if (label === null) { root.current?.querySelector<HTMLInputElement>('[data-testid="ni-title"]')?.focus(); return; }
    const head = issue.text.body.indexOf(`## ${label}`);
    const at = head < 0 ? issue.text.body.length : head + label.length + 4;
    body.current?.focus(); body.current?.setSelectionRange(at, at);
  };
  return <div className="ni" ref={root}>
    <Head issue={issue} />
    <div className="ni-tabs" role="tablist">
      <button type="button" role="tab" aria-selected={tab === "write"} onClick={() => setTab("write")} data-testid="ni-tab-write">쓰기</button>
      <button type="button" role="tab" aria-selected={tab === "copy"} onClick={() => setTab("copy")} data-testid="ni-tab-copy">공유본</button>
    </div>
    {tab === "write" ? <div className="ni-body" data-testid="ni-write">
      <TitleField issue={issue} focus={focus} /><BodyField issue={issue} focus={focus} input={body} /><MaskTools issue={issue} area={area} /><Problems issue={issue} go={go} />
    </div> : <div className="ni-body" data-testid="ni-review"><SharedCopy issue={issue} /><Automation issue={issue} /></div>}
    <Bar issue={issue}>{tab === "write" ? <button type="button" className="button primary" disabled={!issue.shared} onClick={() => setTab("copy")} data-testid="ni-next">공유본 보기</button> : <Publish issue={issue} />}</Bar>
  </div>;
}
