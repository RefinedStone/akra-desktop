// 시안 C · 한 줄: 지금 막힌 것 하나만 한 줄로 보인다. 풀면 다음 것이 나온다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { checksOf } from "../core";
import { Command, Mark } from "../shared";

export function StartC({ stage }: VariantProps) {
  const check = checksOf(stage).find((each) => each.action || each.command)!;
  return <div className="c57-strip" data-testid="c57" role="status">
    <Mark check={check} />
    <span className="c57-text"><span>{check.detail}</span>{check.command && <Command text={check.command} />}</span>
    {check.action && <button type="button" className="button primary">{check.action}</button>}
  </div>;
}
