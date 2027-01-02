// 입력창 막대의 다음 턴 설정이다 (plan 47 시안 A): 모델, 추론 수준, 권한 단추. 값과 규칙은 NextTurnSettingsController 가 정한다.
import { useEffect, useState, useSyncExternalStore } from "react";

import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { PopButton } from "../design/PopButton";
import { EFFORT_KEYS } from "../session/uiStore";
import { APPROVAL_CHOICES, matchingSandboxChoice, MODE_CHOICES, NEW_THREAD, SANDBOX_CHOICES, TERMINAL_SETTINGS, type NextTurnSettingsController, type ThreadPolicy } from "../session/nextTurnSettings";

const APPROVAL_LABELS: Record<string, string> = { untrusted: t("conversation.approvalUntrusted"), "on-request": t("conversation.approvalOnRequest"), never: t("conversation.approvalNever") };
const SANDBOX_LABELS: Record<string, string> = { readOnly: t("common.readOnly"), workspaceWrite: t("conversation.sandboxWorkspace"), dangerFullAccess: t("conversation.sandboxFull"), externalSandbox: t("conversation.sandboxExternal") };
/** Codex 의 모델 목록이 주는 설명이다. 모르는 글은 받은 대로 보인다. */
const EFFORT_HINTS: Record<string, string> = {
  "Fast responses with lighter reasoning": t("conversation.effortLow"),
  "Balances speed and reasoning depth for everyday tasks": t("conversation.effortMedium"),
  "Greater reasoning depth for complex problems": t("conversation.effortHigh"),
  "Extra high reasoning depth for complex problems": t("conversation.effortXhigh"),
  "Maximum reasoning depth for the hardest problems": t("conversation.effortMax"),
  "Maximum reasoning with automatic task delegation": t("conversation.effortUltra"),
  "Keep working on long-running tasks": t("conversation.effortLong"),
};
const MODES = { default: { label: t("conversation.modeDefault"), hint: "" }, plan: { label: t("conversation.modePlan"), hint: t("conversation.modePlanHint") } };
const CURRENT_SOURCE = { snapshot: t("conversation.sourceSnapshot"), notification: t("conversation.sourceNotification"), accepted: t("conversation.sourceAccepted") };

function approvalText(value: ThreadPolicy["approvalPolicy"]): string {
  if (value === null) return t("common.unknown");
  return typeof value === "string" ? `${APPROVAL_LABELS[value] ?? value} (${value})` : t("conversation.approvalGranular");
}
/** 이름과 함께 기본 제한보다 넓은 것을 보인다. */
function sandboxName(value: NonNullable<ThreadPolicy["sandbox"]>): string {
  const network = "networkAccess" in value && (value.networkAccess === true || value.networkAccess === "enabled") ? ` · ${t("conversation.networkAllowed")}` : "";
  const roots = value.type === "workspaceWrite" && value.writableRoots.length > 0 ? ` · ${t("conversation.extraFolders", { count: value.writableRoots.length })}` : "";
  return `${SANDBOX_LABELS[value.type] ?? value.type}${network}${roots}`;
}
const sandboxText = (value: ThreadPolicy["sandbox"]) => value === null ? t("common.unknown") : `${sandboxName(value)} (${value.type})`;

/** 막대에 보일 권한이다. 승인 없이 실행하면 그것도 보인다. */
function policyLabel(name: string, approval: ThreadPolicy["approvalPolicy"]): string {
  return approval === "never" ? t("conversation.policyNoApproval", { name }) : name;
}

interface Option { readonly value: string; readonly label: string; readonly hint: string }

/** `selected` 는 다음 턴에 쓸 값이고 `current` 는 대화의 지금 값이다. `mark` 는 그 값의 이름이다. */
function Options({ label, options, selected, current, mark, disabled, onPick }: {
  mark: string; label: string; options: readonly Option[]; selected: string | null; current: string | null; disabled: boolean; onPick(value: string): void;
}) {
  return (
    <div role="group" aria-label={label}>
      {options.map((option) => (
        <button key={option.value} type="button" className="pop-row" aria-pressed={option.value === selected} data-value={option.value} disabled={disabled} onClick={() => onPick(option.value)}>
          <span className="menu-check">{option.value === selected && <Icon name="check" size={12} />}</span>
          {option.label}
          <span className="menu-hint">{[option.hint, option.value === current && mark].filter(Boolean).join(" · ")}</span>
        </button>
      ))}
    </div>
  );
}

interface NextTurnProps { controller: NextTurnSettingsController; threadId: string; disabled: boolean }

/**
 * ChatGPT 와 Claude 대화는 승인과 sandbox 정책을 고르지 못한다. 그때 `policy` 는 거짓이다. 읽기만 한 대화는 권한을 모른다. `onOpen` 이
 * 대화에 연결하면 값이 온다.
 */
