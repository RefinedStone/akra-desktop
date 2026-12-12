import { useEffect, useRef, useState } from "react";
import { toolHostText, type ToolHostList } from "../session/akraExecution";
import type { DesktopSession } from "../session/desktopSession";

export type ChatStart = { mode: "chat" | "goal"; draft?: string };

export function NewChatDialog({ start, session, create, close }: {
  start: ChatStart; session: DesktopSession;
  create(device: string | null, draft: string): Promise<void>; close(): void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [hosts, setHosts] = useState<ToolHostList | null>(null);
  const [device, choose] = useState("");
  const [copy, setCopy] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const goal = start.mode === "goal";
  const title = goal ? "새 대화에서 목표 만들기" : "ChatGPT로 대화";
  useEffect(() => {
    const node = dialog.current!;
    node.showModal();
    node.querySelector<HTMLButtonElement>("button")?.focus();
    return () => node.close();
  }, []);
  useEffect(() => {
    let active = true;
    session.listToolHosts().then(list => {
      if (active) setHosts(list);
    }, () => {
      if (!active) return;
      setHosts({ hosts: [], defaultToolHost: null });
      setError("기기 목록을 불러오지 못했습니다. 도구 없이 시작할 수 있습니다.");
    });
    return () => { active = false; };
  }, [session]);
  return <dialog ref={dialog} className="automation-confirm chat-start" aria-label={title}
    onCancel={event => { event.preventDefault(); if (!pending) close(); }}>
    <h3>{title}</h3>
    <label>실행 위치
      <select disabled={!hosts || pending} value={device} onChange={event => choose(event.target.value)}>
        <option value="">{hosts ? "도구 없음" : "기기 확인 중…"}</option>
        {hosts?.hosts.map(host => <option key={host.id} value={host.id}>{toolHostText(host)}</option>)}
      </select>
    </label>
    {device && <p>선택한 기기에서 도구가 Akra 승인과 샌드박스 없이 실행됩니다.</p>}
    {goal && <p>자동 실행은 꺼져 있습니다. 계획은 다음 화면에서 직접 요청하세요.</p>}
    {goal && start.draft?.trim() && <label>
      <input type="checkbox" checked={copy} disabled={pending} onChange={event => setCopy(event.target.checked)} />
      현재 목표 초안만 복사
      <strong>{start.draft}</strong>
    </label>}
    {error && <p role="alert">{error}</p>}
    <div className="goal-actions">
      <button type="button" className="button" disabled={pending} onClick={close}>취소</button>
      <button type="button" className="button primary" disabled={!hosts || pending} onClick={() => {
        setPending(true);
        void create(device || null, copy ? start.draft ?? "" : "").catch(cause => {
          setPending(false);
          setError(cause instanceof Error ? cause.message : String(cause));
        });
      }}>{pending ? "만드는 중…" : "새 대화 만들기"}</button>
    </div>
  </dialog>;
}
