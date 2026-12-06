// 답변의 `akra:` 링크이다 (plan 36 §5.8). 이 파일은 화면 저장소를 읽지 않는다: 누름을 사건으로 알리고, App 이 연다.
import { type AkraReference, parseAkraReference } from "../../shared/akraReference";
import { isPanelId } from "../extensions/panelDefinitions";

export const AKRA_REFERENCE_EVENT = "akra:reference";

/** 이 창이 아는 참조만 준다. 틀린 참조와 모르는 패널은 null 이다. */
export function openableReference(href: unknown): AkraReference | null {
  const reference = typeof href === "string" ? parseAkraReference(href) : null;
  return reference && (reference.kind !== "panel" || isPanelId(reference.id)) ? reference : null;
}

export function requestAkraReference(reference: AkraReference): void {
  window.dispatchEvent(new CustomEvent(AKRA_REFERENCE_EVENT, { detail: reference }));
}
