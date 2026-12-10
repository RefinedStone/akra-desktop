import { useLayoutEffect, useRef, useState } from "react";

import type { AttentionItem } from "../../shared/kernel-protocol/generated";
import { ApprovalDetails, APPROVAL_TITLE } from "../conversation/ApprovalPrompt";
import type { PendingApproval } from "../conversation/approvals";
import type { AttentionFailurePreview } from "../conversation/attentionFailure";

export type FleetApprovalDecision = (approval: PendingApproval, decision: "accept" | "decline") => void;
export type ReadAttentionFailure = (item: AttentionItem) => Promise<AttentionFailurePreview | null>;

export function FleetApproval({ approval, cwd, onAnswer }: {
  approval: PendingApproval;
  cwd: string;
  onAnswer: FleetApprovalDecision;
}) {
  return (
    <details className="fleet-card" data-testid="fleet-approval">
      <summary>{APPROVAL_TITLE[approval.kind]}</summary>
      <span className="approval-cwd">{approval.cwd ?? cwd}</span>
      <ApprovalDetails approval={approval} />
      {!approval.reason && <p className="muted">요청에 이유가 없습니다.</p>}
      <div className="offer-buttons">
        <button type="button" className="button primary" onClick={() => onAnswer(approval, "accept")}>허용</button>
        <button type="button" className="button" onClick={() => onAnswer(approval, "decline")}>거부</button>
      </div>
    </details>
  );
}

type FailurePreview = "closed" | "loading" | "unavailable" | AttentionFailurePreview;

export function FleetFailure({ item, read }: { item: AttentionItem; read: ReadAttentionFailure }) {
  const [preview, setPreview] = useState<FailurePreview>("closed");
  const request = useRef(0);
  useLayoutEffect(() => () => { request.current++; }, []);
  const show = async (handOff: boolean) => {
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

  return <div data-testid="fleet-failure">
    <div className="offer-buttons">
      <button type="button" className="button" onClick={() => void show(false)} disabled={preview === "loading"}
        aria-expanded={typeof preview === "object"}>엿보기</button>
      <button type="button" className="button" onClick={() => void show(true)} disabled={preview === "loading"}>실패 기록 넘기기</button>
    </div>
    {preview === "loading" && <p role="status">실패한 응답을 읽는 중…</p>}
    {preview === "unavailable" && <p role="status">현재 실패 기록을 확인하지 못했습니다.</p>}
    {typeof preview === "object" && <div className="fleet-card-peek">
      <p>{preview.cwd}</p>
      {preview.error && <p>{preview.error}</p>}
      <p>{preview.answer || "실패한 턴에 응답 본문이 없습니다."}</p>
    </div>}
  </div>;
}
