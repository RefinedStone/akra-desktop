import { useEffect, useRef, useState } from "react";
import { t } from "../../shared/i18n";
import { toolHostText, type ToolHostList } from "../session/akraExecution";
import type { DesktopSession } from "../session/desktopSession";

/** `again` 는 취소한 목표를 다시 시작하는 것이다: 글을 옮기고, 그 목표를 하던 기기를 고른 채로 연다. */
export type ChatStart = { mode: "chat" | "goal"; draft?: string; again?: { device: string } };

export function NewChatDialog({ start, session, create, close }: {
  start: ChatStart; session: DesktopSession;
  create(device: string | null, draft: string): Promise<void>; close(): void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [hosts, setHosts] = useState<ToolHostList | null>(null);
  const [device, choose] = useState("");
  const [copy, setCopy] = useState(!!start.again);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const goal = start.mode === "goal";
  const title = goal ? t("work.goalInNewChat") : t("common.chatWithChatgpt");
  useEffect(() => {
    const node = dialog.current!;
    node.showModal();
    node.querySelector<HTMLButtonElement>("button")?.focus();
    return () => node.close();
  }, []);
  useEffect(() => {
    let active = true;
    session.listToolHosts().then(list => {
      if (!active) return;
      setHosts(list);
      if (list.hosts.some(host => host.id === start.again?.device)) choose(start.again!.device);
    }, () => {
      if (!active) return;
      setHosts({ hosts: [], defaultToolHost: null });
      setError(t("work.devicesFailed"));
    });
    return () => { active = false; };
  }, [session]);
  return <dialog ref={dialog} className="confirm-dialog chat-start" aria-label={title}
    onCancel={event => { event.preventDefault(); if (!pending) close(); }}>
    <h3>{title}</h3>
    <label>{t("work.runLocation")}
      <select disabled={!hosts || pending} value={device} onChange={event => choose(event.target.value)}>
        <option value="">{hosts ? t("common.noTools") : t("work.checkingDevices")}</option>
        {hosts?.hosts.map(host => <option key={host.id} value={host.id}>{toolHostText(host)}</option>)}
      </select>
    </label>
    {device && <p>{t("work.toolsWithoutSandbox")}</p>}
    {goal && <p>{t("work.autoIsOff")}</p>}
    {goal && start.draft?.trim() && <label>
      <input type="checkbox" checked={copy} disabled={pending} onChange={event => setCopy(event.target.checked)} />
      <span>{t("work.copyDraftOnly")}<strong>{start.draft}</strong></span>
    </label>}
    {error && <p role="alert">{error}</p>}
    <div className="goal-actions">
      <button type="button" className="button" disabled={pending} onClick={close}>{t("common.cancel")}</button>
      <button type="button" className="button primary" disabled={!hosts || pending} onClick={() => {
        setPending(true);
        setError("");
        void create(device || null, copy ? start.draft ?? "" : "").catch(cause => {
          setPending(false);
          setError(cause instanceof Error ? cause.message : String(cause));
        });
      }}>{pending ? t("work.creating") : t("work.makeNewChat")}</button>
    </div>
  </dialog>;
}
