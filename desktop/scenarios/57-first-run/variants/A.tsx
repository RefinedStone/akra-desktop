// 시안 A · 준비 목록: 새 스레드 화면 안에서 필요한 것 넷의 지금 상태를 보인다. 할 일에만 단추가 있다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { checksOf, LEAVE } from "../core";
import { Row } from "../shared";

export function StartA({ stage }: VariantProps) {
  const checks = checksOf(stage);
  const next = checks.find((check) => check.action || check.command);
  return <section className="c57-list" data-testid="c57" aria-label="시작하기 전에">
    <h2>시작하기 전에</h2>
    <ul className="c57-rows">{checks.map((check) => <Row key={check.id} check={check} primary={check === next} />)}</ul>
    <p className="c57-foot">{LEAVE}</p>
  </section>;
}
