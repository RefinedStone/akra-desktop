import { useState } from "react";
import { useDesktopStore } from "../session/desktopStore";
import type { EvidencePreview } from "../../shared/evidencePreview";

export type RunEvidenceReview = (confirm: () => Promise<void>) => Promise<void>;

export function EvidencePreviewButton({ target, runReview }: {
  readonly target: Omit<EvidencePreview, "workspace">;
  readonly runReview?: RunEvidenceReview;
}) {
  const workspace = useDesktopStore((state) => state.kernel.phase === "attached" ? state.kernel.workspace : null);
  const [status, setStatus] = useState<"idle" | "pending" | "failed">("idle");
  const open = globalThis.window?.akra?.openEvidencePreview;
  if (!open || !workspace) return null;
  const show = async (review?: "pass" | "fail") => {
    setStatus("pending");
    try {
      if (review && runReview) await runReview(() => open({ workspace, ...target }, review));
      else await open({ workspace, ...target });
      setStatus("idle");
    } catch (error) {
      if (!(error instanceof Error)) throw error;
      setStatus("failed");
    }
  };
  return <><button type="button" className="button" disabled={status === "pending"} onClick={() => void show()}>증거 열기</button>
    {runReview && <><button type="button" className="button" disabled={status === "pending"} onClick={() => void show("pass")}>증거 보고 통과로 확인</button>
      <button type="button" className="button" disabled={status === "pending"} onClick={() => void show("fail")}>증거 보고 실패로 확인</button></>}
    {status === "failed" && <span role="status">증거를 열 수 없습니다. 현재 기준을 다시 조회하세요.</span>}</>;
}