export function NextTurnChips({ controller, threadId, disabled, policy, onOpen }: NextTurnProps & { policy: boolean; onOpen?: (() => void) | undefined }) {
  const catalog = useSyncExternalStore(controller.subscribe, controller.catalogSnapshot);
  const state = useSyncExternalStore(controller.subscribe, () => controller.snapshot(threadId));
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!disabled && catalog.phase === "idle") void controller.refresh();
  }, [controller, catalog.phase, disabled]);
  const { draft, policyDraft, currentPolicy } = state;
  // 새 스레드 화면이다. 지금 값은 없고 Codex 의 기본값이 있다.
  const fresh = threadId === NEW_THREAD;
  const mark = fresh ? t("conversation.markDefault") : t("conversation.markCurrent");
  const currentModel = state.current?.model ?? null;
  const currentEffort = state.current?.effort ?? null;
  const currentSandbox = matchingSandboxChoice(currentPolicy.sandbox);
  const currentApproval = typeof currentPolicy.approvalPolicy === "string" ? currentPolicy.approvalPolicy : null;
  const model = draft.model ?? currentModel;
  const choice = catalog.models.find((entry) => entry.model === model);
  // 새 모델을 고르면 지금의 추론 수준을 이어 쓰지 않는다.
  const effort = draft.effort ?? (draft.model === null ? currentEffort : choice?.defaultEffort ?? null);
  // 새 스레드는 계획 모드가 아닌 채로 시작한다.
  const currentMode = currentPolicy.mode ?? (fresh ? "default" : null);
  const mode = policyDraft.mode ?? currentMode;
  const policyChanged = policyDraft.approvalPolicy !== null || policyDraft.sandbox !== null || mode !== currentMode;
  const changed = draft.model !== null || draft.effort !== null || policyChanged;
  const run = (action: () => void) => {
    setError(null);
    try { action(); } catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
  };
  // 지금 값을 고르면 바꾸지 않은 것이다. 대기 중인 값을 지운다.
  // "터미널 설정"은 예외이다. 이미 따르고 있어도, 고정한 추론 수준을 지우려고 고를 수 있다.
  const pickModel = (value: string) => run(() => {
    if (value !== currentModel || value === TERMINAL_SETTINGS) controller.setModel(threadId, value);
    else if (draft.model !== null) controller.setModel(threadId, null);
  });
  const pickEffort = (value: string) => run(() => controller.setEffort(threadId, draft.model === null && value === currentEffort ? null : value));
  const notes = <>
    {catalog.phase === "loading" && <p role="status">{t("conversation.readingModels")}</p>}
    {catalog.error && <p role="status">{fresh ? t("conversation.modelsUnknownDefault", { reason: catalog.error }) : t("conversation.modelsUnknownCurrent", { reason: catalog.error })}</p>}
    {error && <p className="error" role="alert">{error}</p>}
    <p className="muted">{fresh ? t("conversation.appliesFirst")
      : policy ? t("conversation.appliesNextTurn")
        : t("conversation.appliesNextMessage")}</p>
    <div className="pop-actions">
      <button type="button" className="subtle-button" disabled={!changed} onClick={() => run(() => controller.reset(threadId))}>{fresh ? t("conversation.backToDefault") : t("conversation.backToCurrent")}</button>
      <button type="button" className="subtle-button" disabled={disabled || catalog.phase === "loading"} onClick={() => void controller.refresh()}>{t("conversation.refreshList")}</button>
    </div>
  </>;
  const chevron = <Icon name="chevronDown" size={11} />;
  const chip = (pending: boolean, className = "chip-pending") => (pending ? `chip-button ${className}` : "chip-button");
  const modelName = choice?.name ?? model ?? (fresh ? t("conversation.modelDefault") : t("conversation.modelUnknown"));
  const effortName = effort ?? t("conversation.effortDefault");
  const sandbox = policyDraft.sandbox ? SANDBOX_LABELS[policyDraft.sandbox]! : currentPolicy.sandbox ? sandboxName(currentPolicy.sandbox) : fresh ? t("conversation.policyDefault") : null;
  const policyName = [mode === "plan" && t("conversation.modePlanName"), sandbox && policyLabel(sandbox, policyDraft.approvalPolicy ?? currentPolicy.approvalPolicy)].filter(Boolean).join(" · ") || null;
  const unavailable = disabled || catalog.phase !== "ready";
  const turn = fresh ? t("conversation.firstTurn") : t("conversation.nextTurn");
  return (
    <span className="next-turn-chips" data-testid="next-turn-settings">
      <PopButton onOpen={onOpen} testId="next-turn-model" title={t("conversation.turnModelName", { turn, model: modelName })} className={chip(draft.model !== null)} label={<><span className="chip-label">{modelName}</span>{chevron}</>}>
        {() => <>
          <h4>{t("conversation.model")}</h4>
          <Options mark={mark} label={t("conversation.turnModel", { turn })} options={catalog.models.map((entry) => ({ value: entry.model, label: entry.name, hint: "" }))} selected={model} current={currentModel} disabled={unavailable} onPick={pickModel} />
          {notes}
        </>}
      </PopButton>
      <PopButton onOpen={onOpen} testId="next-turn-effort" title={t("conversation.turnEffortName", { turn, effort: effortName, keys: EFFORT_KEYS })} className={chip(draft.effort !== null)} label={<><Icon name="sparkle" size={12} />{effortName}{chevron}</>}>
        {() => <>
          <h4>{t("conversation.effort")}</h4>
          {catalog.phase === "ready" && !choice?.efforts.length && <p>{model === null ? t("conversation.chooseModelFirst") : t("conversation.noEfforts")}</p>}
          <Options mark={mark} label={t("conversation.turnEffort", { turn })} options={(choice?.efforts ?? []).map(({ value, description }) => ({ value, label: value, hint: description === value ? "" : EFFORT_HINTS[description] ?? description }))} selected={effort} current={currentEffort} disabled={unavailable} onPick={pickEffort} />
          {notes}
        </>}
      </PopButton>
      {policy && <PopButton onOpen={onOpen} testId="next-turn-policy" title={policyName ? t("conversation.turnPolicyName", { turn, policy: policyName }) : t("conversation.turnPolicy", { turn })} className={chip(policyChanged, "chip-policy")} label={<><Icon name="eye" size={12} />{policyName ?? t("conversation.policy")}{chevron}</>}>
        {() => <>
          <p className="muted" data-testid="next-turn-policy-current">{fresh
            ? currentPolicy.approvalPolicy === null && currentPolicy.sandbox === null ? t("conversation.defaultTrust")
              : t("conversation.defaultPolicy", { approval: approvalText(currentPolicy.approvalPolicy), sandbox: sandboxText(currentPolicy.sandbox) })
            : t("conversation.currentPolicy", { approval: approvalText(currentPolicy.approvalPolicy), sandbox: sandboxText(currentPolicy.sandbox), source: state.currentSource ? CURRENT_SOURCE[state.currentSource] : t("common.unknown") })}</p>
          <h4>{t("conversation.modeHead")}</h4>
          <Options mark={mark} label={t("conversation.turnMode", { turn })} options={MODE_CHOICES.map((value) => ({ value, ...MODES[value] }))} selected={mode} current={currentMode} disabled={disabled}
            onPick={(value) => run(() => controller.setPolicy(threadId, "mode", value === currentMode ? null : value))} />
          <h4>{t("conversation.sandboxHead")}</h4>
          <Options mark={mark} label={t("conversation.turnSandbox", { turn })} options={SANDBOX_CHOICES.map((value) => ({ value, label: SANDBOX_LABELS[value]!, hint: "" }))} selected={policyDraft.sandbox ?? currentSandbox} current={currentSandbox} disabled={disabled}
            onPick={(value) => run(() => controller.setPolicy(threadId, "sandbox", value === currentSandbox ? null : value))} />
          <h4>{t("conversation.approvalHead")}</h4>
          <Options mark={mark} label={t("conversation.turnApproval", { turn })} options={APPROVAL_CHOICES.map((value) => ({ value, label: APPROVAL_LABELS[value]!, hint: "" }))} selected={policyDraft.approvalPolicy ?? currentApproval} current={currentApproval} disabled={disabled}
            onPick={(value) => run(() => controller.setPolicy(threadId, "approvalPolicy", value === currentApproval ? null : value))} />
          {notes}
        </>}
      </PopButton>}
    </span>
  );
}

/** 보내기 전에 사람이 정해야 하는 것이다: 넓은 권한의 확인, 지원하지 않는 설정. 없으면 아무것도 보이지 않는다. */
export function NextTurnNotice({ controller, threadId, disabled }: NextTurnProps) {
  useSyncExternalStore(controller.subscribe, () => controller.snapshot(threadId));
  useSyncExternalStore(controller.subscribe, controller.catalogSnapshot);
  const reason = controller.validationReason(threadId);
  if (!reason) return null;
  return (
    <div className="composer-notice" role="status" data-testid="next-turn-notice">
      <span>{reason}</span>
      <button type="button" className="button" onClick={() => controller.reset(threadId)}>{threadId === NEW_THREAD ? t("conversation.backToDefault") : t("conversation.backToCurrent")}</button>
      {controller.needsPolicyConsent(threadId) && <button type="button" className="button primary" disabled={disabled} onClick={() => controller.confirmWiderPolicy(threadId)}>{t("conversation.confirmWider")}</button>}
    </div>
  );
}
