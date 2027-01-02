// 이 빌드에 들어간 새 기능이다. 목록은 빌드할 때 커밋 제목으로 만든다 (`scripts/new-features.mjs`). 새것이 앞이다.
/** `at` 은 `dev` 에 들어온 시각이다 (UTC 의 ISO 글이어서 글자 순서가 시간 순서이다). */
export interface NewFeature { readonly id: string; readonly at: string; readonly title: string }

declare const __NEW_FEATURES__: readonly NewFeature[] | undefined;
export const NEW_FEATURES: readonly NewFeature[] = typeof __NEW_FEATURES__ === "undefined" ? [] : __NEW_FEATURES__;

/**
 * 지금까지 본 가장 늦은 시각 `seen` 뒤에 들어온 기능과, 다음에 비교할 시각이다. 옛 빌드로 돌아가도 시각은 뒤로 가지 않는다.
 * 처음 쓰는 사람에게는 모두 새것이므로 없다고 본다.
 */
export function newerThan(seen: string | null, features: readonly NewFeature[]): { fresh: readonly NewFeature[]; seen: string } {
  const latest = features.reduce((max, { at }) => (at > max ? at : max), seen ?? "");
  return { fresh: seen === null ? [] : features.filter(({ at }) => at > seen), seen: latest };
}
