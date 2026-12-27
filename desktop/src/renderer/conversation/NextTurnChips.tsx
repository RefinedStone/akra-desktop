// 입력창 막대의 다음 턴 설정이다 (plan 47 시안 A): 모델, 추론 수준, 권한 단추. 값과 규칙은 NextTurnSettingsController 가 정한다.
import { useEffect, useState, useSyncExternalStore } from "react";

import { Icon } from "../design/icons";
import { PopButton } from "../design/PopButton";
import { EFFORT_KEYS } from "../session/uiStore";
import { APPROVAL_CHOICES, matchingSandboxChoice, NEW_THREAD, SANDBOX_CHOICES, TERMINAL_SETTINGS, type NextTurnSettingsController, type ThreadPolicy } from "../session/nextTurnSettings";

const APPROVAL_LABELS: Record<string, string> = { untrusted: "신뢰하지 않은 명령 승인", "on-request": "요청 시 승인", never: "승인 요청 없음" };
const SANDBOX_LABELS: Record<string, string> = { readOnly: "읽기 전용", workspaceWrite: "작업 폴더 쓰기", dangerFullAccess: "전체 접근", externalSandbox: "외부 sandbox" };
/** Codex 의 모델 목록이 주는 설명이다. 모르는 글은 받은 대로 보인다. */
const EFFORT_HINTS: Record<string, string> = {
  "Fast responses with lighter reasoning": "가볍게 생각하고 빨리 답합니다",
  "Balances speed and reasoning depth for everyday tasks": "보통 일에 맞습니다",
  "Greater reasoning depth for complex problems": "복잡한 문제를 더 깊이 생각합니다",
  "Extra high reasoning depth for complex problems": "복잡한 문제를 매우 깊이 생각합니다",
  "Maximum reasoning depth for the hardest problems": "가장 어려운 문제에 씁니다",
  "Maximum reasoning with automatic task delegation": "가장 깊이 생각하고 일을 나누어 맡깁니다",
  "Keep working on long-running tasks": "오래 걸리는 일을 이어서 합니다",
};
const CURRENT_SOURCE = { snapshot: "대화 열기 응답", notification: "설정 변경 알림" };

function approvalText(value: ThreadPolicy["approvalPolicy"]): string {
  if (value === null) return "미확인";
  return typeof value === "string" ? `${APPROVAL_LABELS[value] ?? value} (${value})` : "세부 승인 (granular)";
}
/** 이름과 함께 기본 제한보다 넓은 것을 보인다. */
function sandboxName(value: NonNullable<ThreadPolicy["sandbox"]>): string {
  const network = "networkAccess" in value && (value.networkAccess === true || value.networkAccess === "enabled") ? " · 네트워크 허용" : "";
  const roots = value.type === "workspaceWrite" && value.writableRoots.length > 0 ? ` · 추가 폴더 ${value.writableRoots.length}` : "";
  return `${SANDBOX_LABELS[value.type] ?? value.type}${network}${roots}`;
}
const sandboxText = (value: ThreadPolicy["sandbox"]) => value === null ? "미확인" : `${sandboxName(value)} (${value.type})`;

