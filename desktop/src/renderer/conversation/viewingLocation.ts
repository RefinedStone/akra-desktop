// 패널이 지금 보이는 위치이다 (#3165). 입력창의 "보는 중" 칩이 열린 패널의 위치를 읽고, 사용자가 켜면 다음 메시지에 싣는다.
import { useEffect } from "react";
import { create } from "zustand";
import { type PanelId, useUiStore } from "../session/uiStore";

export type ViewingLocation =
  | { readonly kind: "commit"; readonly cwd: string; readonly commit: string }
  | { readonly kind: "browser"; readonly url: string; readonly title: string | null }
  | { readonly kind: "issue"; readonly provider: string; readonly repositoryId: string; readonly issueId: string; readonly number: number | null };

/** 패널마다 알린 위치이다. 화면 사건(plan 36 AU7)도 이 값의 바뀜을 `selection` 으로 듣는다. */
export const useViewingStore = create<Partial<Record<PanelId, ViewingLocation>>>(() => ({}));

/** 패널이 자기 위치를 알린다. null 이거나 패널이 닫히면 지운다. */
export function useViewingLocation(panel: PanelId, location: ViewingLocation | null): void {
  const key = location && JSON.stringify(location);
  useEffect(() => {
    if (!key) return;
    useViewingStore.setState({ [panel]: JSON.parse(key) as ViewingLocation });
    return () => useViewingStore.setState({ [panel]: undefined });
  }, [panel, key]);
}

/** 지금 열린 패널의 위치이다. 패널이 없거나 위치를 알리지 않으면 null 이다. */
export function useCurrentViewing(): ViewingLocation | null {
  const panel = useUiStore((state) => state.panel);
  return useViewingStore((state) => (panel ? state[panel] : undefined) ?? null);
}

export function viewingLabel(location: ViewingLocation): string {
  switch (location.kind) {
    case "commit": return `커밋 ${location.commit.slice(0, 12)}`;
    case "browser": return location.title?.trim() || location.url;
    case "issue": return location.number === null ? "이슈" : `이슈 #${location.number}`;
  }
}
