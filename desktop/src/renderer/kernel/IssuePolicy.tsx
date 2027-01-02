import { useState, type ReactNode } from "react";
import { kernelTextOf, t } from "../../shared/i18n";
import { copyText } from "../conversation/copyText";
import { Icon } from "../design/icons";
import { T } from "../design/T";
import { ON_WINDOWS } from "../session/uiStore";
import { onlyMineCommand } from "../terminal/shellPath";
import { policyProblemText, policySettingText } from "./kernelText";
import type { IssueAutomationPolicyAnswer } from "./protocol";

export type IssuePolicyFileScope = "user" | "project";

interface IssuePolicyProps {
  policy: IssueAutomationPolicyAnswer | null;
  loading: boolean;
  error: string | null;
  onOpenFile(workspace: string, scope: IssuePolicyFileScope, expectedPath: string): Promise<void>;
  /** 이 화면에서 바꾸는 값이다: 수집과 자율 수준. */
  children?: ReactNode;
}

const FILE_STATUS = { missing: t("kernel.fileMissing"), readable: t("kernel.fileReadable"), unavailable: t("kernel.fileUnavailable") } as const;

/** 서버가 확정한 값·출처·해석 문구와 경로만 표시한다. 파일 열기는 좁은 host IPC 의도다. */
export function IssuePolicy({ policy, loading, error, onOpenFile, children }: IssuePolicyProps) {
  const [opening, setOpening] = useState<IssuePolicyFileScope | null>(null);
  const [openError, setOpenError] = useState<string | null>(null);
  const current = !loading && !error && policy?.status !== "unavailable" ? policy : null;
  const openFile = async (scope: IssuePolicyFileScope, path: string) => {
    setOpening(scope);
    setOpenError(null);
    try {
      if (!current) return;
      await onOpenFile(current.workspace, scope, path);
    } catch (failure) {
      setOpenError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setOpening(null);
    }
  };
  return (
    <section className="issues-policy" aria-label={t("kernel.issueAutomationSettings")} data-testid="issues-policy" aria-busy={loading}>
      {children}
      <h2>{t("kernel.policyValues")}</h2>
      <p className="issues-section-description">{t("kernel.policyValuesHint")}</p>
      {loading && <p className="issues-inline-notice muted" role="status">{t("kernel.readingPolicy")}</p>}
      {error && <p className="issues-inline-notice error" role="alert" data-testid="issues-policy-error">{error}</p>}
      {!loading && !error && (!policy || policy.status === "unavailable") && <p className="issues-inline-notice error" role="alert" data-testid="issues-policy-error">{t("kernel.policyUnreadable")}</p>}
      {current && <p className="issues-section-description"><T k="kernel.policyRepository" values={{ path: <code data-testid="issues-policy-workspace">{current.workspace}</code> }} /></p>}
      {current?.status === "policy_blocked" && (
        <section className="issues-policy-blocked" aria-label={t("kernel.policyCheck")} data-testid="issues-policy-blocked">
          <h3><Icon name="alert" size={16} />{t("kernel.policyCheck")}</h3>
          <p data-testid="issues-policy-blocked-summary">{policyProblemText(current.blocked).summary}</p>
          <dl className="issues-facts">
            <div><dt>{t("kernel.setting")}</dt><dd><code>{current.blocked.field}</code></dd></div>
            <div><dt>{t("kernel.cause")}</dt><dd data-testid="issues-policy-blocked-reason">{current.blocked.reason}</dd></div>
          </dl>
          <p className="issues-next-summary" data-testid="issues-policy-blocked-next">{policyProblemText(current.blocked).next}</p>
        </section>
      )}
      {current?.status === "ready" && (
        <dl className="issues-policy-settings">
          {current.settings.map((setting) => (
            <div key={setting.key} className="issues-policy-setting" data-testid="issues-policy-setting" data-setting={setting.key} data-resolution={setting.resolution}>
              <dt>{policySettingText(setting)}</dt>
              <dd className="issues-policy-value" data-testid="issues-policy-value">{setting.value}</dd>
              <dd className="issues-policy-origins" data-testid="issues-policy-origins">
                <span>{t("kernel.source")}</span>{setting.origins.map((origin, index) => <span className="issues-origin" data-scope={origin.scope} key={index}>{kernelTextOf(`policyOrigin.${origin.scope}`, origin.label)}</span>)}
              </dd>
              <dd className="issues-policy-resolution" data-testid="issues-policy-resolution">{kernelTextOf(`policyResolution.${setting.resolution}`, setting.resolution_summary)}</dd>
            </div>
          ))}
        </dl>
      )}
      {current && (
        <section className="issues-policy-files" aria-label={t("kernel.policyFiles")}>
          <h3>{t("kernel.policyFiles")}</h3>
          <ul>
            {current.files.map((file) => (
              <li key={file.scope} className="issues-policy-file" data-testid="issues-policy-file" data-scope={file.scope} data-blocked={current.status === "policy_blocked" && current.blocked.file_scopes.includes(file.scope)}>
                <div className="issues-policy-file-heading">
                  <strong>{kernelTextOf(`policyFile.${file.scope}`, file.label)}</strong><span className="muted">{FILE_STATUS[file.status]}</span>
                  {file.path && file.open_target && <button type="button" className="issues-file-open" disabled={opening !== null} onClick={() => void openFile(file.open_target!, file.path!)} data-testid="issues-policy-file-open"><Icon name="popOut" size={13} />{opening === file.open_target ? t("kernel.opening") : t("common.openFile")}</button>}
                </div>
                <code className="issues-policy-path" data-testid="issues-policy-path">{file.path ?? t("kernel.fileUnknown")}</code>
                {file.scope === "user" && file.status === "unavailable" && <OnlyMine command={file.path && onlyMineCommand(file.path, ON_WINDOWS)} />}
              </li>
            ))}
          </ul>
          {openError && <p className="issues-inline-notice error" role="alert" data-testid="issues-policy-open-error">{openError}</p>}
        </section>
      )}
    </section>
  );
}

/**
 * 편집기로 새로 만든 파일은 폴더의 권한을 물려받아서 Gateway 가 읽지 않는다. 앱은 파일의 권한을 바꾸지 않고 명령만 준다.
 * shortcut: 커널은 읽지 못한 이유를 주지 않는다. 링크나 크기 때문일 수도 있으므로 글이 조건을 말한다. 커널이 이유를 주면 권한 문제에만 보인다.
 */
function OnlyMine({ command }: { command?: string | null }) {
  if (!command) return null;
  return (
    <div data-testid="issues-policy-only-mine">
      <p className="issues-section-description">{t("kernel.onlyMineHint", { shell: ON_WINDOWS ? "PowerShell" : t("kernel.terminalName") })}</p>
      <code className="issues-policy-path">{command}</code>
      <button type="button" className="button" onClick={() => copyText(command, t("kernel.commandCopied"))}>{t("kernel.copyCommand")}</button>
    </div>
  );
}
