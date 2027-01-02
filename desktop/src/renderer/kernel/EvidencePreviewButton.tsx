import { useState } from "react";
import { t } from "../../shared/i18n";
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
  return <><button type="button" className="button" disabled={status === "pending"} onClick={() => void show()}>{t("kernel.openEvidence")}</button>
    {runReview && <><button type="button" className="button" disabled={status === "pending"} onClick={() => void show("pass")}>{t("kernel.evidencePass")}</button>
      <button type="button" className="button" disabled={status === "pending"} onClick={() => void show("fail")}>{t("kernel.evidenceFail")}</button></>}
    {status === "failed" && <span role="status">{t("kernel.evidenceNotOpened")}</span>}</>;
}
