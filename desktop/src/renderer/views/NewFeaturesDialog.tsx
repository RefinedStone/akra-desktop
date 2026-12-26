import { Icon } from "../design/icons";
import { Overlay } from "../design/Overlay";
import { toast, useUiStore } from "../session/uiStore";
import { dayLabel } from "./dotSend";
import { NEW_FEATURES, newerThan, type NewFeature } from "./newFeatures";

const SEEN = "akra.newFeaturesSeen";
/** 이 창을 열 때 처음 알린 기능이다. */
let fresh: readonly NewFeature[] = [];

/** 지난번에 연 빌드보다 새로운 기능이 있으면 한 번 알린다. */
export function announceNewFeatures(): void {
  if (NEW_FEATURES.length === 0) return;
  try {
    const next = newerThan(localStorage.getItem(SEEN), NEW_FEATURES);
    localStorage.setItem(SEEN, next.seen);
    if (next.fresh.length === 0) return;
    fresh = next.fresh;
  } catch {
    return; // 적지 못하면 켤 때마다 알리게 된다.
  }
  toast(`새 기능 ${fresh.length}개가 들어왔습니다.`, () => useUiStore.setState({ overlay: "new-features" }), "보기");
}

export function NewFeaturesDialog() {
  const close = () => useUiStore.setState({ overlay: null });
  const rows = NEW_FEATURES.map((feature) => ({ ...feature, group: fresh.includes(feature) ? "지난번 빌드 뒤로" : dayLabel(feature.at) }));
  return (
    <Overlay close={close}>
      <div className="dialog new-features" role="dialog" aria-modal="true" aria-label="새 기능" data-testid="new-features" onClick={(event) => event.stopPropagation()}>
        <header>
          <strong>새 기능</strong>
          <button type="button" className="icon-button" title="닫기" onClick={close}>
            <Icon name="close" />
          </button>
        </header>
        {rows.length === 0 && <p className="muted">커밋 기록이 없는 곳에서 만든 빌드여서 목록이 없습니다.</p>}
        {[...new Set(rows.map(({ group }) => group))].map((group) => (
          <section key={group}>
            <h3>{group}</h3>
            <ul>
              {rows.filter((row) => row.group === group).map(({ id, at, title }) => <li key={id} data-feature-at={at}>{title}</li>)}
            </ul>
          </section>
        ))}
      </div>
    </Overlay>
  );
}