/** 막대에 보일 권한이다. 승인 없이 실행하면 그것도 보인다. */
function policyLabel(name: string, approval: ThreadPolicy["approvalPolicy"]): string {
  return approval === "never" ? `${name} · 승인 없음` : name;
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
  const mark = fresh ? "기본값" : "지금";
  const currentModel = state.current?.model ?? null;
  const currentEffort = state.current?.effort ?? null;
  const currentSandbox = matchingSandboxChoice(currentPolicy.sandbox);
  const currentApproval = typeof currentPolicy.approvalPolicy === "string" ? currentPolicy.approvalPolicy : null;
  const model = draft.model ?? currentModel;
  const choice = catalog.models.find((entry) => entry.model === model);
  // 새 모델을 고르면 지금의 추론 수준을 이어 쓰지 않는다.
  const effort = draft.effort ?? (draft.model === null ? currentEffort : choice?.defaultEffort ?? null);
  const policyChanged = policyDraft.approvalPolicy !== null || policyDraft.sandbox !== null;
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
    {catalog.phase === "loading" && <p role="status">지원 모델과 추론 수준을 읽는 중…</p>}
    {catalog.error && <p role="status">목록을 확인하지 못했습니다: {catalog.error} {fresh ? "기본값으로" : "지금 설정으로"} 계속 보낼 수 있습니다.</p>}
    {error && <p className="error" role="alert">{error}</p>}
    <p className="muted">{fresh ? "이 스레드의 첫 메시지부터 적용되어 이후 턴에도 이어집니다. 다음 새 스레드는 다시 기본값으로 시작합니다."
      : policy ? "다음 새 턴부터 적용되어 이후 턴에도 이어집니다. 진행 중인 턴에 추가 지시를 보내도 대기 설정은 유지됩니다."
        : "다음 메시지부터 적용되어 이후에도 이어집니다."}</p>
    <div className="pop-actions">
      <button type="button" className="subtle-button" disabled={!changed} onClick={() => run(() => controller.reset(threadId))}>{fresh ? "기본값으로" : "지금 설정으로"} 되돌리기</button>
      <button type="button" className="subtle-button" disabled={disabled || catalog.phase === "loading"} onClick={() => void controller.refresh()}>목록 새로 고침</button>
    </div>
  </>;
  const chevron = <Icon name="chevronDown" size={11} />;
  const chip = (pending: boolean, className = "chip-pending") => (pending ? `chip-button ${className}` : "chip-button");
  const modelName = choice?.name ?? model ?? (fresh ? "기본 모델" : "모델 미확인");
  const effortName = effort ?? "추론 기본값";
  const sandbox = policyDraft.sandbox ? SANDBOX_LABELS[policyDraft.sandbox]! : currentPolicy.sandbox ? sandboxName(currentPolicy.sandbox) : fresh ? "기본 권한" : null;
  const policyName = sandbox && policyLabel(sandbox, policyDraft.approvalPolicy ?? currentPolicy.approvalPolicy);
  const unavailable = disabled || catalog.phase !== "ready";
  const turn = fresh ? "첫 턴" : "다음 턴";
  return (
    <span className="next-turn-chips" data-testid="next-turn-settings">
      <PopButton onOpen={onOpen} testId="next-turn-model" title={`${turn} 모델: ${modelName}`} className={chip(draft.model !== null)} label={<><span className="chip-label">{modelName}</span>{chevron}</>}>
        {() => <>
          <h4>모델</h4>
          <Options mark={mark} label={`${turn} 모델`} options={catalog.models.map((entry) => ({ value: entry.model, label: entry.name, hint: "" }))} selected={model} current={currentModel} disabled={unavailable} onPick={pickModel} />
          {notes}
        </>}
      </PopButton>
      <PopButton onOpen={onOpen} testId="next-turn-effort" title={`${turn} 추론 수준: ${effortName} (입력창에서 ${EFFORT_KEYS})`} className={chip(draft.effort !== null)} label={<><Icon name="sparkle" size={12} />{effortName}{chevron}</>}>
        {() => <>
          <h4>추론 수준</h4>
          {catalog.phase === "ready" && !choice?.efforts.length && <p>{model === null ? "모델을 먼저 고르세요." : "이 모델에는 고를 추론 수준이 없습니다."}</p>}
          <Options mark={mark} label={`${turn} 추론 수준`} options={(choice?.efforts ?? []).map(({ value, description }) => ({ value, label: value, hint: description === value ? "" : EFFORT_HINTS[description] ?? description }))} selected={effort} current={currentEffort} disabled={unavailable} onPick={pickEffort} />
          {notes}
        </>}
      </PopButton>
      {policy && <PopButton onOpen={onOpen} testId="next-turn-policy" title={policyName ? `${turn} 권한: ${policyName}` : `${turn} 권한`} className={chip(policyChanged, "chip-policy")} label={<><Icon name="eye" size={12} />{policyName ?? "권한"}{chevron}</>}>
        {() => <>
          <p className="muted" data-testid="next-turn-policy-current">{fresh
            ? currentPolicy.approvalPolicy === null && currentPolicy.sandbox === null ? "기본값: Codex 가 폴더의 신뢰 설정에 따라 정합니다."
              : `기본값: ${approvalText(currentPolicy.approvalPolicy)} · ${sandboxText(currentPolicy.sandbox)} (출처: Codex 설정)`
            : `지금: ${approvalText(currentPolicy.approvalPolicy)} · ${sandboxText(currentPolicy.sandbox)} (출처: ${state.currentSource ? CURRENT_SOURCE[state.currentSource] : "미확인"})`}</p>
          <h4>파일과 명령 (sandbox)</h4>
          <Options mark={mark} label={`${turn} sandbox 정책`} options={SANDBOX_CHOICES.map((value) => ({ value, label: SANDBOX_LABELS[value]!, hint: "" }))} selected={policyDraft.sandbox ?? currentSandbox} current={currentSandbox} disabled={disabled}
            onPick={(value) => run(() => controller.setPolicy(threadId, "sandbox", value === currentSandbox ? null : value))} />
          <h4>승인</h4>
          <Options mark={mark} label={`${turn} 승인 정책`} options={APPROVAL_CHOICES.map((value) => ({ value, label: APPROVAL_LABELS[value]!, hint: "" }))} selected={policyDraft.approvalPolicy ?? currentApproval} current={currentApproval} disabled={disabled}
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
      <button type="button" className="button" onClick={() => controller.reset(threadId)}>{threadId === NEW_THREAD ? "기본값으로" : "지금 설정으로"} 되돌리기</button>
      {controller.needsPolicyConsent(threadId) && <button type="button" className="button primary" disabled={disabled} onClick={() => controller.confirmWiderPolicy(threadId)}>넓은 권한 적용 확인</button>}
    </div>
  );
}
