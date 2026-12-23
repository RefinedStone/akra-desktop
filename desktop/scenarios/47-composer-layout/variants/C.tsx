// 시안 C · 아래 상태 줄: 입력창에는 글, "+", 보내기만 있다. 모델, 추론 수준, 권한, 문맥은 입력창 아래의 얇은 줄에 글자로 있다.
// 글자를 누르면 바꾼다. 승인 정책까지 항상 보인다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { APPROVALS, CURRENT, EFFORTS, MODELS, SANDBOXES, type Choice, type TurnSettings } from "../core";
import { ContextInfo, Frame, Options, Pop, Ring, SettingsActions, useComposer } from "../shared";

const FIELDS: readonly { key: keyof TurnSettings; title: string; choices: readonly Choice[]; policy: boolean }[] = [
  { key: "model", title: "모델", choices: MODELS, policy: false },
  { key: "effort", title: "추론 수준", choices: EFFORTS, policy: false },
  { key: "sandbox", title: "파일과 명령 (sandbox)", choices: SANDBOXES, policy: true },
  { key: "approval", title: "승인", choices: APPROVALS, policy: true },
];

export function ComposerC({ stage, goTo }: VariantProps) {
  const model = useComposer(stage);
  const { settings } = model.state;
  return (
    <Frame model={model} goTo={goTo} left={null} below={
      <div className="c47-status" data-testid="c47-status">
        {FIELDS.map(({ key, title, choices, policy }) => (
          <Pop key={key} testId={`c47-${key}`} title={title} startOpen={stage === "settings" && key === "model"}
            className={`chip-button${settings[key] === CURRENT[key] ? "" : policy ? " c47-wide" : " c47-pending"}`} label={settings[key]}>
            {(close) => <><h4>{title}</h4><Options choices={choices} value={settings[key]} current={CURRENT[key]} onPick={(value) => { model.set({ [key]: value }); close(); }} />{key === "model" && <SettingsActions model={model} />}</>}
          </Pop>
        ))}
        <span className="bar-spacer" />
        <Pop testId="c47-context" title="문맥 사용량과 압축" end label={<Ring />}><ContextInfo /></Pop>
      </div>
    } />
  );
}
