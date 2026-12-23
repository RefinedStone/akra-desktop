// 시안 B · 요약 단추 하나: 막대에는 "+" 와 요약 단추 하나만 있다. 누르면 창 하나에서 모델, 추론 수준, 권한, 문맥을 모두 본다.
// 막대가 가장 짧다. 값을 바꾸려면 두 번 누른다.
import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { APPROVALS, CONTEXT_PERCENT, CURRENT, EFFORTS, MODELS, SANDBOXES, type Choice } from "../core";
import { ContextInfo, Frame, Pop, useComposer } from "../shared";

function Field({ name, choices, value, onPick }: { name: string; choices: readonly Choice[]; value: string; onPick(value: string): void }) {
  return (
    <div className="c47-field" role="group" aria-label={name}>
      <span>{name}</span>
      <div className="c47-segments">
        {choices.map((choice) => <button key={choice.value} type="button" title={choice.hint} aria-pressed={choice.value === value} onClick={() => onPick(choice.value)}>{choice.value}</button>)}
      </div>
    </div>
  );
}

export function ComposerB({ stage, goTo }: VariantProps) {
  const model = useComposer(stage);
  const { settings } = model.state;
  return (
    <Frame model={model} goTo={goTo}
      left={
        <Pop testId="c47-summary" title="다음 턴 설정" startOpen={stage === "settings"}
          className={`chip-button${model.needsConsent ? " c47-wide" : model.pending ? " c47-pending" : ""}`}
          label={<><Icon name="sliders" size={12} />{settings.model} · {settings.effort} · {settings.sandbox}<Icon name="chevronDown" size={11} /></>}>
          <div className="c47-grid">
            <Field name="모델" choices={MODELS} value={settings.model} onPick={(value) => model.set({ model: value })} />
            <Field name="추론 수준" choices={EFFORTS} value={settings.effort} onPick={(value) => model.set({ effort: value })} />
            <Field name="파일과 명령 (sandbox)" choices={SANDBOXES} value={settings.sandbox} onPick={(value) => model.set({ sandbox: value })} />
            <Field name="승인" choices={APPROVALS} value={settings.approval} onPick={(value) => model.set({ approval: value })} />
            {model.pending && <button type="button" className="button" onClick={model.reset}>지금 설정으로 되돌리기</button>}
          </div>
          <ContextInfo />
        </Pop>
      }
      right={CONTEXT_PERCENT >= 80 && <span className="chip">문맥 {CONTEXT_PERCENT}%</span>} />
  );
}
