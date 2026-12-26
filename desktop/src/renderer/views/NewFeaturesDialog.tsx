import { Icon } from "../design/icons";
import { Overlay } from "../design/Overlay";
import { toast, useUiStore } from "../session/uiStore";
import { dayLabel } from "./dotSend";
import { countUnseen, NEW_FEATURES } from "./newFeatures";

const SEEN = "akra.seenFeature";
/** 이 창을 열 때 아직 알리지 않은 기능의 수이다. 목록의 앞에서부터 센다. */
let unseen = 0;

/** 지난번에 연 빌드보다 새로운 기능이 있으면 한 번 알린다. */
export function announceNewFeatures(): void {
  const newest = NEW_FEATURES[0]?.id;
  try {
    const seen = localStorage.getItem(SEEN);
    if (!newest || seen === newest) return;
    localStorage.setItem(SEEN, newest);
    unseen = countUnseen(NEW_FEATURES, seen);
  } catch {
    return; // 적지 못하면 켤 때마다 알리게 된다.
  }
  if (unseen > 0) toast(`새 기능 ${unseen}개가 들어왔습니다.`, () => useUiStore.setState({ overlay: "new-features" }), "보기");
}

export function NewFeaturesDialog() {
  const close = () => useUiStore.setState({ overlay: null });
  const rows = NEW_FEATURES.map((feature, index) => ({ ...feature, group: index < unseen ? "지난번 빌드 뒤로" : dayLabel(feature.at) }));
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
              {rows.filter((row) => row.group === group).map(({ id, title }) => <li key={id} data-feature-id={id}>{title}</li>)}
            </ul>
          </section>
        ))}
      </div>
    </Overlay>
  );
}
