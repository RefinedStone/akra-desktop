import { useLayoutEffect, useRef, useState } from "react";

import { t } from "../../shared/i18n";
import type { AttentionItem } from "../../shared/kernel-protocol/generated";
import { ApprovalDetails } from "../conversation/ApprovalPrompt";
import type { PendingApproval } from "../conversation/approvals";
import type { AttentionFailurePreview } from "../conversation/attentionFailure";
import { Icon } from "../design/icons";

export type FleetApprovalDecision = (approval: PendingApproval, decision: "accept" | "decline") => void;
export type ReadAttentionFailure = (item: AttentionItem) => Promise<AttentionFailurePreview | null>;

/** 명령과 이유를 읽지 않고 허용하지 않게 늘 펼쳐 보인다. */
export function FleetApproval({ approval, cwd }: { approval: PendingApproval; cwd: string }) {
  return (
    <div className="fleet-approval" data-testid="fleet-approval">
      {approval.cwd !== null && approval.cwd !== cwd && <span className="approval-cwd">{approval.cwd}</span>}
      <ApprovalDetails approval={approval} />
      {!approval.reason && <p className="muted">{t("views.noReason")}</p>}
    </div>
  );
}

type FailurePreview = "closed" | "loading" | "unavailable" | AttentionFailurePreview;
export interface FailureReader { preview: FailurePreview; show(handOff: boolean): void }

/** 실패 기록은 누를 때만 읽는다. 연결된 저장소의 실패한 턴에만 있다. */
export function useFailureReader(item: AttentionItem | null, read: ReadAttentionFailure): FailureReader {
  const [preview, setPreview] = useState<FailurePreview>("closed");
  const request = useRef(0);
  const revision = item?.revision;
  useLayoutEffect(() => { setPreview("closed"); return () => { request.current++; }; }, [revision]);
  const show = async (handOff: boolean) => {
    if (!item || preview === "loading") return;
    if (typeof preview === "object") {
      if (handOff && !preview.handOff()) setPreview("unavailable");
      else if (!handOff) setPreview("closed");
      return;
    }
    const id = ++request.current;
    setPreview("loading");
    try {
      const details = await read(item);
      if (id !== request.current) return;
      setPreview(!details || (handOff && !details.handOff()) ? "unavailable" : details);
    } catch {
      if (id === request.current) setPreview("unavailable");
    }
  };
  return { preview, show: (handOff) => void show(handOff) };
}

export function FleetFailure({ reader: { preview, show } }: { reader: FailureReader }) {
  const open = typeof preview === "object";
  return <div className="fleet-failure" data-testid="fleet-failure">
    <button type="button" className="fleet-toggle" onClick={() => show(false)} disabled={preview === "loading"} aria-expanded={open}>
      <Icon name={open ? "chevronDown" : "chevronRight"} size={12} />{t("views.failureReason")}</button>
    {preview === "loading" && <p role="status">{t("views.failureLoading")}</p>}
    {preview === "unavailable" && <p role="status">{t("views.failureUnknown")}</p>}
    {open && <div className="fleet-peek">
      <p>{preview.cwd}</p>
      {preview.error && <p>{preview.error}</p>}
      <p>{preview.answer || t("views.failureEmpty")}</p>
    </div>}
  </div>;
}
