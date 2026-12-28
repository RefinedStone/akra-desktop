import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import type { DiagnosticPreview } from "../../shared/diagnostics";
import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { Overlay } from "../design/Overlay";
import { codexVersionNote } from "../session/codexVersion";
import { useDesktopStore } from "../session/desktopStore";
import { useUiStore } from "../session/uiStore";
import "./diagnostics.css";

const close = () => useUiStore.setState({ overlay: null });
const LOG_LABEL = { collected: t("views.logsLimited"), absent: t("views.logsAbsent"), empty: t("views.logsEmpty"), unreadable: t("views.logsUnreadable") };

/** 미리보기와 실제 저장 바이트는 main이 같은 ID로 묶는다. 닫으면 미리보기 권한도 버린다. */
export function DiagnosticsDialog() {
  const [preview, setPreview] = useState<DiagnosticPreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const versionNote = codexVersionNote(useDesktopStore(state => state.versionCheck));
  useEffect(() => {
    let active = true;
    let previewId: string | null = null;
    const gateway = useDesktopStore.getState().gateway;
    void window.akra.diagnostics.preview({ gatewayVersion: gateway?.gatewayVersion, codexVersion: gateway?.codexVersion }).then(value => {
      previewId = value.id;
      if (active) setPreview(value);
      else void window.akra.diagnostics.discard(value.id).catch(() => undefined);
    }).catch(() => { if (active) setError(t("views.diagnosticsFailed")); });
    return () => {
      active = false;
      if (previewId) void window.akra.diagnostics.discard(previewId).catch(() => undefined);
    };
  }, []);

  async function save() {
    if (!preview || saving) return;
    setSaving(true); setResult(null);
    try {
      const answer = await window.akra.diagnostics.save(preview.id);
      setResult(answer.status === "saved" ? t("views.diagnosticsSaved")
        : answer.status === "cancelled" ? t("views.diagnosticsCancelled")
        : answer.reason === "expired" ? t("views.diagnosticsExpired")
        : answer.reason === "busy" ? t("views.diagnosticsBusy")
        : t("views.diagnosticsSaveFailed"));
    } catch { setResult(t("views.diagnosticsSaveFailed")); }
    finally { setSaving(false); }
  }

  return createPortal(
    <Overlay className="overlay diagnostics-overlay" close={() => { if (!saving) close(); }}>
      <section className="dialog diagnostics" role="dialog" aria-modal="true" aria-label={t("views.diagnostics")} data-testid="diagnostics-dialog" onClick={event => event.stopPropagation()}>
        <header><strong>{t("views.diagnostics")}</strong><button type="button" className="icon-button" aria-label={t("common.close")} onClick={close} disabled={saving}><Icon name="close" /></button></header>
        <p>{t("views.diagnosticsHint")}</p>
        {versionNote && <p data-testid="codex-version-note">{versionNote}</p>}
        {error && <p role="alert">{error}</p>}
        {!preview && !error && <p role="status">{t("views.diagnosticsPreparing")}</p>}
        {preview && <>
          <p data-testid="diagnostics-status">{preview.offline ? `${t("views.gatewayOffline")} · ` : `${t("views.gatewayConnected")} · `}{LOG_LABEL[preview.logStatus]}{preview.truncated ? ` · ${t("views.limitApplied")}` : ""}</p>
          <div className="diagnostics-inventory">
            <section><h4>{t("views.collected")}</h4><ul>{preview.collected.map(item => <li key={item}>{item}</li>)}</ul></section>
            <section><h4>{t("views.excluded")}</h4><ul>{preview.excluded.map(item => <li key={item}>{item}</li>)}</ul></section>
            <section><h4>{t("views.missing")}</h4><ul>{preview.missing.map(item => <li key={item}>{item}</li>)}</ul></section>
          </div>
          <label htmlFor="diagnostics-content">{t("views.cleanedCopy")}</label>
          <textarea id="diagnostics-content" className="diagnostics-content" data-testid="diagnostics-content" aria-label={t("views.cleanedCopy")} readOnly value={preview.content} />
          <p className="muted">{t("views.diagnosticsScope")}</p>
          <button type="button" className="chip-button" data-testid="diagnostics-save" onClick={() => void save()} disabled={saving}>{saving ? t("common.saving") : t("views.saveReviewed")}</button>
        </>}
        {result && <p role="status" data-testid="diagnostics-result">{result}</p>}
      </section>
    </Overlay>, document.body,
  );
}
