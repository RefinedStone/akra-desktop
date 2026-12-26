// 이 빌드에 들어간 새 기능이다. 목록은 빌드할 때 커밋 제목으로 만든다 (`scripts/new-features.mjs`). 새것이 앞이다.
export interface NewFeature { readonly id: string; readonly at: string; readonly title: string }

declare const __NEW_FEATURES__: readonly NewFeature[] | undefined;
export const NEW_FEATURES: readonly NewFeature[] = typeof __NEW_FEATURES__ === "undefined" ? [] : __NEW_FEATURES__;

/** 마지막으로 알린 기능보다 새로운 것의 수이다. 그 기능이 목록에 없으면 목록보다 오래된 것이다. 처음 쓰는 사람에게는 0 이다. */
export function countUnseen(features: readonly NewFeature[], seen: string | null): number {
  if (seen === null) return 0;
  const at = features.findIndex(({ id }) => id === seen);
  return at < 0 ? features.length : at;
}
