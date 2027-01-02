// 시안 A · 한 줄에 모두: 모델, 추론 수준, 권한이 입력창 안의 막대에 각각 단추로 있다. 한 번 눌러 바꾼다 (블루프린트의 모양).
// 문맥 고리를 누르면 사용량과 압축이 나온다.
import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { APPROVALS, CURRENT, EFFORTS, MODELS, SANDBOXES } from "../core";
import { ContextInfo, Frame, Options, Pop, Ring, SettingsActions, useComposer } from "../shared";

export function ComposerA({ stage, goTo }: VariantProps) {
  const model = useComposer(stage);
  const { settings } = model.state;
  const mark = (changed: boolean, wide = false) => `chip-button${changed ? (wide ? " c47-wide" : " c47-pending") : ""}`;
  const policyChanged = settings.approval !== CURRENT.approval || settings.sandbox !== CURRENT.sandbox;
  const chevron = <Icon name="chevronDown" size={11} />;
  return (
    <Frame model={model} goTo={goTo}
      left={<>
        <span className="bar-divider" />
        <Pop testId="c47-model" title="모델" className={mark(settings.model !== CURRENT.model)} startOpen={stage === "settings"} label={<>{settings.model}{chevron}</>}>
          {(close) => <>
            <Options choices={MODELS} value={settings.model} current={CURRENT.model} onPick={(value) => { model.set({ model: value }); close(); }} />
            <SettingsActions model={model} />
          </>}
        </Pop>
        <Pop testId="c47-effort" title="추론 수준" className={mark(settings.effort !== CURRENT.effort)} label={<><Icon name="sparkle" size={12} />{settings.effort}{chevron}</>}>
          {(close) => <Options choices={EFFORTS} value={settings.effort} current={CURRENT.effort} onPick={(value) => { model.set({ effort: value }); close(); }} />}
        </Pop>
        <Pop testId="c47-policy" title="권한" className={mark(policyChanged, true)} label={<><Icon name="eye" size={12} />{settings.sandbox}{chevron}</>}>
          <h4>파일과 명령 (sandbox)</h4>
          <Options choices={SANDBOXES} value={settings.sandbox} current={CURRENT.sandbox} onPick={(value) => model.set({ sandbox: value })} />
          <h4>승인</h4>
          <Options choices={APPROVALS} value={settings.approval} current={CURRENT.approval} onPick={(value) => model.set({ approval: value })} />
        </Pop>
      </>}
      right={<Pop testId="c47-context" title="문맥 사용량과 압축" end label={<Ring />}><ContextInfo /></Pop>} />
  );
}
